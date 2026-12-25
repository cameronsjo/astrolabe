//! Lets Chrome extensions start that use APIs WebKit lacks. 1Password is one:
//! its service worker reads `chrome.notifications.onClicked` while it starts,
//! throws, and its popup stays blank.
//!
//! `webkit_ext_compat.js` fills the missing APIs in, as a user script on the
//! extension controller. A user script runs in pages, not in service workers,
//! so such an extension's worker has to run in a background page. Its folder is
//! never changed: [`loadable`] makes a copy with another `manifest.json`, and
//! WebKit loads the copy. DuckDuckGo's browser solves it the same way.
//!
//! An extension that asks for none of these APIs loads from its own folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// The user script. It looks for [`PAGE`] by name.
pub const SCRIPT: &str = include_str!("webkit_ext_compat.js");

/// The page that runs the service worker's script.
const PAGE: &str = "astrolabe-background.html";
/// Holds the fingerprints of the folder a copy was made from and of the copy.
const STAMP: &str = ".astrolabe-copied-from";
/// Raise it when a copy made by an older build must be made again.
const VERSION: u32 = 1;
/// Permissions for APIs that WebKit lacks and the script fills in.
const MISSING: [&str; 5] = ["downloads", "idle", "management", "notifications", "privacy"];

/// The folder WebKit should load the extension in `source` from: `source`, or
/// an up-to-date copy at `copy` when its background needs the page.
pub fn loadable(source: &Path, copy: &Path) -> io::Result<PathBuf> {
    // First: an update that lands while this runs must not look copied.
    let from = fingerprint(source, true)?;
    let manifest = fs::read(source.join("manifest.json"))?;
    // Not JSON: WebKit says what is wrong with it.
    let Some((manifest, page)) = serde_json::from_slice(&manifest).ok().and_then(with_page) else {
        return Ok(source.to_owned());
    };
    // The copy is in a cache folder: a cleaner may have taken files out of it.
    if let Ok(stamp) = fs::read_to_string(copy.join(STAMP))
        && stamp == format!("{from}{}", fingerprint(copy, false)?)
    {
        return Ok(copy.to_owned());
    }
    // Built beside it, so a copy that was cut short is never loaded.
    let fresh = copy.with_extension("new");
    remove(&fresh)?;
    copy_folder(source, &fresh)?;
    write_new(&fresh.join("manifest.json"), &manifest.to_string())?;
    write_new(&fresh.join(PAGE), &page)?;
    write_new(&fresh.join(STAMP), &format!("{from}{}", fingerprint(&fresh, false)?))?;
    remove(copy)?;
    fs::rename(&fresh, copy)?;
    Ok(copy.to_owned())
}

/// The manifest with its service worker in a background page, and that page.
/// None: the extension loads as it is. A worker that is no module would need
/// `importScripts`, which pages lack.
fn with_page(mut manifest: Value) -> Option<(Value, String)> {
    let asks = |key: &str| manifest[key].as_array().is_some_and(|p| p.iter().any(|p| p.as_str().is_some_and(|p| MISSING.contains(&p))));
    if !asks("permissions") {
        return None;
    }
    // Version 2 lists its public files in another shape, and predates workers.
    if manifest["manifest_version"] != 3 {
        return None;
    }
    let background = manifest["background"].as_object()?;
    if background.contains_key("scripts") || background.contains_key("page") || background.get("type")? != "module" {
        return None;
    }
    let worker = background.get("service_worker")?.as_str()?.trim_start_matches("./").trim_start_matches('/');
    // A website allowed to load this page could run the background a second time.
    let mut public = manifest["web_accessible_resources"].as_array().into_iter().flatten().filter_map(|r| r["resources"].as_array()).flatten();
    if public.any(|p| p.as_str().is_some_and(may_match_page)) {
        return None;
    }
    if worker.is_empty() || !worker.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) {
        return None;
    }
    let page = format!("<!doctype html><meta charset=\"utf-8\"><script type=\"module\" src=\"/{worker}\"></script>\n");
    manifest["background"] = json!({ "page": PAGE, "persistent": false });
    Some((manifest, page))
}

/// Whether a `web_accessible_resources` pattern could match [`PAGE`]. Says yes
/// too often for one with several `*`, never too seldom.
fn may_match_page(pattern: &str) -> bool {
    let pattern = pattern.trim_start_matches('/');
    match (pattern.split_once('*'), pattern.rsplit_once('*')) {
        (Some((start, _)), Some((_, end))) => PAGE.starts_with(start) && PAGE.ends_with(end),
        _ => pattern == PAGE,
    }
}

/// Changes when a file in the folder does: its name or size, and with `times`
/// its time. Contents are not read.
fn fingerprint(folder: &Path, times: bool) -> io::Result<String> {
    let mut hash = Sha256::new();
    hash.update(format!("{VERSION}\0"));
    walk(folder, &mut |path, meta| {
        let time = if times { meta.modified()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()) } else { 0 };
        hash.update(format!("{}\0{}\0{time}\0", path.strip_prefix(folder).unwrap_or(path).display(), meta.len()));
        Ok(())
    })?;
    Ok(format!("{:x}\n", hash.finalize()))
}

fn walk(folder: &Path, file: &mut dyn FnMut(&Path, &fs::Metadata) -> io::Result<()>) -> io::Result<()> {
    for path in entries(folder)? {
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            walk(&path, file)?;
        } else {
            file(&path, &meta)?;
        }
    }
    Ok(())
}

