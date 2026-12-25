//! FORK(browser): session persistence and provider-epoch restart resilience.
//!
//! Writes owner-only (`0600`) atomic JSON files under `<app_home>/browser/`:
//! - `session-state.json`: debounced per-browser live `url`, `zoom`, and `profile`
//! - `provider-epoch.json`: `{ pid, started_at_ms, active_agent_browsers }`

#![cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]

use std::collections::BTreeMap;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Persisted browser state filename inside `<app_home>/browser/`.
pub const SESSION_STATE_FILE: &str = "session-state.json";
/// Running provider epoch filename inside `<app_home>/browser/`.
pub const PROVIDER_EPOCH_FILE: &str = "provider-epoch.json";
/// Debounce window so rapid navigations/redirects do not thrash disk.
pub const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static STARTED_AT_MS: OnceLock<u64> = OnceLock::new();

fn default_zoom() -> f64 {
    100.0
}

fn default_profile() -> String {
    "person".to_owned()
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Process start timestamp in milliseconds since UNIX epoch (stable for this run).
pub fn process_started_at_ms() -> u64 {
    *STARTED_AT_MS.get_or_init(now_ms)
}

/// One persisted browser pane record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedBrowser {
    pub url: String,
    #[serde(default = "default_zoom")]
    pub zoom: f64,
    #[serde(default = "default_profile")]
    pub profile: String,
    /// FORK(browser-tabs): the page's title, already cut of url pieces: what its
    /// tab says after a restart, until the page opens again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
}

/// Persisted browser session map (`browser_id -> SavedBrowser`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionState {
    #[serde(default)]
    pub browsers: BTreeMap<String, SavedBrowser>,
}

/// Current app epoch recorded for agent-browser restart detection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderEpoch {
    pub pid: u32,
    pub started_at_ms: u64,
    #[serde(default)]
    pub active_agent_browsers: Vec<String>,
}

/// Validates and normalizes one persisted browser record:
/// - `profile` must be `"agent"`, `"person"` or a named profile's store id
/// - `url` must satisfy `agent::allowed_url`, OR for `"person"` profile only,
///   `pdf::local_pdf_path` (agent profile MUST NEVER persist or restore `file:`)
/// - `zoom` must be finite and within `25.0..=500.0` (else reset to `100.0`)
pub fn sanitize_entry(entry: &SavedBrowser) -> Option<SavedBrowser> {
    let profile = match entry.profile.as_str() {
        "agent" => "agent".to_owned(),
        "person" => "person".to_owned(),
        named => super::profiles::store_id(named)?,
    };
    let is_agent = profile == "agent";
    let url_ok = if super::agent::allowed_url(&entry.url) {
        true
    } else if !is_agent {
        super::pdf::local_pdf_path(&entry.url).is_some()
    } else {
        false
    };
    if !url_ok {
        return None;
    }
    let zoom = if entry.zoom.is_finite() && (25.0..=500.0).contains(&entry.zoom) {
        entry.zoom
    } else {
        default_zoom()
    };
    Some(SavedBrowser {
        url: entry.url.clone(),
        zoom,
        profile,
        title: entry.title.chars().filter(|c| !c.is_control()).take(TITLE_MAX).collect(),
    })
}

/// The longest title kept, in characters.
const TITLE_MAX: usize = 200;

/// How many title changes are saved while a page stays on one address: a page
/// that blinks its title would otherwise write the file twice a second.
const TITLE_SAVES: u8 = 5;

