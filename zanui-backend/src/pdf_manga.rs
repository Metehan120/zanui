//! Read PDF pages as PNGs using the optional Poppler command-line tools.
//!
//! This module does not execute PDF actions, but Poppler itself parses untrusted
//! native input. A subprocess and resource bounds are not a security sandbox.
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const MAX_DOCUMENT_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PAGES: usize = 10_000;
const MAX_INFO_BYTES: usize = 256 * 1024;
const MAX_PNG_BYTES: usize = 32 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 64 * 1024;
const RENDER_EDGE: u32 = 2048;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

/// A PDF whose pages can be rendered individually as PNG images.
pub struct PdfManga {
    path: PathBuf,
    identity: Metadata,
    names: Vec<String>,
}

impl PdfManga {
    pub fn open(path: &Path) -> Result<Self, String> {
        // Keep an absolute path without canonicalizing away a final symlink.
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| format!("Could not resolve PDF path: {e}"))?
                .join(path)
        };
        let (file, identity) = open_checked(&path, None)?;
        let output = run_tool("pdfinfo", &["-"], file, MAX_INFO_BYTES)?;
        check_path(&path, &identity)?;
        let text = std::str::from_utf8(&output)
            .map_err(|_| "pdfinfo returned non-UTF-8 output".to_string())?;
        let mut counts = text.lines().filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == "Pages").then_some(value.trim())
        });
        let count = counts
            .next()
            .ok_or("pdfinfo did not report a page count")?
            .parse::<usize>()
            .map_err(|_| "pdfinfo reported an invalid page count")?;
        if counts.next().is_some() || count == 0 || count > MAX_PAGES {
            return Err(format!("PDF page count must be between 1 and {MAX_PAGES}"));
        }
        let names = (1..=count).map(|page| format!("Page {page}")).collect();
        Ok(Self {
            path,
            identity,
            names,
        })
    }

    pub fn page_count(&self) -> usize {
        self.names.len()
    }

    pub fn page_name(&self, page: usize) -> Option<&str> {
        self.names.get(page).map(String::as_str)
    }

    pub fn read_page(&mut self, page: usize) -> Result<Vec<u8>, String> {
        if page >= self.page_count() {
            return Err("PDF page index out of range".into());
        }
        let (file, _) = open_checked(&self.path, Some(&self.identity))?;
        let page_number = (page + 1).to_string();
        let edge = RENDER_EDGE.to_string();
        let bytes = run_tool(
            "pdftoppm",
            &[
                "-f",
                &page_number,
                "-l",
                &page_number,
                "-singlefile",
                "-scale-to",
                &edge,
                "-png",
                "-",
            ],
            file,
            MAX_PNG_BYTES,
        )?;
        check_path(&self.path, &self.identity)?;
        validate_png(&bytes)?;
        Ok(bytes)
    }
}

fn same_identity(a: &Metadata, b: &Metadata) -> bool {
    if !a.is_file() || !b.is_file() || a.len() != b.len() || a.modified().ok() != b.modified().ok()
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        a.dev() == b.dev()
            && a.ino() == b.ino()
            && a.mtime() == b.mtime()
            && a.mtime_nsec() == b.mtime_nsec()
            && a.ctime() == b.ctime()
            && a.ctime_nsec() == b.ctime_nsec()
    }
    #[cfg(not(unix))]
    {
        // Other platforms do not provide a portable file identity in std.
        true
    }
}

fn check_path(path: &Path, expected: &Metadata) -> Result<(), String> {
    let current = fs::symlink_metadata(path).map_err(|e| format!("Could not inspect PDF: {e}"))?;
    if !same_identity(expected, &current) {
        return Err("PDF changed or was replaced; reopen it".into());
    }
    Ok(())
}

