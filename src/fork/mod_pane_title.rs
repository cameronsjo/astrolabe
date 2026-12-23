//! FORK(mod-pane-title): manifest `"title"` fallback and per-copy runtime
//! `setPaneTitle(title: string | null)` state for mod panes.
//!
//! Kept in fork-side tables so upstream's `mods::Found`, `mods::Hint`, and
//! `mods::Request` stay untouched (`CLAUDE.md` § Merge-friendly by construction).

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
};

thread_local! {
    /// Cached non-empty `mod.json` `"title"` per mod directory.
    static MANIFEST_TITLES: RefCell<HashMap<PathBuf, String>> = RefCell::new(HashMap::new());
    /// Runtime title set via `setPaneTitle(...)`, strictly keyed by mod `copy` id.
    static RUNTIME_TITLES: RefCell<HashMap<u64, String>> = RefCell::new(HashMap::new());
    /// Dirty flags drained by `AppWindow` so `publish_model` only runs on real changes.
    static MANIFEST_DIRTY: Cell<bool> = const { Cell::new(false) };
    static RUNTIME_DIRTY: Cell<bool> = const { Cell::new(false) };
}

fn clean_title(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Extracts a trimmed non-empty `"title"` from `mod.json` source text.
pub fn parse_manifest_title(source: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(source).ok()?;
    clean_title(value.get("title")?.as_str()?)
}

/// Updates the cached manifest title for `dir`. Returns `true` when it changed.
pub fn update_manifest(dir: &Path, source: Option<&str>) -> bool {
    let next = source.and_then(parse_manifest_title);
    let changed = MANIFEST_TITLES.with_borrow_mut(|map| match next {
        Some(title) => map.insert(dir.to_path_buf(), title.clone()).as_deref() != Some(title.as_str()),
        None => map.remove(dir).is_some(),
    });
    if changed {
        MANIFEST_DIRTY.with(|d| d.set(true));
    }
    changed
}

/// Drops the cached manifest title for a removed mod directory.
pub fn remove_manifest(dir: &Path) -> bool {
    let changed = MANIFEST_TITLES.with_borrow_mut(|map| map.remove(dir).is_some());
    if changed {
        MANIFEST_DIRTY.with(|d| d.set(true));
    }
    changed
}

/// Reads the cached manifest title for `dir`, if non-empty.
pub fn manifest_title(dir: &Path) -> Option<String> {
    MANIFEST_TITLES.with_borrow(|map| map.get(dir).cloned())
}

/// Returns and clears whether any manifest title changed since the last drain.
pub fn take_manifest_dirty() -> bool {
    MANIFEST_DIRTY.with(|d| d.replace(false))
}

/// Sets or clears the runtime title for a single mod `copy` instance.
/// Empty or whitespace-only strings clear it. Returns `true` when it changed.
pub fn set_runtime_title(copy: u64, title: Option<&str>) -> bool {
    let next = title.and_then(clean_title);
    let changed = RUNTIME_TITLES.with_borrow_mut(|map| match next {
        Some(value) => map.insert(copy, value.clone()).as_deref() != Some(value.as_str()),
        None => map.remove(&copy).is_some(),
    });
    if changed {
        RUNTIME_DIRTY.with(|d| d.set(true));
    }
    changed
}

/// Clears any runtime title recorded for `copy` (on close or reload).
pub fn clear_runtime_title(copy: u64) -> bool {
    set_runtime_title(copy, None)
}

/// Reads the runtime title recorded for `copy`, if any.
pub fn runtime_title(copy: u64) -> Option<String> {
    RUNTIME_TITLES.with_borrow(|map| map.get(&copy).cloned())
}

/// Returns and clears whether any runtime title changed since the last drain.
pub fn take_runtime_dirty() -> bool {
    RUNTIME_DIRTY.with(|d| d.replace(false))
}

/// Resolves `PaneInfo.title` for a mod pane:
/// runtime `setPaneTitle` for this `copy` → manifest `mod.json` `"title"` → folder name.
pub fn resolve(copy: Option<u64>, dir: Option<&Path>, mod_name: &str) -> String {
    if let Some(title) = copy.and_then(runtime_title) {
        return title;
    }
    if let Some(title) = dir.and_then(manifest_title) {
        return title;
    }
    mod_name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_manifest_title_and_ignores_blank_or_invalid() {
        assert_eq!(parse_manifest_title(r#"{"title":"Teams"}"#), Some("Teams".into()));
        assert_eq!(parse_manifest_title(r#"{"title":"  Chat Mod  "}"#), Some("Chat Mod".into()));
        assert_eq!(parse_manifest_title(r#"{"title":""}"#), None);
        assert_eq!(parse_manifest_title(r#"{"title":"   \t\n  "}"#), None);
        assert_eq!(parse_manifest_title(r#"{"title":42}"#), None);
        assert_eq!(parse_manifest_title(r#"{"place":"none"}"#), None);
        assert_eq!(parse_manifest_title(r#"{"title":"x",}"#), None);
    }

    #[test]
    fn runtime_title_is_scoped_per_copy_and_falls_back_cleanly() {
        let dir = PathBuf::from(format!("/tmp/herdr-mod-pane-title-{}", std::process::id()));
        let copy_a = 900_001;
        let copy_b = 900_002;
        clear_runtime_title(copy_a);
        clear_runtime_title(copy_b);
        let _ = take_manifest_dirty();
        let _ = take_runtime_dirty();

        // Without manifest title, falls back to folder name.
        assert!(update_manifest(&dir, Some(r#"{"place":"none"}"#)) == false);
        assert_eq!(resolve(Some(copy_a), Some(&dir), "my-chat-mod"), "my-chat-mod");

        // Manifest title overrides folder name; blank manifest title clears it.
        assert!(update_manifest(&dir, Some(r#"{"title":"Teams"}"#)));
        assert!(take_manifest_dirty());
        assert!(!take_manifest_dirty());
        assert!(!update_manifest(&dir, Some(r#"{"title":"Teams"}"#)));
        assert_eq!(resolve(Some(copy_a), Some(&dir), "my-chat-mod"), "Teams");
        assert_eq!(resolve(Some(copy_b), Some(&dir), "my-chat-mod"), "Teams");

        // Runtime title on copy A overrides manifest ONLY for copy A.
        assert!(set_runtime_title(copy_a, Some("  Conv 1  ")));
        assert!(take_runtime_dirty());
        assert!(!take_runtime_dirty());
        assert!(!set_runtime_title(copy_a, Some("Conv 1")));
        assert_eq!(resolve(Some(copy_a), Some(&dir), "my-chat-mod"), "Conv 1");
        assert_eq!(resolve(Some(copy_b), Some(&dir), "my-chat-mod"), "Teams");

        // Whitespace-only or None clears copy A back to manifest title.
        assert!(set_runtime_title(copy_a, Some("   ")));
        assert!(take_runtime_dirty());
        assert_eq!(resolve(Some(copy_a), Some(&dir), "my-chat-mod"), "Teams");
        assert!(set_runtime_title(copy_a, Some("Conv 2")));
        assert!(set_runtime_title(copy_a, None));
        assert_eq!(resolve(Some(copy_a), Some(&dir), "my-chat-mod"), "Teams");

        // Removing manifest title falls back to folder name.
        assert!(remove_manifest(&dir));
        assert!(take_manifest_dirty());
        assert_eq!(resolve(Some(copy_a), Some(&dir), "my-chat-mod"), "my-chat-mod");

        // Cleanup.
        let _ = clear_runtime_title(copy_a);
        let _ = clear_runtime_title(copy_b);
        let _ = take_manifest_dirty();
        let _ = take_runtime_dirty();
    }
}
