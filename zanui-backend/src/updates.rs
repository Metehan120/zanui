//! Asks GitHub for the latest release of ZanUI. Nothing is downloaded or installed.

use std::time::Duration;

use serde::Deserialize;

/// Always leads to the latest release.
pub const DOWNLOAD: &str = "https://github.com/Metehan120/zanui/releases/latest";
const LATEST: &str = "https://api.github.com/repos/Metehan120/zanui/releases/latest";
const LIMIT: usize = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);

/// Major, minor and patch.
pub type Version = [u32; 3];

/// Reads `0.2.1` or `v0.2.1`. Anything else, such as a beta, is not a version to update to.
pub fn parse(tag: &str) -> Option<Version> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut next = || parts.next()?.parse().ok();
    let version = [next()?, next()?, next()?];
    parts.next().is_none().then_some(version)
}

pub fn name([major, minor, patch]: Version) -> String {
    format!("{major}.{minor}.{patch}")
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

fn read(body: &[u8]) -> Result<Version, String> {
    let release: Release = serde_json::from_slice(body).map_err(|error| error.to_string())?;
    parse(&release.tag_name).ok_or_else(|| format!("unexpected version {:?}", release.tag_name))
}

/// The latest release, leaving out drafts and prereleases.
pub async fn latest() -> Result<Version, String> {
    read(&get(LATEST).await?)
}

/// Gets a small file without saying more than that ZanUI asks. GitHub wants a name, but has no
/// use for the installed version.
pub(crate) async fn get(url: &str) -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .user_agent("ZanUI")
        .timeout(TIMEOUT)
        .build()
        .map_err(|error| error.to_string())?;
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > LIMIT {
            return Err("the answer is too long".into());
        }
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(parse("0.2.1"), Some([0, 2, 1]));
        assert_eq!(parse("v1.10.0"), Some([1, 10, 0]));
        assert!(parse("0.10.0") > parse("0.9.9"));
        for tag in ["", "0.2", "0.2.1.4", "0.3.0-beta", "latest"] {
            assert_eq!(parse(tag), None, "{tag}");
        }
        assert_eq!(name([0, 2, 1]), "0.2.1");
    }

    #[test]
    fn release_answers_are_read() {
        assert_eq!(
            read(br#"{"tag_name":"0.2.1","draft":false}"#),
            Ok([0, 2, 1])
        );
        assert!(read(br#"{"tag_name":"nightly"}"#).is_err());
        assert!(read(b"<html>").is_err());
    }

    #[tokio::test]
    #[ignore = "asks GitHub"]
    async fn github_has_a_latest_release() {
        assert!(latest().await.unwrap() >= [0, 2, 0]);
    }
}