fn open_checked(path: &Path, expected: Option<&Metadata>) -> Result<(File, Metadata), String> {
    let before = fs::symlink_metadata(path).map_err(|e| format!("Could not inspect PDF: {e}"))?;
    if !before.is_file() {
        return Err("PDF must be a regular file, not a symlink".into());
    }
    if before.len() == 0 || before.len() > MAX_DOCUMENT_BYTES {
        return Err(format!(
            "PDF size must be between 1 and {MAX_DOCUMENT_BYTES} bytes"
        ));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NOFOLLOW prevents a final-component symlink race; O_NONBLOCK avoids
        // blocking if a regular file is swapped for a FIFO during opening.
        options.custom_flags(0x20000 | 0x800);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("Could not open PDF: {e}"))?;
    let opened = file
        .metadata()
        .map_err(|e| format!("Could not inspect opened PDF: {e}"))?;
    if !same_identity(&before, &opened)
        || expected.is_some_and(|expected| !same_identity(expected, &opened))
    {
        return Err("PDF changed or was replaced; reopen it".into());
    }
    check_path(path, &opened)?;
    // Pass the already checked handle to Poppler, not a separately resolved path.
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("Could not seek PDF: {e}"))?;
    Ok((file, opened))
}

enum PipeResult {
    Stdout(Result<Vec<u8>, String>),
    Stderr(Result<Vec<u8>, String>),
}

fn read_bounded(mut pipe: impl Read, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    pipe.by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Could not read subprocess output: {e}"))?;
    if bytes.len() > limit {
        return Err(format!("Subprocess output exceeded {limit} bytes"));
    }
    Ok(bytes)
}

fn run_tool(
    program: &str,
    args: &[&str],
    input: File,
    stdout_limit: usize,
) -> Result<Vec<u8>, String> {
    run_tool_with_timeout(program, args, input, stdout_limit, COMMAND_TIMEOUT)
}

fn run_tool_with_timeout(
    program: &str,
    args: &[&str],
    input: File,
    stdout_limit: usize,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let mut child = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::from(input))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!("Could not start {program} (install Poppler and ensure it is on PATH): {e}")
        })?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (tx, rx) = mpsc::channel();
    let stdout_tx = tx.clone();
    thread::spawn(move || {
        let _ = stdout_tx.send(PipeResult::Stdout(read_bounded(stdout, stdout_limit)));
    });
    thread::spawn(move || {
        let _ = tx.send(PipeResult::Stderr(read_bounded(stderr, MAX_STDERR_BYTES)));
    });

    let deadline = Instant::now() + timeout;
    let mut stdout = None;
    let mut stderr = None;
    let mut status = None;
    let result = loop {
        if Instant::now() >= deadline {
            break Err(format!("{program} timed out after {timeout:?}"));
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(value) => status = value,
                Err(e) => break Err(format!("Could not wait for {program}: {e}")),
            }
        }
        if status.is_some() && stdout.is_some() && stderr.is_some() {
            let status = status.expect("checked above");
            let stdout = stdout.take().expect("checked above");
            let stderr: Vec<u8> = stderr.take().expect("checked above");
            if status.success() {
                break Ok(stdout);
            }
            let detail = String::from_utf8_lossy(&stderr);
            let detail = detail.trim();
            break Err(if detail.is_empty() {
                format!("{program} failed with {status}")
            } else {
                format!("{program} failed with {status}: {detail}")
            });
        }
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(PipeResult::Stdout(Ok(bytes))) => stdout = Some(bytes),
            Ok(PipeResult::Stderr(Ok(bytes))) => stderr = Some(bytes),
            Ok(PipeResult::Stdout(Err(e))) | Ok(PipeResult::Stderr(Err(e))) => {
                break Err(format!("{program}: {e}"));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) if stdout.is_some() && stderr.is_some() => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break Err(format!("Could not collect {program} output"));
            }
        }
    };
    if result.is_err() {
        // Always reap the direct child, including on timeout or output overflow.
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn validate_png(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 24
        || &bytes[..8] != b"\x89PNG\r\n\x1a\n"
        || &bytes[8..12] != b"\0\0\0\r"
        || &bytes[12..16] != b"IHDR"
    {
        return Err("pdftoppm did not produce a valid PNG header".into());
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().expect("four bytes"));
    let height = u32::from_be_bytes(bytes[20..24].try_into().expect("four bytes"));
    if width == 0 || height == 0 || width > RENDER_EDGE || height > RENDER_EDGE {
        return Err("Rendered PDF page exceeds image dimensions".into());
    }
    Ok(())
}
