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
use std::io::{self, Error};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// The user script. It looks for [`PAGE`] by name.
pub const SCRIPT: &str = include_str!("webkit_ext_compat.js");

/// The page that runs the service worker's script.
const PAGE: &str = "astrolabe-background.html";
/// Holds the fingerprint of the folder a copy was made from.
const STAMP: &str = ".astrolabe-copied-from";
/// Raise it when a copy made by an older build must be made again.
const VERSION: u32 = 1;
/// Permissions for APIs that WebKit lacks and the script fills in.
const MISSING: [&str; 5] = ["downloads", "idle", "management", "notifications", "privacy"];
/// Deeper than any extension; a folder linking to its own parent ends here.
const MAX_DEPTH: usize = 24;

/// The folder WebKit should load the extension in `source` from: `source`, or
/// an up-to-date copy at `copy` when its background needs the page.
pub fn loadable(source: &Path, copy: &Path) -> io::Result<PathBuf> {
    let manifest = fs::read(source.join("manifest.json"))?;
    // Not JSON: WebKit says what is wrong with it.
    let Some((manifest, page)) = serde_json::from_slice(&manifest).ok().and_then(with_page) else {
        return Ok(source.to_owned());
    };
    let stamp = fingerprint(source)?;
    if fs::read_to_string(copy.join(STAMP)).is_ok_and(|s| s == stamp) {
        return Ok(copy.to_owned());
    }
    // Built beside it, so a copy that was cut short is never loaded.
    let fresh = copy.with_extension("new");
    remove(&fresh)?;
    copy_folder(source, &fresh, 0)?;
    // A copied file can be read-only, or a hard-to-replace link: write anew.
    for (name, text) in [("manifest.json", manifest.to_string()), (PAGE, page), (STAMP, stamp)] {
        let path = fresh.join(name);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => fs::write(path, text)?,
        }
    }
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
    let background = manifest["background"].as_object()?;
    if background.contains_key("scripts") || background.contains_key("page") || background.get("type")? != "module" {
        return None;
    }
    let worker = background.get("service_worker")?.as_str()?.trim_start_matches("./").trim_start_matches('/');
    if worker.is_empty() || !worker.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) {
        return None;
    }
    let page = format!("<!doctype html><meta charset=\"utf-8\"><script type=\"module\" src=\"/{worker}\"></script>\n");
    manifest["background"] = json!({ "page": PAGE, "persistent": false });
    Some((manifest, page))
}

/// Changes when any file in the folder does: names, sizes and times, not contents.
fn fingerprint(folder: &Path) -> io::Result<String> {
    let mut hash = Sha256::new();
    hash.update(format!("{VERSION}\0{}\0", folder.display()));
    walk(folder, 0, &mut |path, meta| {
        let time = meta.modified()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        hash.update(format!("{}\0{}\0{time}\0", path.display(), meta.len()));
        Ok(())
    })?;
    Ok(format!("{:x}", hash.finalize()))
}

fn walk(folder: &Path, depth: usize, file: &mut dyn FnMut(&Path, &fs::Metadata) -> io::Result<()>) -> io::Result<()> {
    for path in entries(folder, depth)? {
        let meta = fs::metadata(&path)?;
        if meta.is_dir() {
            walk(&path, depth + 1, file)?;
        } else {
            file(&path, &meta)?;
        }
    }
    Ok(())
}

fn copy_folder(from: &Path, to: &Path, depth: usize) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for path in entries(from, depth)? {
        let target = to.join(path.file_name().unwrap_or_default());
        if fs::metadata(&path)?.is_dir() {
            copy_folder(&path, &target, depth + 1)?;
        } else {
            // On APFS this shares the file's blocks instead of copying them.
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// The folder's entries in a fixed order, without a git checkout's history.
fn entries(folder: &Path, depth: usize) -> io::Result<Vec<PathBuf>> {
    if depth > MAX_DEPTH {
        return Err(Error::other("the extension's folders are nested too deep"));
    }
    let mut paths = fs::read_dir(folder)?.map(|e| e.map(|e| e.path())).collect::<io::Result<Vec<_>>>()?;
    paths.retain(|p| p.file_name().is_some_and(|n| n != ".git"));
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
            change("permissions", json!(["storage"])),
            change("background", json!({ "service_worker": "sw.js" })),
            change("background", json!({ "service_worker": "sw.js", "type": "module", "scripts": ["a.js"] })),
            change("background", json!({ "service_worker": "a\"><script>.js", "type": "module" })),
            change("background", json!({ "type": "module" })),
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
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(f.ext().join("manifest.json")).unwrap()).unwrap(), worker());
        assert!(!f.ext().join(PAGE).exists());

        // Unchanged: the same copy is used again.
        fs::write(f.copy().join("marker"), "").unwrap();
        loadable(&f.ext(), &f.copy()).unwrap();
        assert!(f.copy().join("marker").exists());

        // Updated, with a file gone: a new copy, with nothing left of the old one.
        fs::write(f.ext().join("background/background.js"), "two!").unwrap();
        loadable(&f.ext(), &f.copy()).unwrap();
        assert_eq!(script(), "two!");
        assert!(!f.copy().join("marker").exists());
    }

    #[test]
    fn an_extension_that_needs_nothing_is_not_copied() {
        let f = Folders::new("plain", &json!({ "permissions": ["storage"] }));
        assert_eq!(loadable(&f.ext(), &f.copy()).unwrap(), f.ext());
        assert!(!f.copy().exists());
    }
}
