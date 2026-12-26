//! Provider verification in Settings authorizes requests to the verified
//! manifest's catalog host and to validated page URLs returned by that provider.
//! The descriptors remain untrusted input and are subject to URL validation
//! and the same HTTPS and DNS restrictions.

use std::collections::{BTreeSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue,
};
use reqwest::{Client, Request, StatusCode, Url};

use super::manga_plugins::ProviderPage;

const MAX_PAGES: usize = 1_000;
const MAX_URL_BYTES: usize = 16 * 1024;
const MAX_PAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_BUFFERED_PAGES: usize = 4;
const MAX_CATALOG_BYTES: usize = 512 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const API_KEY_HEADER: HeaderName = HeaderName::from_static("x-api-key");

pub struct RemoteChapter {
    pages: Vec<Url>,
    hosts: BTreeSet<String>,
    client: Client,
    page_locks: Vec<tokio::sync::Mutex<()>>,
    buffer: Mutex<PageBuffer>,
}

#[derive(Default)]
struct PageBuffer {
    pages: VecDeque<(usize, Arc<Vec<u8>>)>,
    bytes: usize,
}

impl PageBuffer {
    fn get(&mut self, page: usize) -> Option<Arc<Vec<u8>>> {
        let position = self.pages.iter().position(|(index, _)| *index == page)?;
        let entry = self.pages.remove(position)?;
        let bytes = Arc::clone(&entry.1);
        self.pages.push_back(entry);
        Some(bytes)
    }

    fn discard(&mut self, page: usize, bytes: &Arc<Vec<u8>>) {
        if let Some(position) = self
            .pages
            .iter()
            .position(|(index, cached)| *index == page && Arc::ptr_eq(cached, bytes))
            && let Some((_, rejected)) = self.pages.remove(position)
        {
            self.bytes -= rejected.len();
        }
    }

    fn insert(&mut self, page: usize, bytes: Arc<Vec<u8>>) {
        let size = bytes.len();
        if size > MAX_PAGE_BYTES {
            return;
        }
        while self.pages.len() >= MAX_BUFFERED_PAGES || self.bytes + size > MAX_PAGE_BYTES {
            let (_, oldest) = self.pages.pop_front().expect("buffer is not empty");
            self.bytes -= oldest.len();
        }
        self.bytes += size;
        self.pages.push_back((page, bytes));
    }
}

impl std::fmt::Debug for RemoteChapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteChapter")
            .field("page_count", &self.len())
            .field("hosts", &self.hosts)
            .finish_non_exhaustive()
    }
}

