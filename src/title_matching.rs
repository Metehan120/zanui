// Short queries already match many titles; keep those literal. The upper
// bound keeps the edit-distance work and scratch space small on the UI thread.
const MAX_FUZZY_LEN: usize = 64;
const DISTANCE_COLUMNS: usize = MAX_FUZZY_LEN + 3;

pub(crate) struct TypoQuery {
    chars: Vec<char>,
    limit: usize,
}

impl TypoQuery {
    pub(crate) fn new(query: &str) -> Option<Self> {
        let chars: Vec<_> = query.chars().take(MAX_FUZZY_LEN + 1).collect();
        let limit = match chars.len() {
            4..=7 => 1,
            8..=MAX_FUZZY_LEN => 2,
            _ => return None,
        };
        Some(Self { chars, limit })
    }

    pub(crate) fn distance(&self, title: &str) -> Option<usize> {
        let mut word_start = true;
        let mut best = None;
        for (index, ch) in title.char_indices() {
            let alphanumeric = ch.is_alphanumeric();
            if word_start
                && alphanumeric
                && let Some(distance) = self.prefix_distance(&title[index..])
            {
                best = Some(best.map_or(distance, |old: usize| old.min(distance)));
                if distance == 0 {
                    break;
                }
            }
            word_start = !alphanumeric;
        }
        best
    }

    // Compare against plausible prefix lengths at a word start. Adjacent
    // transpositions cost one edit, and only cells inside the edit band matter.
    fn prefix_distance(&self, title: &str) -> Option<usize> {
        let length = self.chars.len();
        let mut chars = ['\0'; DISTANCE_COLUMNS - 1];
        let mut count = 0;
        for ch in title.chars().take(length + self.limit) {
            chars[count] = ch;
            count += 1;
        }
        if count < length - self.limit {
            return None;
        }

        let outside = self.limit + 1;
        let mut older = [outside; DISTANCE_COLUMNS];
        let mut previous = older;
        for (j, cell) in previous[..=self.limit].iter_mut().enumerate() {
            *cell = j;
        }
        for (i, &ch) in self.chars.iter().enumerate() {
            let row = i + 1;
            let mut current = [outside; DISTANCE_COLUMNS];
            if row <= self.limit {
                current[0] = row;
            }
            for j in row.saturating_sub(self.limit).max(1)..=(row + self.limit).min(count) {
                current[j] = (previous[j] + 1)
                    .min(current[j - 1] + 1)
                    .min(previous[j - 1] + usize::from(ch != chars[j - 1]));
                if i > 0 && j > 1 && ch == chars[j - 2] && self.chars[i - 1] == chars[j - 1] {
                    current[j] = current[j].min(older[j - 2] + 1);
                }
            }
            older = previous;
            previous = current;
        }
        previous[length - self.limit..=count]
            .iter()
            .copied()
            .min()
            .filter(|&distance| distance <= self.limit)
    }
}

pub(crate) fn literal_rank(query: &str, key: &str, aliases: &[String]) -> Option<usize> {
    if key.starts_with(query) {
        Some(0)
    } else if key.contains(query) {
        Some(1)
    } else if aliases.iter().any(|alias| alias.contains(query)) {
        Some(2)
    } else {
        None
    }
}

pub(crate) fn typo_distance(typo: &TypoQuery, key: &str, aliases: &[String]) -> Option<usize> {
    std::iter::once(key)
        .chain(aliases.iter().map(String::as_str))
        .filter_map(|candidate| typo.distance(candidate))
        .min()
}

pub(crate) fn title_aliases<'a>(
    title: &str,
    aliases: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    aliases
        .into_iter()
        .filter(|alias| *alias != title)
        .map(str::to_lowercase)
        .collect()
}
