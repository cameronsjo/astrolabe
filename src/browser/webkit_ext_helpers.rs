//! Pure, cross-platform helpers for the WKWebView WebExtension host:
//! extension discovery, deterministic extension IDs, Chrome 4-byte LE
//! framed-stdio native messaging codec, native-host allowlist resolution,
//! extension tab URL gating, and `browser.extension_action` argument parsing.

#![cfg_attr(not(feature = "browser-webkit"), allow(dead_code))]

use std::collections::HashSet;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::agent;
use super::prefs::ExtensionEntry;

/// Deterministic UUID for Herdr's persistent person-profile
/// `WKWebExtensionControllerConfiguration`.
pub const EXTENSION_CONTROLLER_UUID: &str = "4F3C9A82-7E51-4B2D-9C6E-1A8F4D2B7E03";

/// Maximum payload size (16 MiB) for a single native messaging frame.
pub const MAX_NATIVE_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Allowlisted native messaging application identifier for 1Password Desktop:
/// the name 1Password's Chrome extension connects to.
pub const ONEPASSWORD_APP_ID: &str = "com.1password.1password";

/// The name this allowlist had first, kept for the same helper.
pub const ONEPASSWORD_HELPER_APP_ID: &str = "com.1password.browser-support";

/// Expected macOS binary path for the 1Password native messaging helper.
pub const ONEPASSWORD_HOST_BIN: &str =
    "/Applications/1Password.app/Contents/Library/LoginItems/1Password Browser Helper.app/Contents/MacOS/1Password-BrowserSupport";

/// Default Chrome WebExtension origin expected on argv by `1Password-BrowserSupport`.
pub const ONEPASSWORD_DEFAULT_ORIGIN: &str = "chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoa/";

/// Allowlisted native messaging application identifier for Apple iCloud Passwords.
pub const APPLE_PASSWORD_MANAGER_APP_ID: &str = "com.apple.passwordmanager";

/// Expected macOS binary path for the Apple iCloud Passwords native messaging helper.
pub const APPLE_PASSWORD_MANAGER_HOST_BIN: &str =
    "/System/Cryptexes/App/System/Library/CoreServices/PasswordManagerBrowserExtensionHelper.app/Contents/MacOS/PasswordManagerBrowserExtensionHelper";

/// Default Chrome WebExtension origin expected on argv by `PasswordManagerBrowserExtensionHelper`.
pub const APPLE_PASSWORD_MANAGER_DEFAULT_ORIGIN: &str = "chrome-extension://pejdijmoenmkgeppbflobdenhhabjlaj/";

/// Resolved specification for an allowlisted native messaging host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeHostSpec {
    pub binary_path: &'static str,
    pub default_origin: &'static str,
}

/// Resolves an extension's `applicationIdentifier` against Herdr's explicit
/// allowlist of native messaging hosts. Returns `None` for any unknown ID so
/// extensions can never spawn arbitrary binaries.
pub fn resolve_native_host(app_id: &str) -> Option<NativeHostSpec> {
    match app_id {
        ONEPASSWORD_APP_ID | ONEPASSWORD_HELPER_APP_ID => Some(NativeHostSpec {
            binary_path: ONEPASSWORD_HOST_BIN,
            default_origin: ONEPASSWORD_DEFAULT_ORIGIN,
        }),
        APPLE_PASSWORD_MANAGER_APP_ID => Some(NativeHostSpec {
            binary_path: APPLE_PASSWORD_MANAGER_HOST_BIN,
            default_origin: APPLE_PASSWORD_MANAGER_DEFAULT_ORIGIN,
        }),
        _ => None,
    }
}

