//! Checksums for standalone files, outside redb's storage layer.

use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
};

use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

pub const DIGEST_LEN: usize = 32;
pub const ARCHIVE_MAGIC: &[u8; 16] = b"ZANUI-SHA256-01\0";
pub const ARCHIVE_OVERHEAD: usize = ARCHIVE_MAGIC.len() + DIGEST_LEN;

pub fn digest(bytes: &[u8]) -> [u8; DIGEST_LEN] {
    Sha256::digest(bytes).into()
}

/// `bytes` begins with a SHA-256 digest, followed by the exact hashed bytes.
pub fn verified_payload(bytes: &[u8]) -> Result<&[u8], &'static str> {
    let (expected, payload) = bytes
        .split_at_checked(DIGEST_LEN)
        .ok_or("Missing file checksum")?;
    if expected != digest(payload) {
        return Err("File checksum mismatch");
    }
    Ok(payload)
}

pub fn archive_payload(bytes: &[u8]) -> Result<&[u8], &'static str> {
    verified_payload(
        bytes
            .strip_prefix(ARCHIVE_MAGIC)
            .ok_or("Unsupported checksummed archive")?,
    )
}

pub fn write_archive(mut writer: impl Write, payload: &[u8]) -> std::io::Result<()> {
    writer.write_all(ARCHIVE_MAGIC)?;
    writer.write_all(&digest(payload))?;
    writer.write_all(payload)
}

fn hex_digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(DIGEST_LEN * 2);
    for byte in digest(bytes) {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

/// Verify the exact JSON payload text, without reserializing it.
pub fn json_payload(bytes: &[u8]) -> Result<&[u8], String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Envelope<'a> {
        zanui_sha256_v1: &'a str,
        #[serde(borrow)]
        payload: &'a RawValue,
    }

    let envelope: Envelope<'_> = serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid checksummed JSON: {error}"))?;
    let payload = envelope.payload.get().as_bytes();
    if hex_digest(payload) != envelope.zanui_sha256_v1 {
        return Err("JSON file checksum mismatch".into());
    }
    Ok(payload)
}

pub fn seal_json(json: &str) -> String {
    let json = json.trim();
    format!(
        "{{\n  \"zanui_sha256_v1\": \"{}\",\n  \"payload\": {json}\n}}\n",
        hex_digest(json.as_bytes())
    )
}

/// Publish only after the complete, private temporary file has been synced.
/// Never replace an existing export, including one created during the write.
pub fn write_json_export(path: &Path, json: &str, max_bytes: u64) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if json.len() as u64 > max_bytes {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "JSON export exceeds its size limit",
        ));
    }
    if path.file_name().is_none() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "Export path must name a file",
        ));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(json.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

/// Replace a managed local file with a complete, private copy.
pub fn replace_local_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

pub fn open_regular_import(path: &Path) -> std::io::Result<File> {
    use std::io::{Error, ErrorKind};
    let expected = fs::symlink_metadata(path)?;
    let invalid = || {
        Error::new(
            ErrorKind::InvalidInput,
            "Import must be a stable regular file, not a symlink",
        )
    };
    if !expected.is_file() {
        return Err(invalid());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x20000 | 0x800); // O_NOFOLLOW | O_NONBLOCK
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    let current = fs::symlink_metadata(path)?;
    if !opened.is_file() || !current.is_file() {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let identity = |meta: &fs::Metadata| (meta.dev(), meta.ino());
        if identity(&opened) != identity(&expected) || identity(&opened) != identity(&current) {
            return Err(invalid());
        }
    }
    Ok(file)
}