impl RemoteChapter {
    /// Validates the entire chapter without network access.
    pub fn new(pages: Vec<ProviderPage>) -> Result<Self, String> {
        if pages.is_empty() || pages.len() > MAX_PAGES {
            return Err(format!(
                "Remote chapter must have between 1 and {MAX_PAGES} pages"
            ));
        }

        let mut hosts = BTreeSet::new();
        let pages = pages
            .into_iter()
            .enumerate()
            .map(|(index, page)| {
                let url = page_url(&page.url)
                    .map_err(|reason| format!("Invalid remote page {}: {reason}", index + 1))?;
                hosts.insert(url.host_str().expect("validated hostname").to_owned());
                Ok(url)
            })
            .collect::<Result<Vec<_>, String>>()?;

        let client = remote_client().map_err(|_| "Could not initialize the remote page client")?;
        Ok(Self {
            page_locks: (0..pages.len())
                .map(|_| tokio::sync::Mutex::new(()))
                .collect(),
            buffer: Mutex::default(),
            pages,
            hosts,
            client,
        })
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    /// Canonical ASCII hostnames for the caller's approval prompt.
    pub fn hosts(&self) -> &BTreeSet<String> {
        &self.hosts
    }

    /// Fetches one zero-based page. Call only after approval of `hosts()`.
    /// The shared reader decoder must still validate the image bytes.
    pub async fn fetch(&self, page: usize) -> Result<Arc<Vec<u8>>, String> {
        self.fetch_with(page, || async {
            fetch(&self.client, self.page_request(page)?, ResponseKind::Page).await
        })
        .await
    }

    /// Removes bytes the reader could not decode so a retry can fetch them again.
    pub fn discard_buffered(&self, page: usize, bytes: &Arc<Vec<u8>>) {
        self.buffer
            .lock()
            .expect("page buffer poisoned")
            .discard(page, bytes);
    }

    async fn fetch_with<F: Future<Output = Result<Vec<u8>, String>>>(
        &self,
        page: usize,
        download: impl FnOnce() -> F,
    ) -> Result<Arc<Vec<u8>>, String> {
        let lock = self
            .page_locks
            .get(page)
            .ok_or("Remote page index out of range")?;
        // A foreground read joins a download of the same page without blocking other pages.
        let _in_flight = lock.lock().await;
        if let Some(bytes) = self.buffer.lock().expect("page buffer poisoned").get(page) {
            return Ok(bytes);
        }
        let bytes = Arc::new(download().await?);
        self.buffer
            .lock()
            .expect("page buffer poisoned")
            .insert(page, Arc::clone(&bytes));
        Ok(bytes)
    }

    fn page_request(&self, page: usize) -> Result<Request, &'static str> {
        let url = self
            .pages
            .get(page)
            .ok_or("Remote page index out of range")?;
        self.client
            .get(url.clone())
            .header(ACCEPT_ENCODING, "identity")
            .build()
            .map_err(|_| "Could not build the remote page request")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CatalogFormat {
    #[default]
    Json,
    Html,
}

impl CatalogFormat {
    fn mime(self) -> &'static str {
        match self {
            Self::Json => "application/json",
            Self::Html => "text/html",
        }
    }
}

/// Fetches bounded catalog bytes from a previously approved canonical hostname.
pub(super) async fn fetch_catalog(
    approved_host: &str,
    raw_url: &str,
    api_key: Option<HeaderValue>,
    format: CatalogFormat,
) -> Result<Vec<u8>, String> {
    let (client, request) = catalog_request(approved_host, raw_url, api_key, format)?;
    fetch(&client, request, ResponseKind::Catalog(format)).await
}

fn catalog_request(
    approved_host: &str,
    raw_url: &str,
    api_key: Option<HeaderValue>,
    format: CatalogFormat,
) -> Result<(Client, Request), &'static str> {
    let url = catalog_url(approved_host, raw_url)?;
    if format == CatalogFormat::Html && api_key.is_some() {
        return Err("HTML catalog requests cannot use an API key");
    }
    let client = remote_client().map_err(|_| "Could not initialize the remote catalog client")?;
    let mut request = client
        .get(url)
        .header(ACCEPT_ENCODING, "identity")
        .header(ACCEPT, format.mime())
        .build()
        .map_err(|_| "Could not build the remote catalog request")?;
    if let Some(mut key) = api_key {
        key.set_sensitive(true);
        request.headers_mut().insert(API_KEY_HEADER, key);
    }
    Ok((client, request))
}

/// Validates a catalog destination before the caller loads any credentials.
pub(super) fn catalog_url(approved_host: &str, raw_url: &str) -> Result<Url, &'static str> {
    if !public_hostname(approved_host) {
        return Err("Approved catalog host must be a canonical public DNS hostname");
    }
    let url = page_url(raw_url)?;
    if url.domain() != Some(approved_host) {
        return Err("Catalog URL host does not match the approved host");
    }
    Ok(url)
}

fn remote_client() -> reqwest::Result<Client> {
    Client::builder()
        .https_only(true)
        .user_agent(concat!("ZanUI/", env!("CARGO_PKG_VERSION")))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .referer(false)
        .no_gzip()
        .no_deflate()
        .no_brotli()
        .no_zstd()
        .dns_resolver(Arc::new(PublicDns))
        .timeout(REQUEST_TIMEOUT)
        .build()
}

#[derive(Clone, Copy)]
enum ResponseKind {
    Page,
    Catalog(CatalogFormat),
}

impl ResponseKind {
    fn check_size(self, len: u64) -> Result<(), &'static str> {
        let (limit, error) = match self {
            Self::Page => (MAX_PAGE_BYTES, "Remote page exceeds the 64 MiB size limit"),
            Self::Catalog(_) => (
                MAX_CATALOG_BYTES,
                "Remote catalog exceeds the 512 KiB size limit",
            ),
        };
        if len > limit as u64 {
            Err(error)
        } else {
            Ok(())
        }
    }
}