/// Puts `entry` in the state. True when the file should be written: the page
/// moved, its zoom or profile changed, or its title did and isn't blinking.
/// `saves` counts each page's saved titles since its address last changed.
pub fn record(state: &mut SessionState, saves: &mut std::collections::HashMap<String, u8>, browser: &str, entry: SavedBrowser) -> bool {
    let old = state.browsers.get(browser);
    let same_but_title = old.is_some_and(|o| (&o.url, o.zoom, &o.profile) == (&entry.url, entry.zoom, &entry.profile));
    if same_but_title {
        // A reload has no title for a moment: the known one stays.
        if entry.title.is_empty() || old.is_some_and(|o| o.title == entry.title) {
            return false;
        }
        let n = saves.entry(browser.to_owned()).or_default();
        if *n >= TITLE_SAVES {
            return false;
        }
        *n += 1;
    } else {
        saves.remove(browser);
    }
    state.browsers.insert(browser.to_owned(), entry);
    true
}

/// Filters a [`SessionState`] down to valid entries only.
pub fn sanitize_session_state(state: &SessionState) -> SessionState {
    let browsers = state
        .browsers
        .iter()
        .filter_map(|(id, entry)| (!id.is_empty()).then(|| sanitize_entry(entry).map(|clean| (id.clone(), clean))).flatten())
        .collect();
    SessionState { browsers }
}

/// What [`SavedBrowser::profile`] holds for a page: `"agent"`, a named
/// profile's store id, or `"person"`.
pub fn profile_key(agent_profile: bool, named: Option<&str>) -> &str {
    if agent_profile { "agent" } else { named.unwrap_or("person") }
}

/// Resolves the initial `(url, optional_restore_zoom)` for a browser opening
/// with `props_url`, preferring valid persisted state saved in `want_profile`
/// (`profile_key`).
pub fn resolve_restore(state: &SessionState, browser: &str, props_url: &str, want_profile: &str) -> (String, Option<f64>) {
    if let Some(entry) = state.browsers.get(browser)
        && entry.profile == want_profile
        && let Some(clean) = sanitize_entry(entry)
    {
        let zoom = ((clean.zoom - 100.0).abs() > 0.5).then_some(clean.zoom);
        return (clean.url, zoom);
    }
    (props_url.to_owned(), None)
}

/// Builds a [`ProviderEpoch`] for the running process.
pub fn current_epoch(mut active_agent_browsers: Vec<String>) -> ProviderEpoch {
    active_agent_browsers.sort();
    active_agent_browsers.dedup();
    ProviderEpoch {
        pid: std::process::id(),
        started_at_ms: process_started_at_ms(),
        active_agent_browsers,
    }
}

/// Whether `saved` matches the running process epoch.
pub fn epoch_matches(saved: &ProviderEpoch, pid: u32, started_at_ms: u64) -> bool {
    saved.pid == pid && saved.started_at_ms == started_at_ms
}

/// Actionable error message for an agent whose handle/token predates a restart.
pub fn restarted_message(browser: Option<&str>, prev: &ProviderEpoch) -> String {
    match browser.filter(|b| !b.is_empty()) {
        Some(b) => format!(
            "Astrolabe restarted (previous process pid {} started at {}ms); stale handle for {} is no longer valid — reattach to get a fresh session",
            prev.pid,
            prev.started_at_ms,
            super::log_safe(b)
        ),
        None => format!(
            "Astrolabe restarted (previous process pid {} started at {}ms); stale handle or token is no longer valid — reattach to get a fresh session",
            prev.pid, prev.started_at_ms
        ),
    }
}

/// Actionable error message when a browser handle/token is no longer live.
pub fn stale_token_message(browser: Option<&str>) -> String {
    match browser.filter(|b| !b.is_empty()) {
        Some(b) => format!(
            "Astrolabe restarted or revoked the session token for {}; reattach to get a fresh handle",
            super::log_safe(b)
        ),
        None => "Astrolabe restarted or revoked this session token; reattach to get a fresh handle".to_owned(),
    }
}

