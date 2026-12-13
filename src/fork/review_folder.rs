//! FORK(review-items): reads one terminal's `review_dir` folder into rows with
//! a state each (`docs/fork/review-items.md`). [`super::review`] holds the pure
//! rules; this file does the disk work and keeps to the contract's reader limits:
//!
//! - `item.json`, the answer files and `file` open only as regular files,
//!   without blocking, so a FIFO or device is refused, not waited on;
//! - a symlinked item folder is skipped, and on Unix `item.json` and the answer
//!   files are opened without following a symlink;
//! - at most [`ITEM_BYTES`] of `item.json` or an answer file, [`FILE_BYTES`] of
//!   `file`, and [`MAX_ITEMS`] item folders per `review_dir`.
//!
//! A `response.json` or `closed.json` that is there but can't be read counts
//! as there and not this item's, so the item shows `stuck` instead of looking
//! unanswered; an unreadable `delivered.json` counts as absent. A `file` that
//! can't be read in full counts as gone, so the item shows `superseded`.
//!
//! Only folders named like an id are listed, and the listing stops after
//! [`LIST_LIMIT`] entries. A scan can read and hash up to 64 MiB, so callers
//! run it off the UI thread and not on every frame.
//!
//! Paths in v1 are Unix paths (`/...`, checked as text). A Windows path
//! (`C:\...`) is refused; a later version of the contract names a Windows form.

use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::review::{Folder, Item, Refusal, State, parse_item, state};

/// Most bytes read from `item.json` or an answer file.
pub const ITEM_BYTES: u64 = 64 * 1024;
/// Most bytes read from an item's `file`.
pub const FILE_BYTES: u64 = 1024 * 1024;
/// Most item folders listed per `review_dir`.
pub const MAX_ITEMS: usize = 64;
/// Most directory entries looked at per `review_dir`, items or not.
pub const LIST_LIMIT: usize = 1024;

/// The folder a terminal's `review_dir` label names, if it is one the
/// contract allows: an absolute path with no `..` and nothing hidden.
pub fn dir_from_label(label: &str) -> Option<PathBuf> {
    super::review::absolute(label.trim())
}

/// One item folder, read.
#[derive(Debug, PartialEq)]
pub struct Row {
    /// The folder's name, which a good item's `id` equals.
    pub folder: String,
    /// The item and its state, or why `item.json` was refused.
    pub item: Result<(Item, State), Refused>,
}

/// Why an item folder shows no item.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// `item.json` is missing, not a regular file, a symlink, or unreadable.
    Unreadable,
    /// `item.json` is longer than [`ITEM_BYTES`].
    TooBig,
    /// `item.json` broke a contract rule.
    Contract(Refusal),
}

/// A read of one `review_dir`.
#[derive(Debug, Default, PartialEq)]
pub struct Scan {
    /// Item folders by name, at most [`MAX_ITEMS`].
    pub rows: Vec<Row>,
    /// More item folders were there than [`MAX_ITEMS`], or more entries than
    /// [`LIST_LIMIT`]; the rest weren't read.
    pub more: bool,
}

/// Reads every item folder in `dir`. `waiting` says the terminal is alive and
/// its label still names `dir`; when it is false every item is orphaned
/// unless closed or delivered. An unreadable `dir` reads as empty.
pub fn scan(dir: &Path, now_ms: u64, waiting: bool) -> Scan {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Scan::default();
    };
    let mut seen = 0;
    let mut names = Vec::new();
    for entry in entries {
        seen += 1;
        if seen > LIST_LIMIT {
            break;
        }
        let Ok(entry) = entry else { continue };
        // `file_type` doesn't follow symlinks, so a symlinked folder is not a dir here.
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        // A folder not named like an id can never hold an item.
        if let Ok(name) = entry.file_name().into_string()
            && super::review::is_id(&name)
        {
            names.push(name);
        }
    }
    names.sort();
    let more = seen > LIST_LIMIT || names.len() > MAX_ITEMS;
    names.truncate(MAX_ITEMS);
    let rows = names
        .into_iter()
        .map(|folder| {
            let item = read_one(&dir.join(&folder), &folder, now_ms, waiting);
            Row { folder, item }
        })
        .collect();
    Scan { rows, more }
}

