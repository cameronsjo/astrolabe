//! FORK(browser): fork-specific browser preferences read from `settings.json`'s
//! optional `"browser"` object, so upstream's `Settings` / `Person` structs stay
//! untouched (`CLAUDE.md` § Merge-friendly by construction).

#![cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]

use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// How agent access turns on for `--profile agent` browser panes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentAccessMode {
    /// `--profile agent` panes start with agent access ON automatically;
    /// clicking the pane header button toggles without a modal dialog.
    #[default]
    Auto,
    /// Starts OFF; one click in the pane header turns it ON (no modal dialog).
    Click,
    /// Starts OFF; turning it ON requires the native macOS `NSAlert` dialog.
    Confirm,
}

/// One unpacked WebExtension configured under `settings.json` → `browser.extensions`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ExtensionEntry {
    /// Path to an unpacked WebExtension directory containing `manifest.json`.
    pub path: String,
    /// Optional explicit extension origin passed to native messaging hosts
    /// (for example `"chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoa/"`).
    pub native_origin: Option<String>,
}

/// Fork browser preferences from `settings.json`'s `"browser"` section.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct BrowserPrefs {
    /// How agent access turns on for agent-profile panes (`"auto"`, `"click"`, `"confirm"`).
    pub agent_access: AgentAccessMode,
    /// Whether to show the global bottom window strip while any browser has agent access ON.
    pub agent_strip: bool,
    /// On WebKit (macOS 14+), persist the isolated agent profile's cookies and storage
    /// across restarts using a named `WKWebsiteDataStore`.
    pub persistent_agent_profile: bool,
    /// On WebKit, bring back the cookies a site set without an expiry date after the
    /// app restarts, so its sign-in lasts (`session_cookies.rs`).
    pub keep_sign_ins: bool,
    /// On WebKit, attach a native `WKContentRuleList` that blocks third-party trackers.
    pub block_trackers: bool,
    /// On WebKit (macOS 15.4+), unpacked WebExtensions loaded on the person profile only.
    pub extensions: Vec<ExtensionEntry>,
    /// Where `browser.markdown` saves pages (`to: "file"` or `"doc"`); `~/` is the
    /// account's home. None: `~/Documents/Clips`.
    pub clips_folder: Option<String>,
    /// The person's named browser profiles (`profiles.rs`). WebKit only.
    #[serde(deserialize_with = "super::profiles::deserialize")]
    pub profiles: Vec<super::profiles::Profile>,
}

impl Default for BrowserPrefs {
    fn default() -> Self {
        Self {
            agent_access: AgentAccessMode::Auto,
            agent_strip: false,
            persistent_agent_profile: true,
            keep_sign_ins: true,
            block_trackers: true,
            extensions: Vec::new(),
            clips_folder: None,
            profiles: Vec::new(),
        }
    }
}

/// Parses `"browser"` from a `settings.json` string; missing or invalid fields fall back to defaults.
pub fn parse(text: &str) -> BrowserPrefs {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text) else {
        return BrowserPrefs::default();
    };
    let Some(section) = val.get("browser") else {
        return BrowserPrefs::default();
    };
    // A mistake in one field must not undo the others: Settings still shows what they say.
    self::section(section).unwrap_or_else(|| {
        let default = BrowserPrefs::default();
        BrowserPrefs {
            agent_access: field(section, "agent_access").unwrap_or(default.agent_access),
            agent_strip: field(section, "agent_strip").unwrap_or(default.agent_strip),
            persistent_agent_profile: field(section, "persistent_agent_profile").unwrap_or(default.persistent_agent_profile),
            keep_sign_ins: field(section, "keep_sign_ins").unwrap_or(default.keep_sign_ins),
            block_trackers: field(section, "block_trackers").unwrap_or(default.block_trackers),
            extensions: field(section, "extensions").unwrap_or(default.extensions),
            clips_folder: field(section, "clips_folder"),
            profiles: section.get("profiles").map(super::profiles::read).unwrap_or(default.profiles),
        }
    })
}

/// One value of the section, when it is there and can be read.
fn field<T: serde::de::DeserializeOwned>(section: &serde_json::Value, key: &str) -> Option<T> {
    serde_json::from_value(section.get(key)?.clone()).ok()
}

/// The `"browser"` section, when every value in it can be read.
pub fn section(value: &serde_json::Value) -> Option<BrowserPrefs> {
    serde_json::from_value(value.clone()).ok()
}

