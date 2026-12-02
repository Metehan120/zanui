//! Compact, disposable search titles derived from the typed media cache.

use std::{collections::BTreeMap, sync::LazyLock};

use rayon::prelude::*;
use redb::{ReadOnlyTable, ReadableTable, TableDefinition};
use rkyv::{rancor::Error, util::AlignedVec, vec::ArchivedVec};

use super::{
    AnimePage, ArchivedMediaKind, MediaKind,
    storage::{APP_STORAGE, StorageError},
};

const BATCH_BYTES: usize = 64 * 1024;
const PAGES_PER_BATCH: usize = 128;
const PARALLEL_ENCODE_MIN_PAGES: usize = 4 * PAGES_PER_BATCH;
const MAX_TITLES: usize = 16_384;
const MAX_TITLE_BYTES: usize = 1024;
const MAX_SYNONYMS: usize = 16;

// Newest parents first; the parent key and chunk number support exact removal.
pub(super) type TitleKey = (u64, &'static str, u64);
pub(super) const TITLES: TableDefinition<TitleKey, &[u8]> =
    TableDefinition::new("cache_v3_titles_v1");

#[derive(Debug, Clone, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct CachedTitle {
    pub id: usize,
    pub title: String,
    pub title_english: Option<String>,
    pub title_romaji: Option<String>,
    pub title_native: Option<String>,
    pub synonyms: Vec<String>,
    pub media_type: MediaKind,
    pub is_adult: bool,
}

/// Reads one title-index snapshot, including titles from stale persistent entries.
/// Call off the async/UI thread.
/// Results are deduplicated by media kind and ID; at most 16,384 are returned.
pub fn load() -> Vec<CachedTitle> {
    match APP_STORAGE.load_titles() {
        Ok(titles) => titles,
        Err(error) => {
            eprintln!("Could not load cached title index: {error}");
            Vec::new()
        }
    }
}

/// Cheap process-local change token. Does not initialize or open the cache.
/// Capture before `load`; a concurrent commit may change it.
pub fn revision() -> u64 {
    LazyLock::get(&APP_STORAGE).map_or(0, |storage| storage.title_revision())
}

fn bounded_text(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value[..value.floor_char_boundary(MAX_TITLE_BYTES)].to_owned())
}

impl CachedTitle {
    fn from_page(page: &AnimePage) -> Option<Self> {
        if page.id == 0 {
            return None;
        }
        let media_type = page.media_type?;
        // Do not present titles with unknown classification as non-adult.
        let is_adult = page.is_adult?;
        let title_english = page.title_english.as_deref().and_then(bounded_text);
        let title_romaji = page.title_romaji.as_deref().and_then(bounded_text);
        let title_native = page.title_native.as_deref().and_then(bounded_text);
        let title = bounded_text(&page.title).or_else(|| {
            title_english
                .as_ref()
                .or(title_romaji.as_ref())
                .or(title_native.as_ref())
                .cloned()
        })?;
        let mut synonyms = Vec::new();
        for synonym in page.synonyms.iter().filter_map(|value| bounded_text(value)) {
            if !synonyms.contains(&synonym) {
                synonyms.push(synonym);
                if synonyms.len() == MAX_SYNONYMS {
                    break;
                }
            }
        }
        Some(Self {
            id: page.id,
            title,
            title_english,
            title_romaji,
            title_native,
            synonyms,
            media_type,
            is_adult,
        })
    }
}

pub(super) fn encode(pages: &[AnimePage]) -> Result<Vec<AlignedVec>, Error> {
    fn append(mut titles: Vec<CachedTitle>, chunks: &mut Vec<AlignedVec>) -> Result<(), Error> {
        let bytes = rkyv::to_bytes::<Error>(&titles)?;
        if bytes.len() <= BATCH_BYTES {
            chunks.push(bytes);
        } else {
            // The per-title text/alias caps guarantee a single title fits.
            let tail = titles.split_off(titles.len() / 2);
            drop(bytes);
            append(titles, chunks)?;
            append(tail, chunks)?;
        }
        Ok(())
    }

    fn append_batch(pages: &[AnimePage], chunks: &mut Vec<AlignedVec>) -> Result<(), Error> {
        let titles: Vec<_> = pages.iter().filter_map(CachedTitle::from_page).collect();
        if !titles.is_empty() {
            append(titles, chunks)?;
        }
        Ok(())
    }

    if pages.len() >= PARALLEL_ENCODE_MIN_PAGES {
        // Each batch serializes independently. Collect in input order so the
        // stored chunk order and the index's first-title-wins rule stay intact.
        let batches: Result<Vec<_>, Error> = pages
            .par_chunks(PAGES_PER_BATCH)
            .map(|pages| {
                let mut chunks = Vec::new();
                append_batch(pages, &mut chunks)?;
                Ok(chunks)
            })
            .collect();
        return Ok(batches?.into_iter().flatten().collect());
    }

    let mut chunks = Vec::new();
    for pages in pages.chunks(PAGES_PER_BATCH) {
        append_batch(pages, &mut chunks)?;
    }
    Ok(chunks)
}