pub(super) fn read_one(
    path: &Path,
    folder: &str,
    now_ms: u64,
    waiting: bool,
) -> Result<(Item, State), Refused> {
    let text = match read_capped(&path.join("item.json"), ITEM_BYTES, false) {
        Got::Text(t) => t,
        Got::TooBig => return Err(Refused::TooBig),
        Got::Missing | Got::Unreadable => return Err(Refused::Unreadable),
    };
    let item = parse_item(folder, &text).map_err(Refused::Contract)?;
    let answer = |name: &str| match read_capped(&path.join(name), ITEM_BYTES, false) {
        Got::Text(t) => Some(t),
        Got::Missing => None,
        // There but unreadable: present, and never this item's.
        Got::TooBig | Got::Unreadable => Some(String::new()),
    };
    let (response, closed) = (answer("response.json"), answer("closed.json"));
    let delivered = answer("delivered.json").filter(|t| !t.is_empty());
    let file_sha = file_sha(&item.file);
    let folder = Folder {
        response: response.as_deref(),
        closed: closed.as_deref(),
        delivered: delivered.as_deref(),
    };
    let state = state(&item, &folder, file_sha.as_deref(), now_ms, waiting);
    Ok((item, state))
}

/// The SHA-256 of `path` in lowercase hex, if it is a regular file of at most
/// [`FILE_BYTES`] that reads in full.
pub fn file_sha(path: &Path) -> Option<String> {
    read_file(path).map(|(sha, _)| sha)
}

/// `path`'s bytes and their SHA-256, from one read. A pane draws these bytes
/// and answers with this hash, so what the person saw is what they approve.
pub fn read_file(path: &Path) -> Option<(String, Vec<u8>)> {
    let mut file = open_regular(path, true).ok()?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > FILE_BYTES {
        return None;
    }
    let sha = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Some((sha, bytes))
}

enum Got {
    Text(String),
    Missing,
    TooBig,
    Unreadable,
}

fn read_capped(path: &Path, cap: u64, follow: bool) -> Got {
    let mut file = match open_regular(path, follow) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A dangling symlink is "not found" too, but it is there.
            return if path.symlink_metadata().is_ok() {
                Got::Unreadable
            } else {
                Got::Missing
            };
        }
        Err(_) => return Got::Unreadable,
    };
    let mut bytes = Vec::new();
    if file.by_ref().take(cap + 1).read_to_end(&mut bytes).is_err() {
        return Got::Unreadable;
    }
    if bytes.len() as u64 > cap {
        return Got::TooBig;
    }
    String::from_utf8(bytes).map_or(Got::Unreadable, Got::Text)
}

/// Opens `path` for reading only when it is a regular file, without blocking
/// on a FIFO. The type is checked before opening, so a device is never opened,
/// and again on the open file. With `follow` false, a symlink is refused (Unix:
/// also `O_NOFOLLOW`).
fn open_regular(path: &Path, follow: bool) -> std::io::Result<File> {
    let before = if follow {
        path.metadata()?
    } else {
        path.symlink_metadata()?
    };
    if !before.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let nofollow = if follow { 0 } else { libc::O_NOFOLLOW };
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | nofollow);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    Ok(file)
}