/// Normalizes a path for deduplication and stable hashing: uses
/// `std::fs::canonicalize` when the path exists on disk, falling back to
/// lexical normalization of `.` and `..` components.
fn normalized_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Discovers unpacked WebExtension directories by combining explicitly
/// `configured` entries with immediate subdirectories of `extensions_dir`
/// that contain a `manifest.json` file. Deduplicates by canonical/normalized
/// path while preserving configured entries (and their `native_origin`).
pub fn discover_extension_entries(
    configured: &[ExtensionEntry],
    extensions_dir: Option<&Path>,
) -> Vec<ExtensionEntry> {
    let mut result = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    for entry in configured {
        let trimmed = entry.path.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = normalized_path(Path::new(trimmed));
        if seen.insert(key) {
            result.push(ExtensionEntry {
                path: trimmed.to_owned(),
                native_origin: entry
                    .native_origin
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
        }
    }

    let Some(dir) = extensions_dir else {
        return result;
    };
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return result;
    };

    let mut subdirs: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("manifest.json").is_file())
        .collect();
    subdirs.sort();

    for subdir in subdirs {
        let key = normalized_path(&subdir);
        if seen.insert(key) {
            result.push(ExtensionEntry {
                path: subdir.to_string_lossy().into_owned(),
                native_origin: None,
            });
        }
    }

    result
}

/// Computes a deterministic, restart-stable `WKWebExtensionContext` unique
/// identifier (formatted as a lowercase RFC 4122 UUID) from an extension's
/// canonical/normalized directory path.
pub fn deterministic_extension_id(path: &Path) -> String {
    let norm = normalized_path(path);
    let mut hasher = Sha256::new();
    hasher.update(b"herdr-wkwebextension-v1:");
    hasher.update(norm.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    // Set UUID v5-style version (5) and RFC 4122 variant bits.
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}

/// Encodes `payload` into Chrome's native messaging wire format: a 4-byte
/// little-endian unsigned length prefix followed by the raw UTF-8 JSON bytes.
/// Rejects payloads larger than [`MAX_NATIVE_MESSAGE_BYTES`].
pub fn encode_native_message(payload: &[u8]) -> Result<Vec<u8>, &'static str> {
    if payload.len() > MAX_NATIVE_MESSAGE_BYTES {
        return Err("native message exceeds maximum allowed size");
    }
    let len = u32::try_from(payload.len()).map_err(|_| "native message exceeds u32 length")?;
    let mut framed = Vec::with_capacity(4 + payload.len());
    framed.extend_from_slice(&len.to_le_bytes());
    framed.extend_from_slice(payload);
    Ok(framed)
}

/// Reads one Chrome native messaging frame from `r`.
/// - Returns `Ok(None)` on clean EOF at a frame boundary (0 bytes read).
/// - Returns `Err(UnexpectedEof)` on a truncated header or body.
/// - Returns `Err(InvalidData)` if the declared frame length exceeds
///   [`MAX_NATIVE_MESSAGE_BYTES`].
pub fn read_native_message<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 4];
    let mut read_so_far = 0;
    while read_so_far < 4 {
        match r.read(&mut header[read_so_far..]) {
            Ok(0) if read_so_far == 0 => return Ok(None),
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated native message length prefix",
                ));
            }
            Ok(n) => read_so_far += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let len = u32::from_le_bytes(header) as usize;
    if len > MAX_NATIVE_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("native message frame too large ({len} bytes)"),
        ));
    }
    let mut payload = vec![0u8; len];
    r.read_exact(&mut payload)?;
    Ok(Some(payload))
}

/// Whether an extension-initiated tab navigation or new-tab request is allowed:
/// accepts `http://`, `https://`, `about:blank` (`agent::allowed_url`), or
/// `webkit-extension://<host>...` URLs, and rejects any URL containing ASCII or
/// Unicode control characters.
pub fn allowed_extension_tab_url(url: &str) -> bool {
    if url.chars().any(char::is_control) {
        return false;
    }
    if agent::allowed_url(url) {
        return true;
    }
    const PREFIX: &str = "webkit-extension://";
    if let Some(head) = url.get(..PREFIX.len())
        && head.eq_ignore_ascii_case(PREFIX)
    {
        let rest = &url[PREFIX.len()..];
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        return !host.is_empty();
    }
    false
}

