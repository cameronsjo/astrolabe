//! FORK(browser): person-only single-file local PDF validation.
//!
//! `agent::allowed_url` stays strictly `http`, `https`, and `about:blank` only.
//! A person-profile `WKWebView` pane may open one explicit `file:///.../*.pdf`
//! document when initiated by the person (`browser.open` / `browser.navigate`),
//! with WebKit's read access sandboxed strictly to that single file URL (both
//! arguments to `loadFileURL:allowingReadAccessToURL:` equal the PDF file URL).

#![cfg_attr(not(all(target_os = "macos", feature = "browser-webkit")), allow(dead_code))]

#[cfg(unix)]
use std::fs::OpenOptions;
#[cfg(unix)]
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

/// PDF file signature required in the first five bytes of any allowed local PDF.
const PDF_MAGIC: &[u8; 5] = b"%PDF-";

/// Strictly parses a `file:///...` URL into an absolute POSIX path without
/// touching the filesystem.
///
/// Rejects:
/// - non-`file` schemes (case-insensitive scheme accepted)
/// - non-empty hosts (`file://localhost/...`, `file://host/...`) and `file:////...`
/// - queries (`?`), fragments (`#`), backslashes (`\`), and control characters
/// - percent-encoded NUL (`%00`) or path separators (`%2f`, `%5c`, any case)
/// - invalid percent escapes or invalid UTF-8 after decoding
/// - decoded NUL, backslash, or control characters
/// - relative paths or any `.` / `..` traversal component after decoding
/// - paths without a non-empty file stem and `.pdf` extension (case-insensitive)
fn parse_local_pdf_url(url: &str) -> Option<PathBuf> {
    let (scheme, rest) = url.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let path_raw = rest.strip_prefix("//")?;
    // Empty host only: `file:///...` (reject `file://host/...` and `file:////...`).
    if !path_raw.starts_with('/') || path_raw.starts_with("//") {
        return None;
    }
    if path_raw.contains(['?', '#', '\\']) || path_raw.chars().any(char::is_control) {
        return None;
    }

    let bytes = path_raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = bytes.get(i + 1).copied()?;
            let lo = bytes.get(i + 2).copied()?;
            let byte = decode_hex_pair(hi, lo)?;
            // Reject encoded NUL and encoded path separators before decoding.
            if matches!(byte, b'\0' | b'/' | b'\\') {
                return None;
            }
            decoded.push(byte);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }

    let path_str = String::from_utf8(decoded).ok()?;
    if path_str.contains(['\0', '\\']) || path_str.chars().any(char::is_control) {
        return None;
    }

    // Reject empty segments (`//`), `.`, and `..` anywhere in the decoded path.
    // `Path::components()` normalizes away interior `.` segments, so inspect raw segments.
    let rel = path_str.strip_prefix('/')?;
    if rel.split('/').any(|seg| matches!(seg, "" | "." | "..")) {
        return None;
    }

    let path = Path::new(&path_str);
    for comp in path.components() {
        if matches!(comp, Component::CurDir | Component::ParentDir) {
            return None;
        }
    }
    if !path.file_stem().is_some_and(|s| !s.is_empty()) {
        return None;
    }
    if !path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return None;
    }
    Some(path.to_path_buf())
}

fn decode_hex_pair(hi: u8, lo: u8) -> Option<u8> {
    let h = (hi as char).to_digit(16)? as u8;
    let l = (lo as char).to_digit(16)? as u8;
    Some((h << 4) | l)
}

/// Validates `url` as a single local regular PDF file and returns its path.
///
/// Enforces strict URL parsing via [`parse_local_pdf_url`], rejects symlinks,
/// FIFOs, directories, and devices via `symlink_metadata`, opens with
/// `O_NONBLOCK | O_NOFOLLOW` on Unix, re-verifies `metadata.is_file()` on the
/// open descriptor, and confirms the first 5 bytes equal `b"%PDF-"`.
///
/// Note on TOCTOU: `WKWebView::loadFileURL:allowingReadAccessToURL:` accepts an
/// `NSURL` path rather than an open file descriptor, so there is an inherent
/// time-of-check-to-time-of-use window between descriptor validation here and
/// WebKit reopening the path. A local process with write access to the file's
/// parent directory could replace the entry during that window.
pub fn local_pdf_path(url: &str) -> Option<PathBuf> {
    #[cfg(not(unix))]
    {
        let _ = url;
        None
    }
    #[cfg(unix)]
    {
        let path = parse_local_pdf_url(url)?;
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return None;
        }

        let mut opts = OpenOptions::new();
        opts.read(true);
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
        }
        let mut file = opts.open(&path).ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut magic = [0u8; 5];
        file.read_exact(&mut magic).ok()?;
        if &magic != PDF_MAGIC {
            return None;
        }
        Some(path)
    }
}