pub(super) fn read(
    table: ReadOnlyTable<TitleKey, &'static [u8]>,
) -> Result<Vec<CachedTitle>, StorageError> {
    let mut rows = table.iter()?.peekable();
    let mut titles = Vec::<CachedTitle>::new();
    let mut positions = BTreeMap::<_, usize>::new();
    let mut aligned = AlignedVec::<16>::new();
    let mut batch = Vec::new();
    while rows.peek().is_some() {
        let mut remaining = BATCH_BYTES;
        while let Some(row) = rows.peek() {
            let len = row.as_ref().map_or(0, |(_, data)| data.value().len());
            if len > remaining && len <= BATCH_BYTES {
                break;
            }
            let (_, data) = rows.next().expect("peeked index row")?;
            if (1..=BATCH_BYTES).contains(&len) {
                batch.push(data);
                remaining -= len;
            }
        }
        for data in batch.drain(..) {
            let bytes = data.value();
            let bytes = if bytes.as_ptr().addr().is_multiple_of(16) {
                bytes
            } else {
                aligned.clear();
                aligned.extend_from_slice(bytes);
                &aligned
            };
            let Ok(archived) = rkyv::access::<ArchivedVec<ArchivedCachedTitle>, Error>(bytes)
            else {
                continue;
            };
            for title in archived.iter() {
                let key = (
                    matches!(title.media_type, ArchivedMediaKind::Manga),
                    title.id.to_native() as usize,
                );
                if let Some(&index) = positions.get(&key) {
                    // Keep the newest title fields, but don't hide a conflicting adult flag.
                    titles[index].is_adult |= title.is_adult;
                } else if titles.len() < MAX_TITLES
                    && let Ok(title) = rkyv::deserialize::<CachedTitle, Error>(title)
                {
                    positions.insert(key, titles.len());
                    titles.push(title);
                }
            }
        }
    }
    Ok(titles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use redb::{Database, ReadableDatabase, backends::InMemoryBackend};

    #[test]
    fn parallel_encoding_preserves_sequential_chunk_order_and_bytes() {
        let pages: Vec<_> = (0..PARALLEL_ENCODE_MIN_PAGES + 1)
            .map(|id| AnimePage {
                id,
                title: format!("Title {id}"),
                synonyms: vec!["a".repeat(MAX_TITLE_BYTES)],
                media_type: Some(MediaKind::Anime),
                is_adult: Some(false),
                ..Default::default()
            })
            .collect();
        let sequential: Vec<_> = pages
            .chunks(PAGES_PER_BATCH)
            .flat_map(|batch| encode(batch).unwrap())
            .collect();
        let parallel = encode(&pages).unwrap();
        assert_eq!(parallel.len(), sequential.len());
        for (actual, expected) in parallel.iter().zip(&sequential) {
            assert_eq!(actual.as_slice(), expected.as_slice());
        }
    }

    #[test]
    fn read_keeps_newest_titles_and_merges_adult_flags_past_the_cap() {
        fn title(id: usize, name: &str, media_type: MediaKind, is_adult: bool) -> CachedTitle {
            CachedTitle {
                id,
                title: name.into(),
                title_english: None,
                title_romaji: None,
                title_native: None,
                synonyms: Vec::new(),
                media_type,
                is_adult,
            }
        }

        let database = Database::builder()
            .create_with_backend(InMemoryBackend::new())
            .unwrap();
        let write = database.begin_write().unwrap();
        {
            let mut table = write.open_table(TITLES).unwrap();
            let newest = vec![
                title(1, "Newest anime", MediaKind::Anime, false),
                title(1, "Manga", MediaKind::Manga, false),
            ];
            let bytes = rkyv::to_bytes::<Error>(&newest).unwrap();
            table.insert((0, "newest", 0), bytes.as_slice()).unwrap();
            table.insert((1, "invalid", 0), &[0u8][..]).unwrap();
            for (chunk, start) in (2..MAX_TITLES).step_by(128).enumerate() {
                let filler: Vec<_> = (start..(start + 128).min(MAX_TITLES))
                    .map(|id| title(id, "Filler", MediaKind::Anime, false))
                    .collect();
                let bytes = rkyv::to_bytes::<Error>(&filler).unwrap();
                table
                    .insert((2, "filler", chunk as u64), bytes.as_slice())
                    .unwrap();
            }
            let oldest = vec![
                title(MAX_TITLES, "Over the cap", MediaKind::Anime, false),
                title(1, "Older anime", MediaKind::Anime, true),
            ];
            let bytes = rkyv::to_bytes::<Error>(&oldest).unwrap();
            table.insert((3, "oldest", 0), bytes.as_slice()).unwrap();
        }
        write.commit().unwrap();

        let transaction = database.begin_read().unwrap();
        let titles = read(transaction.open_table(TITLES).unwrap()).unwrap();
        assert_eq!(titles.len(), MAX_TITLES);
        assert_eq!(titles[0], title(1, "Newest anime", MediaKind::Anime, true));
        assert_eq!(titles[1], title(1, "Manga", MediaKind::Manga, false));
        assert!(!titles.iter().any(|title| title.id == MAX_TITLES));
    }
}