// The items here carry the temp folder's path, which is a Unix path only on Unix.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    /// A fresh `review_dir` and a plan file next to it.
    struct Dir {
        root: PathBuf,
    }

    impl Dir {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "rf-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("review")).unwrap();
            fs::write(root.join("plan.md"), "# Plan\n").unwrap();
            Self { root }
        }
        fn review(&self) -> PathBuf {
            self.root.join("review")
        }
        fn plan(&self) -> PathBuf {
            self.root.join("plan.md")
        }
        fn sha(&self) -> String {
            file_sha(&self.plan()).unwrap()
        }
        /// Writes `<review>/<id>/item.json` for an item on the plan file.
        fn item(&self, id: &str) -> PathBuf {
            let folder = self.review().join(id);
            fs::create_dir_all(&folder).unwrap();
            let item = serde_json::json!({
                "v": 1, "id": id, "kind": "plan", "run": "r_1", "title": "Retry",
                "file": self.plan().to_str().unwrap(), "sha": self.sha(), "urgency": "soon", "raised_ms": 1000
            });
            fs::write(folder.join("item.json"), item.to_string()).unwrap();
            folder
        }
        fn state(&self, id: &str) -> Result<State, Refused> {
            let scan = scan(&self.review(), 5000, true);
            let row = scan.rows.into_iter().find(|r| r.folder == id).expect("row");
            row.item.map(|(_, s)| s)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_label_must_be_an_absolute_path() {
        assert_eq!(
            dir_from_label(" /work/review \n"),
            Some(PathBuf::from("/work/review"))
        );
        for bad in [
            "",
            "review",
            "./review",
            "/work/../etc",
            "//host/share",
            "/work/\u{202e}x",
        ] {
            assert_eq!(dir_from_label(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_item_is_open_then_answered() {
        let d = Dir::new();
        let folder = d.item("retry-plan");
        assert_eq!(d.state("retry-plan"), Ok(State::Open));
        let answer = serde_json::json!({ "v": 1, "run": "r_1", "sha": d.sha(), "answered_ms": 2000, "choice": "approve" });
        fs::write(folder.join("response.json"), answer.to_string()).unwrap();
        assert_eq!(d.state("retry-plan"), Ok(State::Answered));
    }

    #[test]
    fn an_edited_or_deleted_file_supersedes_the_item() {
        let d = Dir::new();
        d.item("retry-plan");
        fs::write(d.plan(), "# Plan, edited\n").unwrap();
        assert_eq!(d.state("retry-plan"), Ok(State::Superseded));
        fs::remove_file(d.plan()).unwrap();
        assert_eq!(d.state("retry-plan"), Ok(State::Superseded));
    }

    #[test]
    fn a_file_past_the_limit_counts_as_gone() {
        let d = Dir::new();
        fs::write(d.plan(), vec![b'a'; FILE_BYTES as usize]).unwrap();
        assert!(file_sha(&d.plan()).is_some(), "exactly the limit is read");
        d.item("retry-plan");
        fs::write(d.plan(), vec![b'a'; FILE_BYTES as usize + 1]).unwrap();
        assert_eq!(file_sha(&d.plan()), None);
        assert_eq!(d.state("retry-plan"), Ok(State::Superseded));
    }

    #[test]
    fn a_big_or_missing_item_json_is_refused() {
        let d = Dir::new();
        let folder = d.item("big");
        fs::write(
            folder.join("item.json"),
            vec![b' '; ITEM_BYTES as usize + 1],
        )
        .unwrap();
        assert_eq!(d.state("big"), Err(Refused::TooBig));
        fs::create_dir_all(d.review().join("empty")).unwrap();
        assert_eq!(d.state("empty"), Err(Refused::Unreadable));
        let folder = d.item("not-utf8");
        fs::write(folder.join("item.json"), [0xff, 0xfe]).unwrap();
        assert_eq!(d.state("not-utf8"), Err(Refused::Unreadable));
    }

    #[test]
    fn a_folder_named_unlike_its_id_is_refused() {
        let d = Dir::new();
        let folder = d.item("retry-plan");
        fs::rename(&folder, d.review().join("other")).unwrap();
        assert_eq!(
            d.state("other"),
            Err(Refused::Contract(Refusal::Field("id")))
        );
    }

    #[test]
    fn an_answer_file_that_cannot_be_read_makes_the_item_stuck() {
        let d = Dir::new();
        let folder = d.item("big-answer");
        fs::write(
            folder.join("response.json"),
            vec![b' '; ITEM_BYTES as usize + 1],
        )
        .unwrap();
        assert_eq!(d.state("big-answer"), Ok(State::Stuck));
        let folder = d.item("dir-answer");
        fs::create_dir_all(folder.join("closed.json")).unwrap();
        assert_eq!(d.state("dir-answer"), Ok(State::Stuck));
    }

    #[test]
    fn a_gone_terminal_orphans_open_items_but_not_finished_ones() {
        let d = Dir::new();
        d.item("open-one");
        let done = d.item("closed-one");
        fs::write(
            done.join("closed.json"),
            r#"{"v":1,"run":"r_1","closed_ms":2000,"reason":"dismissed"}"#,
        )
        .unwrap();
        let scan = scan(&d.review(), 5000, false);
        let states: Vec<_> = scan
            .rows
            .iter()
            .map(|r| (r.folder.as_str(), r.item.as_ref().map(|(_, s)| *s).ok()))
            .collect();
        assert_eq!(
            states,
            [
                ("closed-one", Some(State::Closed)),
                ("open-one", Some(State::Orphaned))
            ]
        );
    }

    #[test]
    fn at_most_the_limit_of_folders_is_read_and_files_are_skipped() {
        let d = Dir::new();
        for i in 0..MAX_ITEMS + 1 {
            fs::create_dir_all(d.review().join(format!("item-{i:03}"))).unwrap();
        }
        fs::write(d.review().join("stray.json"), "{}").unwrap();
        let scan = scan(&d.review(), 5000, true);
        assert_eq!(scan.rows.len(), MAX_ITEMS);
        assert!(scan.more);
        assert_eq!(scan.rows[0].folder, "item-000");
        assert!(scan.rows.iter().all(|r| r.folder != "stray.json"));
    }

    #[test]
    fn folders_not_named_like_an_id_take_no_slot() {
        let d = Dir::new();
        for i in 0..MAX_ITEMS + 1 {
            fs::create_dir_all(d.review().join(format!("A-junk-{i:03}"))).unwrap();
        }
        fs::create_dir_all(d.review().join(".git")).unwrap();
        d.item("retry-plan");
        let scan = scan(&d.review(), 5000, true);
        let folders: Vec<_> = scan.rows.iter().map(|r| r.folder.as_str()).collect();
        assert_eq!(folders, ["retry-plan"]);
        assert!(!scan.more);
    }

    #[test]
    fn the_listing_stops_after_its_limit() {
        let d = Dir::new();
        for i in 0..LIST_LIMIT + 1 {
            fs::write(d.review().join(format!("f{i}")), "").unwrap();
        }
        let scan = scan(&d.review(), 5000, true);
        assert!(scan.rows.is_empty());
        assert!(scan.more);
    }

    #[test]
    fn an_unreadable_delivered_marker_counts_as_absent() {
        let d = Dir::new();
        let folder = d.item("retry-plan");
        fs::create_dir_all(folder.join("delivered.json")).unwrap();
        assert_eq!(d.state("retry-plan"), Ok(State::Open));
    }

    #[test]
    fn a_device_is_never_opened() {
        assert_eq!(file_sha(Path::new("/dev/null")), None);
        assert!(open_regular(Path::new("/dev/null"), true).is_err());
    }

    #[test]
    fn the_drawn_bytes_are_the_hashed_bytes() {
        let d = Dir::new();
        let (sha, bytes) = read_file(&d.plan()).unwrap();
        assert_eq!(bytes, b"# Plan\n");
        assert_eq!(sha, d.sha());
    }

    #[test]
    fn a_missing_review_dir_reads_as_empty() {
        let d = Dir::new();
        assert_eq!(scan(&d.root.join("nope"), 5000, true), Scan::default());
    }

    #[test]
    fn symlinks_are_not_followed_for_folders_or_item_files() {
        use std::os::unix::fs::symlink;
        let d = Dir::new();
        let real = d.item("real");
        symlink(&real, d.review().join("linked")).unwrap();
        let folders: Vec<_> = scan(&d.review(), 5000, true)
            .rows
            .into_iter()
            .map(|r| r.folder)
            .collect();
        assert_eq!(folders, ["real"], "a symlinked item folder is skipped");

        let folder = d.item("linked-item");
        let text = fs::read_to_string(folder.join("item.json")).unwrap();
        fs::write(d.root.join("elsewhere.json"), text).unwrap();
        fs::remove_file(folder.join("item.json")).unwrap();
        symlink(d.root.join("elsewhere.json"), folder.join("item.json")).unwrap();
        assert_eq!(d.state("linked-item"), Err(Refused::Unreadable));

        let folder = d.item("linked-answer");
        let answer = serde_json::json!({ "v": 1, "run": "r_1", "sha": d.sha(), "answered_ms": 2000, "choice": "approve" });
        fs::write(d.root.join("answer.json"), answer.to_string()).unwrap();
        symlink(d.root.join("answer.json"), folder.join("response.json")).unwrap();
        assert_eq!(
            d.state("linked-answer"),
            Ok(State::Stuck),
            "a symlinked answer is never taken"
        );

        let folder = d.item("dangling");
        symlink(d.root.join("no-such"), folder.join("response.json")).unwrap();
        assert_eq!(d.state("dangling"), Ok(State::Stuck));
    }

    #[test]
    fn a_fifo_is_refused_without_blocking() {
        let d = Dir::new();
        let fifo = |p: &Path| {
            let c = std::ffi::CString::new(p.to_str().unwrap()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        };
        let folder = d.item("fifo-item");
        fs::remove_file(folder.join("item.json")).unwrap();
        fifo(&folder.join("item.json"));
        assert_eq!(d.state("fifo-item"), Err(Refused::Unreadable));

        let folder = d.item("fifo-answer");
        fifo(&folder.join("response.json"));
        assert_eq!(d.state("fifo-answer"), Ok(State::Stuck));

        d.item("fifo-file");
        fs::remove_file(d.plan()).unwrap();
        fifo(&d.plan());
        assert_eq!(file_sha(&d.plan()), None);
        assert_eq!(d.state("fifo-file"), Ok(State::Superseded));
    }

    #[test]
    fn the_hash_is_lowercase_hex_sha256() {
        let d = Dir::new();
        let sha = d.sha();
        assert_eq!(sha.len(), 64);
        assert!(
            sha.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        fs::write(d.plan(), "").unwrap();
        assert_eq!(
            file_sha(&d.plan()).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