/// Person-profile gate for opening a single local PDF file.
/// Agent-profile panes MUST NEVER open local PDFs.
pub fn allow_local_pdf_open(url: &str, agent_profile: bool) -> Option<PathBuf> {
    if agent_profile {
        return None;
    }
    local_pdf_path(url)
}

/// Checks whether a main-frame `file://` navigation matches the exact single
/// local PDF path explicitly allowed for a person-profile pane.
pub fn matches_allowed_local_pdf(allowed: Option<&Path>, agent_profile: bool, candidate_url: &str) -> bool {
    if agent_profile {
        return false;
    }
    let Some(allowed_path) = allowed else {
        return false;
    };
    let Some(candidate_path) = parse_local_pdf_url(candidate_url) else {
        return false;
    };
    candidate_path == allowed_path
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[cfg(unix)]
    fn test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("herdr-pdf-test-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    fn file_url(path: &Path) -> String {
        let raw = path.to_str().unwrap();
        let encoded = raw.replace(' ', "%20");
        format!("file://{encoded}")
    }

    #[test]
    fn parse_local_pdf_url_validates_posix_urls_on_all_platforms() {
        let expected = PathBuf::from("/docs/sample.pdf");
        assert_eq!(parse_local_pdf_url("file:///docs/sample.pdf").as_deref(), Some(expected.as_path()));
        assert_eq!(parse_local_pdf_url("FILE:///docs/UPPER.PDF").as_deref(), Some(Path::new("/docs/UPPER.PDF")));
        assert!(matches_allowed_local_pdf(Some(&expected), false, "file:///docs/sample.pdf"));
        assert!(!matches_allowed_local_pdf(Some(&expected), true, "file:///docs/sample.pdf"));
        assert!(!matches_allowed_local_pdf(Some(&expected), false, "file:///docs/other.pdf"));
        for bad in [
            "file:///docs/sample.pdf?download=1",
            "file:///docs/sample.pdf#page=2",
            "file://localhost/docs/sample.pdf",
            "file:///docs/../sample.pdf",
            "file:///docs/./sample.pdf",
            "file:///docs/%2e%2e/sample.pdf",
            "file:///docs/sub%2fsample.pdf",
            "file:///docs/sub%5csample.pdf",
            "file:///docs/sample%00.pdf",
            "file:////docs/sample.pdf",
            "file:///",
            "file:///docs/.pdf",
            "http://example.com/sample.pdf",
        ] {
            assert_eq!(parse_local_pdf_url(bad), None, "must reject {bad:?}");
        }
        #[cfg(not(unix))]
        assert_eq!(local_pdf_path("file:///docs/sample.pdf"), None);
    }

    #[cfg(unix)]
    #[test]
    fn accepts_regular_local_pdf_with_valid_magic_and_rejects_agent_profile() {
        let dir = test_dir("ok");
        let pdf = dir.join("sample.pdf");
        std::fs::write(&pdf, b"%PDF-1.7\n%test\n").unwrap();
        let url = file_url(&pdf);

        // `agent::allowed_url` remains strictly unchanged.
        assert!(!super::super::agent::allowed_url(&url));

        // Person profile allows the verified PDF.
        assert_eq!(local_pdf_path(&url).as_deref(), Some(pdf.as_path()));
        assert_eq!(allow_local_pdf_open(&url, false).as_deref(), Some(pdf.as_path()));
        // Case-insensitive scheme and extension.
        let upper = format!("FILE://{}.PDF", dir.join("UPPER").to_str().unwrap());
        let upper_path = dir.join("UPPER.PDF");
        std::fs::write(&upper_path, b"%PDF-1.4\n").unwrap();
        assert_eq!(local_pdf_path(&upper).as_deref(), Some(upper_path.as_path()));
        // Percent-encoded spaces decode safely.
        let spaced = dir.join("my report.pdf");
        std::fs::write(&spaced, b"%PDF-2.0\n").unwrap();
        assert_eq!(local_pdf_path(&file_url(&spaced)).as_deref(), Some(spaced.as_path()));

        // Agent profile MUST fail closed.
        assert_eq!(allow_local_pdf_open(&url, true), None);
        assert!(!matches_allowed_local_pdf(Some(&pdf), true, &url));

        // Exact allowlist match permits only the active PDF, never a sibling.
        assert!(matches_allowed_local_pdf(Some(&pdf), false, &url));
        assert!(!matches_allowed_local_pdf(Some(&pdf), false, &file_url(&spaced)));
        assert!(!matches_allowed_local_pdf(None, false, &url));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_non_pdf_magic_bytes_and_short_files() {
        let dir = test_dir("magic");
        let fake = dir.join("fake.pdf");
        std::fs::write(&fake, b"<html>not a pdf</html>").unwrap();
        assert_eq!(local_pdf_path(&file_url(&fake)), None);

        let short = dir.join("short.pdf");
        std::fs::write(&short, b"%PDF").unwrap();
        assert_eq!(local_pdf_path(&file_url(&short)), None);

        let txt = dir.join("note.txt");
        std::fs::write(&txt, b"%PDF-1.7\n").unwrap();
        assert_eq!(local_pdf_path(&file_url(&txt)), None);

        let dir_pdf = dir.join("folder.pdf");
        std::fs::create_dir(&dir_pdf).unwrap();
        assert_eq!(local_pdf_path(&file_url(&dir_pdf)), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_and_fifos() {
        let dir = test_dir("special");
        let real = dir.join("real.pdf");
        std::fs::write(&real, b"%PDF-1.7\n").unwrap();

        let link = dir.join("link.pdf");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(local_pdf_path(&file_url(&link)), None);

        let fifo = dir.join("pipe.pdf");
        let c_path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: valid NUL-terminated path string and mode bits.
        let rc = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
        assert_eq!(rc, 0, "mkfifo failed");
        assert_eq!(local_pdf_path(&file_url(&fifo)), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_traversal_query_fragment_host_and_encoded_separators() {
        let dir = test_dir("bad-urls");
        let pdf = dir.join("doc.pdf");
        std::fs::write(&pdf, b"%PDF-1.7\n").unwrap();
        let raw = pdf.to_str().unwrap();

        let rejected = [
            format!("file://{raw}?download=1"),
            format!("file://{raw}#page=2"),
            format!("file://localhost{raw}"),
            format!("file://evil.example{raw}"),
            format!("file://{}/../doc.pdf", dir.to_str().unwrap()),
            format!("file://{}/./doc.pdf", dir.to_str().unwrap()),
            format!("file://{}/%2e%2e/doc.pdf", dir.to_str().unwrap()),
            format!("file://{}/%2E%2e/doc.pdf", dir.to_str().unwrap()),
            format!("file://{}/%2e/doc.pdf", dir.to_str().unwrap()),
            format!("file://{}/sub%2fdoc.pdf", dir.to_str().unwrap()),
            format!("file://{}/sub%2Fdoc.pdf", dir.to_str().unwrap()),
            format!("file://{}/sub%5cdoc.pdf", dir.to_str().unwrap()),
            format!("file://{}/doc%00.pdf", dir.to_str().unwrap()),
            format!("file://{raw}\0"),
            format!("file://{raw}\n"),
            format!("file:///{raw}"),
            format!("http://example.com/doc.pdf"),
            "file:///".to_owned(),
            "file://relative.pdf".to_owned(),
            "file:///bad%ZZ.pdf".to_owned(),
            format!("file://{}/.pdf", dir.to_str().unwrap()),
        ];

        for url in rejected {
            assert_eq!(local_pdf_path(&url), None, "must reject {url:?}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