/// Parsed arguments for `browser.extension_action`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionActionRequest {
    pub extension: Option<String>,
}

/// Parses and validates `browser.extension_action` arguments:
/// `{ pane?, browser?, extension? }`.
pub fn parse_extension_action_args(args: &Value) -> Result<ExtensionActionRequest, String> {
    let extension = match args.get("extension") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        }
        Some(_) => return Err("browser.extension_action: extension must be a string".to_owned()),
    };
    Ok(ExtensionActionRequest { extension })
}

/// Holds page loads while extensions start. Each of `expect`'s extensions ends
/// with one `one_done`; `give_up` stops waiting for the rest.
pub struct StartGate<T> {
    starting: usize,
    held: Vec<T>,
}

impl<T> Default for StartGate<T> {
    fn default() -> Self {
        Self { starting: 0, held: Vec::new() }
    }
}

impl<T> StartGate<T> {
    pub fn expect(&mut self, extensions: usize) {
        self.starting = extensions;
    }

    /// Keeps `load` for later, or hands it back when there is nothing to wait for.
    pub fn hold(&mut self, load: T) -> Option<T> {
        if self.starting == 0 {
            return Some(load);
        }
        self.held.push(load);
        None
    }

    /// One extension's start is over. After the last one: the held loads, in order.
    pub fn one_done(&mut self) -> Option<Vec<T>> {
        if self.starting == 0 {
            return None; // gave up already
        }
        self.starting -= 1;
        (self.starting == 0).then(|| std::mem::take(&mut self.held))
    }

    /// The held loads, or None when nothing was still starting.
    pub fn give_up(&mut self) -> Option<Vec<T>> {
        (std::mem::take(&mut self.starting) > 0).then(|| std::mem::take(&mut self.held))
    }
}

/// The extension tab id of sign-in window `popup`. Herdr's own page ids are `b`
/// and a number.
pub fn popup_tab_id(popup: u64) -> String {
    format!("popup:{popup}")
}

/// The sign-in window `popup_tab_id` named, if it is one.
pub fn popup_of_tab(id: &str) -> Option<u64> {
    id.strip_prefix("popup:")?.parse().ok()
}