async fn fetch(client: &Client, request: Request, kind: ResponseKind) -> Result<Vec<u8>, String> {
    let name = match kind {
        ResponseKind::Page => "page",
        ResponseKind::Catalog(_) => "catalog",
    };
    // Do not forward reqwest errors or log requests containing signed URLs or keys.
    let mut response = client.execute(request).await.map_err(|err| {
        if err.is_timeout() {
            format!("Remote {name} request timed out")
        } else {
            format!("Could not connect to the remote {name} host or complete the request")
        }
    })?;
    if response.status() != StatusCode::OK {
        return Err(format!(
            "Remote {name} request returned HTTP {}",
            response.status().as_u16()
        ));
    }
    if !allowed_content_type(response.headers(), kind) {
        return Err(format!("Remote {name} has an unsupported content type"));
    }
    if response
        .headers()
        .get_all(CONTENT_ENCODING)
        .iter()
        .any(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"))
    {
        return Err(format!("Remote {name} has an unsupported content encoding"));
    }
    if let Some(len) = response.content_length() {
        kind.check_size(len)?;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| {
        if err.is_timeout() {
            format!("Remote {name} request timed out")
        } else {
            format!("Could not read the remote {name} response")
        }
    })? {
        kind.check_size(bytes.len().saturating_add(chunk.len()) as u64)?;
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(format!("Remote {name} response was empty"));
    }
    Ok(bytes)
}

fn page_url(raw: &str) -> Result<Url, &'static str> {
    if raw.len() > MAX_URL_BYTES
        || raw
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\')
    {
        return Err("URL is too long or contains disallowed characters");
    }
    let (scheme, rest) = raw
        .split_once("://")
        .ok_or("Expected an absolute HTTPS URL")?;
    if !scheme.eq_ignore_ascii_case("https") {
        return Err("Expected an absolute HTTPS URL");
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Check the raw authority too: the URL parser can erase empty userinfo.
    if authority.is_empty() || authority.contains('@') {
        return Err("URL must have a hostname and no credentials");
    }
    let url = Url::parse(raw).map_err(|_| "Malformed URL")?;
    if url.port_or_known_default() != Some(443) || url.fragment().is_some() {
        return Err("URL must use the default HTTPS port and have no fragment");
    }
    if !url.domain().is_some_and(public_hostname) {
        return Err("URL must name a public DNS hostname, not an IP address");
    }
    Ok(url)
}

pub(super) fn public_hostname(host: &str) -> bool {
    // Use canonical lowercase DNS labels only, without single-label names or trailing dots.
    host.len() <= 253
        && host.contains('.')
        && host.parse::<IpAddr>().is_err()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && ![
            "alt",
            "arpa",
            "corp",
            "example",
            "example.com",
            "example.net",
            "example.org",
            "home",
            "internal",
            "invalid",
            "lan",
            "local",
            "localdomain",
            "localhost",
            "onion",
            "test",
        ]
        .iter()
        .any(|suffix| {
            host == *suffix
                || host
                    .strip_suffix(suffix)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        })
}

struct PublicDns;

impl Resolve for PublicDns {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_ascii_lowercase();
        Box::pin(async move {
            if !public_hostname(&host) {
                return Err(std::io::Error::other("Disallowed remote page hostname").into());
            }
            // Resolve an absolute name to avoid search-domain expansion. Return these
            // exact socket addresses to the connector; it must not resolve again.
            let addresses = tokio::net::lookup_host((format!("{host}."), 443)).await?;
            let addresses = checked_addresses(addresses)?;
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

fn checked_addresses(
    addresses: impl Iterator<Item = SocketAddr>,
) -> std::io::Result<Vec<SocketAddr>> {
    let addresses: Vec<_> = addresses.collect();
    if addresses.is_empty() || addresses.iter().any(|addr| !public_ip(addr.ip())) {
        return Err(std::io::Error::other(
            "Remote page DNS did not return only public addresses",
        ));
    }
    Ok(addresses)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            // Reject the full special-purpose blocks, even where IANA lists exceptions.
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            let [first, second, ..] = ip.segments();
            // Limit IPv6 to 2000::/3 global unicast, minus special-purpose space,
            // 6to4 and documentation. This also excludes mapped IPv4 and NAT64.
            (0x2000..=0x3fff).contains(&first)
                && !matches!(
                    (first, second),
                    (0x2001, 0..=0x01ff | 0x0db8) | (0x2002 | 0x3fff, _)
                )
        }
    }
}

fn allowed_content_type(headers: &HeaderMap, kind: ResponseKind) -> bool {
    let mut values = headers.get_all(CONTENT_TYPE).iter();
    let Some(value) = values.next().and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let mime = value.split(';').next().unwrap_or_default().trim();
    let allowed: &[&str] = match kind {
        ResponseKind::Page => &[
            "image/jpeg",
            "image/png",
            "image/webp",
            "image/gif",
            "image/avif",
            "application/octet-stream",
        ],
        ResponseKind::Catalog(format) => {
            return values.next().is_none()
                && !value.contains(',')
                && mime.eq_ignore_ascii_case(format.mime());
        }
    };
    values.next().is_none()
        && allowed
            .iter()
            .any(|allowed| mime.eq_ignore_ascii_case(allowed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str) -> ProviderPage {
        ProviderPage {
            url: url.to_owned(),
        }
    }

    #[tokio::test]
    async fn canonical_hosts_and_page_order() {
        let chapter = RemoteChapter::new(vec![
            page("https://CDN.manga-provider.com:443/1.png?signature=secret"),
            page("https://bücher.manga-provider.com/2.jpg"),
            page("https://cdn.manga-provider.com/3.webp"),
        ])
        .unwrap();
        assert_eq!(chapter.len(), 3);
        assert_eq!(
            chapter.hosts(),
            &BTreeSet::from([
                "cdn.manga-provider.com".to_owned(),
                "xn--bcher-kva.manga-provider.com".to_owned(),
            ])
        );
        assert_eq!(chapter.pages[0].query(), Some("signature=secret"));
        assert_eq!(chapter.pages[1].path(), "/2.jpg");
        assert_eq!(chapter.pages[2].path(), "/3.webp");
        assert!(!format!("{chapter:?}").contains("secret"));
        assert_eq!(
            chapter.fetch(3).await.unwrap_err(),
            "Remote page index out of range"
        );
    }

    #[tokio::test]
    async fn overlapping_prefetch_and_reader_share_one_download() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let chapter =
            RemoteChapter::new(vec![page("https://cdn.manga-provider.com/1.png")]).unwrap();
        let calls = AtomicUsize::new(0);
        let download = || async {
            calls.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
            Ok(vec![1, 2, 3])
        };
        let (prefetched, visible) = tokio::join!(
            chapter.fetch_with(0, download),
            chapter.fetch_with(0, download)
        );
        let prefetched = prefetched.unwrap();
        assert!(Arc::ptr_eq(&prefetched, &visible.unwrap()));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        chapter.discard_buffered(0, &prefetched);
        let replacement = chapter.fetch_with(0, download).await.unwrap();
        chapter.discard_buffered(0, &prefetched);
        assert!(Arc::ptr_eq(
            &replacement,
            &chapter.fetch_with(0, download).await.unwrap()
        ));
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn page_buffer_evicts_oldest_entries_by_count_and_bytes() {
        let mut buffer = PageBuffer::default();
        for index in 0..MAX_BUFFERED_PAGES {
            buffer.insert(index, Arc::new(vec![1]));
        }
        assert!(buffer.get(0).is_some());
        buffer.insert(MAX_BUFFERED_PAGES, Arc::new(vec![2]));
        assert!(buffer.get(1).is_none());
        assert!(buffer.get(0).is_some());
        let full = Arc::new(vec![0; MAX_PAGE_BYTES]);
        let index = MAX_BUFFERED_PAGES + 1;
        buffer.insert(index, full);
        assert_eq!(buffer.bytes, MAX_PAGE_BYTES);
        assert!(buffer.get(0).is_none());
        assert!(buffer.get(index).is_some());
        buffer.insert(index + 1, Arc::new(vec![3]));
        assert_eq!(buffer.bytes, 1);
    }

    #[test]
    fn rejects_unsafe_page_urls() {
        for url in [
            "http://cdn.manga-provider.com/page",
            "//cdn.manga-provider.com/page",
            "https:///cdn.manga-provider.com",
            "https://user:pass@cdn.manga-provider.com",
            "https://@cdn.manga-provider.com",
            "https://cdn.manga-provider.com:444/page",
            "https://cdn.manga-provider.com/page#",
            "https://cdn.manga-provider.com./page",
            "https://127.0.0.1/page",
            "https://8.8.8.8/page",
            "https://0x7f000001/page",
            "https://2130706433/page",
            "https://[::ffff:127.0.0.1]/page",
            "https://[2606:4700::1]/page",
            "https://printer/page",
            "https://printer.local/page",
            "https://foo.localhost/page",
            "https://foo.home.arpa/page",
            "https://foo.internal/page",
            "https://foo.test/page",
            "https://foo.example.org/page",
            "https://bad_.manga-provider.com/page",
            "https://cdn.manga-provider.com\\@other.com/page",
        ] {
            assert!(page_url(url).is_err(), "accepted {url}");
        }
        assert!(
            page_url(&format!(
                "https://cdn.manga-provider.com/{}",
                "x".repeat(MAX_URL_BYTES)
            ))
            .is_err()
        );
    }

    #[test]
    fn rejects_bad_chapter_counts_and_redacts_errors() {
        assert!(RemoteChapter::new(vec![]).is_err());
        assert!(
            RemoteChapter::new(
                (0..=MAX_PAGES)
                    .map(|_| page("https://cdn.manga-provider.com"))
                    .collect()
            )
            .is_err()
        );
        let err = RemoteChapter::new(vec![
            page("https://cdn.manga-provider.com/1"),
            page("https://user:password@cdn.manga-provider.com/2?signature=secret"),
        ])
        .unwrap_err();
        assert!(err.contains("page 2"));
        assert!(!err.contains("secret") && !err.contains("password"));
    }

    #[test]
    fn rejects_nonglobal_addresses() {
        for ip in [
            "0.0.0.0",
            "10.1.2.3",
            "100.64.0.0",
            "100.127.255.255",
            "127.42.0.1",
            "169.254.169.254",
            "172.16.0.0",
            "172.31.255.255",
            "192.0.0.9",
            "192.0.2.1",
            "192.88.99.2",
            "192.168.0.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::8.8.8.8",
            "::ffff:127.0.0.1",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
            "64:ff9b:1::1",
            "100::1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:1::",
            "3fff::1",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "accepted {ip}");
        }
        for ip in [
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.0",
            "172.32.0.0",
            "2606:4700::1",
            "2a00:1450::1",
        ] {
            assert!(public_ip(ip.parse().unwrap()), "rejected {ip}");
        }
    }

    #[test]
    fn dns_checks_all_answers() {
        let public = "8.8.8.8:443".parse().unwrap();
        let private = "[::ffff:127.0.0.1]:443".parse().unwrap();
        assert_eq!(
            checked_addresses([public].into_iter()).unwrap(),
            vec![public]
        );
        assert!(checked_addresses([public, private].into_iter()).is_err());
        assert!(checked_addresses(std::iter::empty()).is_err());
    }

    #[test]
    fn content_type_must_be_supported_and_unambiguous() {
        let mut headers = HeaderMap::new();
        assert!(!allowed_content_type(&headers, ResponseKind::Page));
        for mime in [
            "IMAGE/JPEG; name=page.jpg",
            "image/avif",
            "application/octet-stream",
        ] {
            headers.insert(CONTENT_TYPE, mime.parse().unwrap());
            assert!(allowed_content_type(&headers, ResponseKind::Page));
        }
        headers.append(CONTENT_TYPE, "image/png".parse().unwrap());
        assert!(!allowed_content_type(&headers, ResponseKind::Page));
        for mime in ["text/html", "image/svg+xml", "image/png, text/html"] {
            headers.insert(CONTENT_TYPE, mime.parse().unwrap());
            assert!(!allowed_content_type(&headers, ResponseKind::Page));
        }
    }

    #[test]
    fn approved_catalog_hostname_must_be_canonical() {
        assert!(public_hostname("catalog.manga-provider.com"));
        assert!(public_hostname("xn--bcher-kva.manga-provider.com"));
        for host in [
            "Catalog.manga-provider.com",
            "catalog.LOCAL",
            "catalog.manga-provider.com.",
            "bücher.manga-provider.com",
            "catalog.local",
            "127.0.0.1",
            "8.8.8.8",
        ] {
            assert!(!public_hostname(host), "accepted {host}");
        }
    }

    #[test]
    fn catalog_request_attaches_only_a_sensitive_key_to_the_approved_host() {
        let approved = "catalog.manga-provider.com";
        let raw_url = "https://CATALOG.manga-provider.com:443/data";
        let key = HeaderValue::from_static("dummy-catalog-key");
        let (_, request) =
            catalog_request(approved, raw_url, Some(key.clone()), CatalogFormat::Json).unwrap();
        assert_eq!(request.url().scheme(), "https");
        assert_eq!(request.url().domain(), Some(approved));
        assert_eq!(request.url().port_or_known_default(), Some(443));
        assert!(!request.url().as_str().contains("dummy-catalog-key"));
        let value = &request.headers()["x-api-key"];
        assert!(value.is_sensitive());
        assert_eq!(value, &key);
        assert!(!format!("{request:?}").contains("dummy-catalog-key"));

        let (_, request) = catalog_request(approved, raw_url, None, CatalogFormat::Json).unwrap();
        assert!(!request.headers().contains_key("x-api-key"));
    }

    #[test]
    fn page_requests_to_the_catalog_host_have_no_key() {
        let chapter =
            RemoteChapter::new(vec![page("https://catalog.manga-provider.com/page.png")]).unwrap();
        let request = chapter.page_request(0).unwrap();
        assert!(!request.headers().contains_key("x-api-key"));
    }

    #[test]
    fn rejects_unapproved_or_unsafe_catalog_urls_before_request() {
        let approved = "catalog.manga-provider.com";
        let url = catalog_url(
            approved,
            "https://CATALOG.manga-provider.com:443/data?signature=secret",
        )
        .unwrap();
        assert_eq!(url.domain(), Some(approved));
        assert_eq!(url.query(), Some("signature=secret"));
        let key = HeaderValue::from_static("dummy-catalog-key");
        let err = catalog_request(
            approved,
            "https://sub.catalog.manga-provider.com/data?signature=secret",
            Some(key.clone()),
            CatalogFormat::Json,
        )
        .unwrap_err();
        assert_eq!(err, "Catalog URL host does not match the approved host");
        for raw_url in [
            "https://@catalog.manga-provider.com/data?signature=secret",
            "https://user:password@catalog.manga-provider.com/data?signature=secret",
            "http://catalog.manga-provider.com/data?signature=secret",
            "https://catalog.manga-provider.com:444/data?signature=secret",
            "https://127.0.0.1/data?signature=secret",
        ] {
            let err = catalog_request(approved, raw_url, Some(key.clone()), CatalogFormat::Json)
                .unwrap_err();
            assert!(!err.contains("secret") && !err.contains("password"));
            assert!(!err.contains("dummy-catalog-key"));
        }
        assert!(catalog_url("Catalog.manga-provider.com", url.as_str()).is_err());
    }

    #[test]
    fn catalog_requires_one_json_content_type() {
        let json = ResponseKind::Catalog(CatalogFormat::Json);
        let mut headers = HeaderMap::new();
        assert!(!allowed_content_type(&headers, json));
        headers.insert(
            CONTENT_TYPE,
            "APPLICATION/JSON; charset=utf-8".parse().unwrap(),
        );
        assert!(allowed_content_type(&headers, json));
        headers.append(CONTENT_TYPE, "application/json".parse().unwrap());
        assert!(!allowed_content_type(&headers, json));
        for mime in [
            "text/html",
            "application/octet-stream",
            "application/json, text/html",
            "application/json; charset=utf-8, text/html",
        ] {
            headers.insert(CONTENT_TYPE, mime.parse().unwrap());
            assert!(!allowed_content_type(&headers, json));
        }
    }

    #[test]
    fn html_catalog_is_explicit_credential_free_and_same_host() {
        let host = "catalog.manga-provider.com";
        let url = "https://catalog.manga-provider.com/data";
        let (_, request) = catalog_request(host, url, None, CatalogFormat::Html).unwrap();
        assert_eq!(request.headers()[ACCEPT], "text/html");
        assert!(
            catalog_request(
                host,
                url,
                Some(HeaderValue::from_static("secret")),
                CatalogFormat::Html
            )
            .is_err()
        );
        assert!(
            catalog_request(
                host,
                "https://other.manga-provider.com/data",
                None,
                CatalogFormat::Html
            )
            .is_err()
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        assert!(allowed_content_type(
            &headers,
            ResponseKind::Catalog(CatalogFormat::Html)
        ));
        assert!(!allowed_content_type(
            &headers,
            ResponseKind::Catalog(CatalogFormat::Json)
        ));
        assert!(!allowed_content_type(&headers, ResponseKind::Page));
    }

    #[test]
    fn catalog_size_limit_is_inclusive() {
        let limit = 512 * 1024;
        let catalog = ResponseKind::Catalog(CatalogFormat::Json);
        assert!(catalog.check_size(limit).is_ok());
        assert!(catalog.check_size(limit + 1).is_err());
        assert!(ResponseKind::Page.check_size(limit + 1).is_ok());
    }
}