/// Replaces the file: a copied one can be read-only.
fn write_new(path: &Path, text: &str) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => fs::write(path, text),
    }
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for path in entries(from)? {
        let target = to.join(path.file_name().unwrap_or_default());
        if path.is_dir() {
            copy_folder(&path, &target)?;
        } else {
            // On APFS this shares the file's blocks instead of copying them.
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// The folder's entries in a fixed order. Left out: links, since WebKit refuses
/// an extension a file outside its folder and a copy would hand it over; a git
/// checkout's history; and a copy's own [`STAMP`].
fn entries(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_type()?.is_symlink() && entry.file_name() != ".git" && entry.file_name() != STAMP {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker() -> Value {
        json!({
            "manifest_version": 3,
            "permissions": ["storage", "notifications"],
            "background": { "service_worker": "./background/background.js", "type": "module" },
        })
    }

    struct Folders(PathBuf);

    impl Folders {
        fn new(name: &str, manifest: &Value) -> Self {
            let root = std::env::temp_dir().join(format!("astrolabe-ext-compat-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("ext/background")).unwrap();
            fs::write(root.join("ext/manifest.json"), manifest.to_string()).unwrap();
            fs::write(root.join("ext/background/background.js"), "one").unwrap();
            Self(root)
        }

        fn ext(&self) -> PathBuf {
            self.0.join("ext")
        }

        fn copy(&self) -> PathBuf {
            self.0.join("copies/1234")
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_module_worker_that_needs_a_missing_api_runs_in_a_page() {
        let (manifest, page) = with_page(worker()).unwrap();
        assert_eq!(manifest["background"], json!({ "page": PAGE, "persistent": false }));
        assert_eq!(manifest["permissions"], worker()["permissions"]);
        assert!(page.contains(r#"<script type="module" src="/background/background.js"></script>"#));
        assert!(SCRIPT.contains(&format!("\"/{PAGE}\"")), "the script looks for the page by name");
    }

    #[test]
    fn other_extensions_load_as_they_are() {
        let change = |key: &str, value: Value| {
            let mut manifest = worker();
            manifest[key] = value;
            manifest
        };
        for manifest in [
            json!({}),
            json!([1]),
            change("manifest_version", json!(2)),
            change("permissions", json!(["storage"])),
            change("background", json!({ "service_worker": "sw.js" })),
            change("background", json!({ "service_worker": "sw.js", "type": "module", "scripts": ["a.js"] })),
            change("background", json!({ "service_worker": "a\"><script>.js", "type": "module" })),
            change("background", json!({ "type": "module" })),
            change("web_accessible_resources", json!([{ "resources": ["a.png", "*.html"], "matches": ["<all_urls>"] }])),
        ] {
            assert!(with_page(manifest.clone()).is_none(), "{manifest}");
        }
    }

    #[test]
    fn the_copy_follows_the_extension_and_leaves_it_alone() {
        let f = Folders::new("copy", &worker());
        let script = || fs::read_to_string(f.copy().join("background/background.js")).unwrap();
        assert_eq!(loadable(&f.ext(), &f.copy()).unwrap(), f.copy());
        assert_eq!(script(), "one");
        let copied: Value = serde_json::from_slice(&fs::read(f.copy().join("manifest.json")).unwrap()).unwrap();
        assert_eq!(copied, with_page(worker()).unwrap().0);
        assert_eq!(fs::read_to_string(f.copy().join(PAGE)).unwrap(), with_page(worker()).unwrap().1);
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(f.ext().join("manifest.json")).unwrap()).unwrap(), worker());
        assert!(!f.ext().join(PAGE).exists());

        // Unchanged: the same copy is used again. An edit of the same size stays.
        fs::write(f.copy().join("background/background.js"), "0ne").unwrap();
        loadable(&f.ext(), &f.copy()).unwrap();
        assert_eq!(script(), "0ne");

        // Updated, with a file gone: a new copy, with nothing left of the old one.
        fs::write(f.ext().join("old.js"), "").unwrap();
        loadable(&f.ext(), &f.copy()).unwrap();
        assert!(f.copy().join("old.js").exists());
        fs::remove_file(f.ext().join("old.js")).unwrap();
        fs::write(f.ext().join("background/background.js"), "two!").unwrap();
        loadable(&f.ext(), &f.copy()).unwrap();
        assert_eq!(script(), "two!");
        assert!(!f.copy().join("old.js").exists());

        // Damaged, or cut short last time: made again.
        fs::remove_file(f.copy().join("background/background.js")).unwrap();
        fs::create_dir_all(f.0.join("copies/1234.new/left")).unwrap();
        loadable(&f.ext(), &f.copy()).unwrap();
        assert_eq!(script(), "two!");
        assert!(!f.copy().join("left").exists());
    }

    #[test]
    fn patterns_that_may_match_the_page() {
        for yes in ["*", "/*", "*.html", "astrolabe-*", "/astrolabe-background.html", "*back*.html"] {
            assert!(may_match_page(yes), "{yes}");
        }
        for no in ["images/*.png", "inline/menu/menu.html", "*.js.map", ""] {
            assert!(!may_match_page(no), "{no}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_extension_is_not_copied() {
        let f = Folders::new("link", &worker());
        fs::write(f.0.join("private"), "secret").unwrap();
        std::os::unix::fs::symlink(f.0.join("private"), f.ext().join("data.txt")).unwrap();
        std::os::unix::fs::symlink(&f.0, f.ext().join("up")).unwrap();
        loadable(&f.ext(), &f.copy()).unwrap();
        assert!(!f.copy().join("data.txt").exists() && !f.copy().join("up").exists());
    }

    #[test]
    fn an_extension_that_needs_nothing_is_not_copied() {
        let f = Folders::new("plain", &json!({ "permissions": ["storage"] }));
        assert_eq!(loadable(&f.ext(), &f.copy()).unwrap(), f.ext());
        assert!(!f.copy().exists());
    }
}