/// The active tab once the active one closes or a sign-in window goes behind:
/// the page that was active `before` the sign-in window, else the newest page.
/// Never a sign-in window: a website opens those, also from a page that is
/// itself out of sight.
pub fn next_active_tab(before: Option<&str>, order: &[String]) -> Option<String> {
    order
        .iter()
        .find(|id| before == Some(id.as_str()))
        .or_else(|| order.iter().rev().find(|id| popup_of_tab(id).is_none()))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_host_allowlist_permits_only_known_ids() {
        for name in ["com.1password.1password", "com.1password.browser-support"] {
            let spec = resolve_native_host(name).expect("1Password allowlisted");
            assert_eq!(spec.binary_path, ONEPASSWORD_HOST_BIN);
            assert_eq!(spec.default_origin, ONEPASSWORD_DEFAULT_ORIGIN);
        }

        let apple = resolve_native_host("com.apple.passwordmanager").expect("iCloud Passwords allowlisted");
        assert_eq!(apple.binary_path, APPLE_PASSWORD_MANAGER_HOST_BIN);
        assert_eq!(apple.default_origin, APPLE_PASSWORD_MANAGER_DEFAULT_ORIGIN);

        assert!(resolve_native_host("").is_none());
        assert!(resolve_native_host("/bin/sh").is_none());
        assert!(resolve_native_host("com.example.unknown").is_none());
        assert!(resolve_native_host("com.1password.browser-support ").is_none());
        assert!(resolve_native_host("com.1password.1password7").is_none());
        assert!(resolve_native_host("com.apple.passwordmanager ").is_none());
    }

    #[test]
    fn framed_stdio_codec_round_trips_and_enforces_limits() {
        let msg = br#"{"action":"hello","count":42}"#;
        let framed = encode_native_message(msg).unwrap();
        assert_eq!(&framed[..4], &(msg.len() as u32).to_le_bytes());
        assert_eq!(&framed[4..], msg);

        let mut cursor = io::Cursor::new(framed);
        assert_eq!(read_native_message(&mut cursor).unwrap(), Some(msg.to_vec()));
        assert_eq!(read_native_message(&mut cursor).unwrap(), None);

        // Multiple back-to-back messages.
        let mut multi = encode_native_message(b"{}").unwrap();
        multi.extend_from_slice(&encode_native_message(b"[1,2,3]").unwrap());
        let mut cursor = io::Cursor::new(multi);
        assert_eq!(read_native_message(&mut cursor).unwrap(), Some(b"{}".to_vec()));
        assert_eq!(read_native_message(&mut cursor).unwrap(), Some(b"[1,2,3]".to_vec()));
        assert_eq!(read_native_message(&mut cursor).unwrap(), None);

        // Oversized encode rejected.
        let too_big = vec![b'a'; MAX_NATIVE_MESSAGE_BYTES + 1];
        assert!(encode_native_message(&too_big).is_err());

        // Oversized decode rejected.
        let bad_len = ((MAX_NATIVE_MESSAGE_BYTES as u32) + 1).to_le_bytes();
        let mut cursor = io::Cursor::new(bad_len.to_vec());
        let err = read_native_message(&mut cursor).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // Truncated header rejected.
        let mut cursor = io::Cursor::new(vec![1u8, 0]);
        let err = read_native_message(&mut cursor).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);

        // Truncated payload rejected.
        let mut trunc = 10u32.to_le_bytes().to_vec();
        trunc.extend_from_slice(b"abc");
        let mut cursor = io::Cursor::new(trunc);
        let err = read_native_message(&mut cursor).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn deterministic_extension_id_is_stable_and_uuid_shaped() {
        let id1 = deterministic_extension_id(Path::new("/tmp/ext-a/../ext-b"));
        let id2 = deterministic_extension_id(Path::new("/tmp/ext-b"));
        let id3 = deterministic_extension_id(Path::new("/tmp/ext-c"));
        assert_eq!(id1, id2);
        assert_ne!(id1, id3);
        let parts: Vec<&str> = id1.split('-').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
        assert!(parts.iter().all(|p| p.chars().all(|c| c.is_ascii_hexdigit())));
    }

    #[test]
    fn discover_extension_entries_scans_and_dedupes() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("herdr-ext-discover-{}-{nanos}", std::process::id()));
        let ext_a = root.join("alpha");
        let ext_b = root.join("beta");
        let not_ext = root.join("no-manifest");
        std::fs::create_dir_all(&ext_a).unwrap();
        std::fs::create_dir_all(&ext_b).unwrap();
        std::fs::create_dir_all(&not_ext).unwrap();
        std::fs::write(ext_a.join("manifest.json"), b"{}").unwrap();
        std::fs::write(ext_b.join("manifest.json"), b"{}").unwrap();
        std::fs::write(root.join("stray.txt"), b"ignore").unwrap();

        let configured = vec![
            ExtensionEntry {
                path: ext_a.to_string_lossy().into_owned(),
                native_origin: Some("chrome-extension://custom/".to_owned()),
            },
            ExtensionEntry {
                path: "   ".to_owned(),
                native_origin: None,
            },
        ];

        let discovered = discover_extension_entries(&configured, Some(&root));
        assert_eq!(discovered.len(), 2);
        assert_eq!(discovered[0].path, ext_a.to_string_lossy());
        assert_eq!(discovered[0].native_origin.as_deref(), Some("chrome-extension://custom/"));
        assert_eq!(discovered[1].path, ext_b.to_string_lossy());
        assert_eq!(discovered[1].native_origin, None);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn allowed_extension_tab_url_accepts_web_and_extension_urls_only() {
        assert!(allowed_extension_tab_url("https://example.com/login"));
        assert!(allowed_extension_tab_url("http://127.0.0.1:8080/"));
        assert!(allowed_extension_tab_url("about:blank"));
        assert!(allowed_extension_tab_url("webkit-extension://1234-5678/options.html"));
        assert!(allowed_extension_tab_url("WEBKIT-EXTENSION://abcd/popup.html"));

        assert!(!allowed_extension_tab_url("webkit-extension://"));
        assert!(!allowed_extension_tab_url("webkit-extension:///no-host"));
        assert!(!allowed_extension_tab_url("file:///etc/passwd"));
        assert!(!allowed_extension_tab_url("javascript:alert(1)"));
        assert!(!allowed_extension_tab_url("data:text/html,hi"));
        assert!(!allowed_extension_tab_url("https://example.com/\nnewline"));
        assert!(!allowed_extension_tab_url("webkit-extension://abcd/\0null"));
    }

    #[test]
    fn parse_extension_action_args_validates_extension_field() {
        assert_eq!(parse_extension_action_args(&json!({})).unwrap(), ExtensionActionRequest { extension: None });
        assert_eq!(
            parse_extension_action_args(&json!({ "extension": null })).unwrap(),
            ExtensionActionRequest { extension: None }
        );
        assert_eq!(
            parse_extension_action_args(&json!({ "extension": "   " })).unwrap(),
            ExtensionActionRequest { extension: None }
        );
        assert_eq!(
            parse_extension_action_args(&json!({ "extension": " 1Password " })).unwrap(),
            ExtensionActionRequest {
                extension: Some("1Password".to_owned()),
            }
        );
        assert!(parse_extension_action_args(&json!({ "extension": 123 })).is_err());
        assert!(parse_extension_action_args(&json!({ "extension": true })).is_err());
    }

    #[test]
    fn page_loads_wait_for_the_last_extension_and_keep_their_order() {
        let mut gate = StartGate::default();
        assert_eq!(gate.hold(0), Some(0), "no extensions: nothing waits");
        gate.expect(2);
        assert_eq!((gate.hold(1), gate.hold(2)), (None, None));
        assert_eq!(gate.one_done(), None);
        assert_eq!(gate.hold(3), None);
        assert_eq!(gate.one_done(), Some(vec![1, 2, 3]));
        assert_eq!(gate.hold(4), Some(4), "started: later pages load at once");
        assert_eq!(gate.give_up(), None, "the time limit finds nothing to do");
    }

    #[test]
    fn page_loads_stop_waiting_at_the_time_limit() {
        let mut gate = StartGate::default();
        gate.expect(1);
        assert_eq!(gate.hold(1), None);
        assert_eq!(gate.give_up(), Some(vec![1]));
        assert_eq!(gate.hold(2), Some(2));
        assert_eq!(gate.one_done(), None, "a late start releases nothing twice");
    }

    #[test]
    fn a_popups_tab_id_names_only_popups() {
        assert_eq!(popup_of_tab(&popup_tab_id(7)), Some(7));
        assert_eq!(popup_of_tab("b7"), None);
        assert_eq!(popup_of_tab("popup:x"), None);
    }

    #[test]
    fn a_popup_gives_the_active_tab_back_to_the_page_before_it() {
        let order = ["b1", "b2", "popup:1"].map(str::to_owned);
        // b2 opened it, but the person was in b1.
        assert_eq!(next_active_tab(Some("b1"), &order).as_deref(), Some("b1"));
        assert_eq!(next_active_tab(Some("closed"), &order).as_deref(), Some("b2"));
        assert_eq!(next_active_tab(None, &order).as_deref(), Some("b2"), "never a popup");
        assert_eq!(next_active_tab(None, &["popup:1".to_owned()]), None);
    }

    #[test]
    fn controller_uuid_is_canonical_rfc4122() {
        let parts: Vec<&str> = EXTENSION_CONTROLLER_UUID.split('-').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
        assert!(parts.iter().all(|p| p.chars().all(|c| c.is_ascii_hexdigit())));
    }
}