const STAT_TTL: Duration = Duration::from_millis(250);

struct CachedPrefs {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    checked_at: Instant,
    prefs: BrowserPrefs,
}

static CACHE: Mutex<Option<CachedPrefs>> = Mutex::new(None);

/// Reads the current fork browser preferences from `settings.json`, cached by `(path, mtime, len)`
/// with a short stat TTL so per-frame UI checks do not hit the disk or re-parse JSON.
pub fn get() -> BrowserPrefs {
    let path = crate::settings::path();
    let now = Instant::now();
    if let Some(hit) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && hit.path == path
        && now.duration_since(hit.checked_at) < STAT_TTL
    {
        return hit.prefs.clone();
    }
    let stamp = std::fs::metadata(&path)
        .ok()
        .map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()));
    {
        let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = guard.as_mut()
            && hit.path == path
            && hit.stamp == stamp
        {
            hit.checked_at = now;
            return hit.prefs.clone();
        }
    }
    let prefs = match stamp {
        None => BrowserPrefs::default(),
        Some(_) => std::fs::read_to_string(&path).map(|text| parse(&text)).unwrap_or_default(),
    };
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(CachedPrefs {
        path,
        stamp,
        checked_at: now,
        prefs: prefs.clone(),
    });
    prefs
}

/// Settings Herdr itself just wrote: the next `get` reads the file again.
pub fn forget() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_favor_low_friction_and_privacy() {
        let p = parse("{}");
        assert_eq!(p.agent_access, AgentAccessMode::Auto);
        assert!(!p.agent_strip);
        assert!(p.persistent_agent_profile);
        assert!(p.keep_sign_ins);
        assert!(!parse(r#"{ "browser": { "keep_sign_ins": false } }"#).keep_sign_ins);
        assert!(!parse(r#"{ "browser": { "keep_sign_ins": false, "agent_strip": "yes" } }"#).keep_sign_ins);
        assert!(p.block_trackers);
        let kept = parse(r#"{ "browser": { "agent_access": "confirm", "block_trackers": false, "clips_folder": "/c", "persistent_agent_profile": false, "agent_strip": "yes" } }"#);
        assert_eq!((kept.agent_access, kept.block_trackers, kept.clips_folder.as_deref()), (AgentAccessMode::Confirm, false, Some("/c")));
        assert!(!kept.persistent_agent_profile && !kept.agent_strip);
        assert!(p.extensions.is_empty());
        assert_eq!(p.clips_folder, None);
        assert_eq!(parse(r#"{ "browser": { "clips_folder": "~/Vault/Clips" } }"#).clips_folder.as_deref(), Some("~/Vault/Clips"));
    }

    #[test]
    fn parses_extensions_list_with_optional_native_origin() {
        let p = parse(
            r#"{
                "browser": {
                    "extensions": [
                        { "path": "/opt/extensions/onepassword", "native_origin": "chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoa/" },
                        { "path": "/opt/extensions/reader" }
                    ]
                }
            }"#,
        );
        assert_eq!(
            p.extensions,
            vec![
                ExtensionEntry {
                    path: "/opt/extensions/onepassword".to_owned(),
                    native_origin: Some("chrome-extension://aeblfdkhhhdcdjpifhhbdiojplfjncoa/".to_owned()),
                },
                ExtensionEntry {
                    path: "/opt/extensions/reader".to_owned(),
                    native_origin: None,
                },
            ]
        );
    }

    #[test]
    fn partial_browser_section_overrides_only_named_fields() {
        let p = parse(r#"{ "browser": { "agent_access": "confirm", "agent_strip": true } }"#);
        assert_eq!(p.agent_access, AgentAccessMode::Confirm);
        assert!(p.agent_strip);
        assert!(p.persistent_agent_profile);
        assert!(p.block_trackers);

        let click = parse(r#"{ "browser": { "agent_access": "click", "block_trackers": false } }"#);
        assert_eq!(click.agent_access, AgentAccessMode::Click);
        assert!(!click.block_trackers);
    }

    #[test]
    fn invalid_json_or_unknown_mode_falls_back_to_defaults() {
        assert_eq!(parse("not json"), BrowserPrefs::default());
        assert_eq!(parse(r#"{ "browser": { "agent_access": "bogus" } }"#), BrowserPrefs::default());
    }
}