/// Atomically writes `value` as pretty JSON with mode `0600` (temp file in the
/// same directory, `sync_all`, rename). Creates missing parent directories with
/// mode `0700` on Unix. Refuses to overwrite a symlink target.
pub fn write_private_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent directory"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)?;
    }
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "refusing to overwrite symlink"));
    }

    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("state.json");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.tmp.{}.{seq}", std::process::id()));
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let write_res = (|| -> io::Result<()> {
        let mut file = opts.open(&tmp)?;
        file.write_all(&bytes)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_res
}

pub fn session_state_path(browser_dir: &Path) -> PathBuf {
    browser_dir.join(SESSION_STATE_FILE)
}

pub fn provider_epoch_path(browser_dir: &Path) -> PathBuf {
    browser_dir.join(PROVIDER_EPOCH_FILE)
}

pub fn load_session_state(browser_dir: &Path) -> SessionState {
    let path = session_state_path(browser_dir);
    let Ok(bytes) = std::fs::read(path) else {
        return SessionState::default();
    };
    let Ok(parsed) = serde_json::from_slice::<SessionState>(&bytes) else {
        return SessionState::default();
    };
    sanitize_session_state(&parsed)
}

pub fn save_session_state(browser_dir: &Path, state: &SessionState) -> io::Result<()> {
    let clean = sanitize_session_state(state);
    write_private_json(&session_state_path(browser_dir), &clean)
}

pub fn load_provider_epoch(browser_dir: &Path) -> Option<ProviderEpoch> {
    let bytes = std::fs::read(provider_epoch_path(browser_dir)).ok()?;
    serde_json::from_slice::<ProviderEpoch>(&bytes).ok()
}

pub fn save_provider_epoch(browser_dir: &Path, epoch: &ProviderEpoch) -> io::Result<()> {
    write_private_json(&provider_epoch_path(browser_dir), epoch)
}

/// Debounce state for persisting [`SessionState`] without thrashing disk.
pub struct SessionSaver {
    dirty: bool,
    last_write: Option<Instant>,
    debounce: Duration,
}

impl Default for SessionSaver {
    fn default() -> Self {
        Self::new(SAVE_DEBOUNCE)
    }
}

impl SessionSaver {
    pub fn new(debounce: Duration) -> Self {
        Self { dirty: false, last_write: None, debounce }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn should_flush(&self, now: Instant) -> bool {
        self.dirty && self.last_write.is_none_or(|t| now.duration_since(t) >= self.debounce)
    }

    pub fn flush(&mut self, browser_dir: &Path, state: &SessionState, now: Instant) -> io::Result<()> {
        save_session_state(browser_dir, state)?;
        self.dirty = false;
        self.last_write = Some(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("herdr-persist-test-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// FORK(browser-tabs)
    #[test]
    fn a_title_is_saved_but_a_blinking_one_stops_writing() {
        let entry = |url: &str, title: &str| SavedBrowser { url: url.to_owned(), zoom: 100.0, profile: "person".to_owned(), title: title.to_owned() };
        let (mut state, mut saves) = (SessionState::default(), Default::default());
        assert!(record(&mut state, &mut saves, "b1", entry("https://a.test/", "")));
        assert!(record(&mut state, &mut saves, "b1", entry("https://a.test/", "Inbox")));
        assert!(!record(&mut state, &mut saves, "b1", entry("https://a.test/", "Inbox")));
        assert!(!record(&mut state, &mut saves, "b1", entry("https://a.test/", "")), "a reload keeps the title");
        assert_eq!(state.browsers["b1"].title, "Inbox");
        let writes = (0..50).filter(|i| record(&mut state, &mut saves, "b1", entry("https://a.test/", if i % 2 == 0 { "(1) Inbox" } else { "Inbox" }))).count();
        assert_eq!(writes, usize::from(TITLE_SAVES) - 1);
        assert!(record(&mut state, &mut saves, "b1", entry("https://a.test/next", "")), "a move is always saved");
        assert!(record(&mut state, &mut saves, "b1", entry("https://a.test/next", "Next")));
        let long = sanitize_entry(&entry("https://a.test/", &format!("a\u{1b}{}", "é".repeat(500)))).unwrap().title;
        assert_eq!((long.chars().count(), long.contains('\u{1b}')), (TITLE_MAX, false));
        let old: SavedBrowser = serde_json::from_str(r#"{ "url": "https://a.test/" }"#).unwrap();
        assert_eq!(old.title, "", "a file from before titles still reads");
    }

    #[test]
    fn session_state_round_trips_and_is_mode_0600() {
        let dir = test_dir("roundtrip");
        let mut state = SessionState::default();
        state.browsers.insert(
            "b1".to_owned(),
            SavedBrowser {
                url: "https://example.com/docs".to_owned(),
                zoom: 125.0,
                profile: "person".to_owned(),
                title: String::new(),
            },
        );
        state.browsers.insert(
            "b2".to_owned(),
            SavedBrowser {
                url: "http://127.0.0.1:8080/app".to_owned(),
                zoom: 100.0,
                profile: "agent".to_owned(),
                title: String::new(),
            },
        );
        save_session_state(&dir, &state).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(session_state_path(&dir)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "session-state.json must be 0600");
        }

        let loaded = load_session_state(&dir);
        assert_eq!(loaded, state);

        // Restore prefers valid persisted state over stale props.url.
        assert_eq!(
            resolve_restore(&loaded, "b1", "https://stale.example/", "person"),
            ("https://example.com/docs".to_owned(), Some(125.0))
        );
        assert_eq!(
            resolve_restore(&loaded, "b2", "https://stale.example/", "agent"),
            ("http://127.0.0.1:8080/app".to_owned(), None)
        );
        // Profile mismatch falls back to props.url.
        assert_eq!(
            resolve_restore(&loaded, "b2", "https://props.example/", "person"),
            ("https://props.example/".to_owned(), None)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_named_profiles_page_comes_back_only_in_that_profile() {
        const WORK: &str = "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01";
        assert_eq!((profile_key(true, None), profile_key(false, None), profile_key(false, Some(WORK))), ("agent", "person", WORK));
        let mut state = SessionState::default();
        state.browsers.insert("b1".to_owned(), SavedBrowser { url: "https://a.example/deep".to_owned(), zoom: 100.0, profile: WORK.to_owned(), title: String::new() });
        let state = sanitize_session_state(&state);
        assert_eq!(resolve_restore(&state, "b1", "https://a.example/", WORK).0, "https://a.example/deep");
        assert_eq!(resolve_restore(&state, "b1", "https://a.example/", "person").0, "https://a.example/");
    }

    #[test]
    fn rejects_disallowed_urls_and_file_urls_in_agent_profile() {
        let dir = test_dir("filter");
        let pdf = dir.join("handout.pdf");
        std::fs::write(&pdf, b"%PDF-1.7\n").unwrap();
        let pdf_url = format!("file://{}", pdf.to_str().unwrap());

        let mut state = SessionState::default();
        // Disallowed schemes rejected on both profiles.
        for bad in ["javascript:alert(1)", "data:text/html,hi", "chrome://settings", "file:///etc/passwd"] {
            state.browsers.insert(
                format!("bad-{bad}"),
                SavedBrowser { url: bad.to_owned(), zoom: 100.0, profile: "person".to_owned(), title: String::new() },
            );
        }
        // `file:` PDF MUST be rejected on agent profile.
        state.browsers.insert(
            "b-agent-pdf".to_owned(),
            SavedBrowser { url: pdf_url.clone(), zoom: 100.0, profile: "agent".to_owned(), title: String::new() },
        );
        // Verified `file:` PDF MAY be kept on person profile (Unix/macOS local PDF gate).
        #[cfg(unix)]
        state.browsers.insert(
            "b-person-pdf".to_owned(),
            SavedBrowser { url: pdf_url.clone(), zoom: 110.0, profile: "person".to_owned(), title: String::new() },
        );
        // Invalid profile rejected.
        state.browsers.insert(
            "b-weird".to_owned(),
            SavedBrowser { url: "https://example.com".to_owned(), zoom: 100.0, profile: "admin".to_owned(), title: String::new() },
        );

        save_session_state(&dir, &state).unwrap();
        let loaded = load_session_state(&dir);
        #[cfg(unix)]
        {
            assert_eq!(loaded.browsers.len(), 1);
            assert_eq!(
                loaded.browsers.get("b-person-pdf").map(|b| (b.url.as_str(), b.zoom)),
                Some((pdf_url.as_str(), 110.0))
            );
        }
        #[cfg(not(unix))]
        assert!(loaded.browsers.is_empty());
        assert!(!loaded.browsers.contains_key("b-agent-pdf"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn provider_epoch_persists_0600_and_formats_restart_messages() {
        let dir = test_dir("epoch");
        let epoch = ProviderEpoch {
            pid: 4242,
            started_at_ms: 1_700_000_000_123,
            active_agent_browsers: vec!["b1".to_owned(), "b3".to_owned()],
        };
        save_provider_epoch(&dir, &epoch).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(provider_epoch_path(&dir)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "provider-epoch.json must be 0600");
        }

        let loaded = load_provider_epoch(&dir).unwrap();
        assert_eq!(loaded, epoch);
        assert!(epoch_matches(&loaded, 4242, 1_700_000_000_123));
        assert!(!epoch_matches(&loaded, 9999, 1_700_000_000_123));
        assert!(!epoch_matches(&loaded, 4242, 1_700_000_999_000));

        let msg = restarted_message(Some("b3"), &loaded);
        assert!(msg.contains("Astrolabe restarted"), "{msg}");
        assert!(msg.contains("b3"), "{msg}");
        assert!(msg.contains("reattach"), "{msg}");
        assert!(msg.contains("4242"), "{msg}");

        let msg_no_id = restarted_message(None, &loaded);
        assert!(msg_no_id.contains("Astrolabe restarted") && msg_no_id.contains("reattach"), "{msg_no_id}");

        let token_msg = stale_token_message(Some("b1"));
        assert!(token_msg.contains("Astrolabe restarted") && token_msg.contains("reattach"), "{token_msg}");

        let dirty_restart = restarted_message(Some("b1\nforged"), &loaded);
        assert!(!dirty_restart.contains('\n') && dirty_restart.contains("\\n"), "{dirty_restart:?}");
        let dirty_token = stale_token_message(Some("b1\u{202e}spoof"));
        assert!(!dirty_token.contains('\u{202e}') && dirty_token.contains("\\u{202e}"), "{dirty_token:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn debounce_coalesces_rapid_dirty_marks() {
        let dir = test_dir("debounce");
        let mut saver = SessionSaver::new(Duration::from_millis(500));
        let t0 = Instant::now();
        assert!(!saver.should_flush(t0));
        saver.mark_dirty();
        assert!(saver.should_flush(t0), "first dirty write flushes immediately");

        let mut state = SessionState::default();
        saver.flush(&dir, &state, t0).unwrap();
        assert!(!saver.is_dirty());

        saver.mark_dirty();
        assert!(!saver.should_flush(t0 + Duration::from_millis(100)));
        assert!(!saver.should_flush(t0 + Duration::from_millis(499)));
        assert!(saver.should_flush(t0 + Duration::from_millis(500)));
        state.browsers.insert(
            "b1".to_owned(),
            SavedBrowser { url: "https://example.com".to_owned(), zoom: 100.0, profile: "person".to_owned(), title: String::new() },
        );
        saver.flush(&dir, &state, t0 + Duration::from_millis(500)).unwrap();
        assert!(!saver.is_dirty());
        assert_eq!(load_session_state(&dir), state);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_overwrite_symlink_target() {
        let dir = test_dir("symlink");
        let victim = dir.join("victim.json");
        std::fs::write(&victim, b"keep").unwrap();
        let target = session_state_path(&dir);
        std::os::unix::fs::symlink(&victim, &target).unwrap();

        let err = save_session_state(&dir, &SessionState::default()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
