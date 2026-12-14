//! FORK(review-items): what mods call to show and answer review items
//! (`docs/fork/review-items.md`).
//!
//! - `reviewItems(dir, waiting)` reads one `review_dir` ([`super::review_folder::scan`])
//!   on its own thread and resolves to `{ rows, more }`.
//! - `reviewFile(dir, id)` reads an item's `file` once and resolves to
//!   `{ text, sha }`: the pane draws `text`, and answers with `sha`.
//! - `reviewAnswer(dir, id, file, fields, { waiting, sha })` writes `response.json`
//!   or `closed.json` once, never replacing one. The app fills in `v`, `run`, `sha`
//!   and the time; the mod passes only what the person chose (`choice`, `notes`,
//!   `slate`, `reason`). An answer goes only to an item that is `open` now, with
//!   `waiting` as `reviewItems` takes it, and only when the `sha` the pane drew
//!   is the item's, so an answer can't land on another version of the file. The
//!   pane decides whether the person saw those bytes (the Asks panel's Approve on a
//!   plan's card is a fast path that reads the hash at the click).
//!
//! The writer follows the contract: one folder handle opened with
//! `O_DIRECTORY | O_NOFOLLOW`, a temporary file with an unpredictable name
//! created with `O_EXCL | O_NOFOLLOW` through that handle, linked into place
//! (which fails if the answer is already there), then the temporary name
//! removed. Writing is Unix only in v1, as item paths are.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use herdr_shell::{HostError, HostValue};
use serde_json::{Map, Value, json};

use super::review::{Ask, Item, Kind, Refusal, State, Urgency, is_id};
use super::review_folder::{self, ITEM_BYTES, Refused, Row};

/// `reviewItems(dir, waiting)`.
pub fn items_future(
    dir: String,
    waiting: bool,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    off_thread(move || items(&dir, waiting, now_ms()))
}

/// `reviewFile(dir, id)`.
pub fn file_future(
    dir: String,
    id: String,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    off_thread(move || file(&dir, &id, now_ms()))
}

/// `reviewAnswer(dir, id, file, fields, { waiting, sha })`.
pub fn answer_future(
    dir: String,
    id: String,
    file: String,
    fields: Value,
    options: Value,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    let waiting = options["waiting"].as_bool().unwrap_or(false);
    let seen = options["sha"].as_str().map(str::to_owned);
    off_thread(move || answer(&dir, &id, &file, fields, waiting, seen.as_deref(), now_ms()))
}

fn off_thread(
    work: impl FnOnce() -> Result<Value, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    let (tx, rx) = async_channel::bounded(1);
    let run = move || {
        let _ = tx.send_blocking(work());
    };
    #[cfg(not(test))]
    std::thread::spawn(run);
    // GPUI tests cannot be woken from a foreign thread (as `exec_future` in `src/mods.rs`).
    #[cfg(test)]
    run();
    async move {
        let value = rx
            .recv()
            .await
            .map_err(|_| HostError::new("the review work was lost"))?
            .map_err(HostError::new)?;
        Ok(crate::mods::to_host(&value))
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The rows of one `review_dir`, as mods see them.
pub fn items(dir: &str, waiting: bool, now_ms: u64) -> Result<Value, String> {
    let dir = review_folder::dir_from_label(dir)
        .ok_or("the review folder must be an absolute path with no `..`")?;
    let scan = review_folder::scan(&dir, now_ms, waiting);
    Ok(json!({ "rows": scan.rows.iter().map(row_json).collect::<Vec<_>>(), "more": scan.more }))
}

fn row_json(row: &Row) -> Value {
    match &row.item {
        Ok((item, state)) => json!({
            "folder": row.folder,
            "state": state_name(*state),
            "id": item.id,
            "kind": kind_name(item.kind),
            "ask": ask_name(item.ask),
            "title": item.title,
            "file": item.file.to_string_lossy(),
            "sha": item.sha,
            "urgency": urgency_name(item.urgency),
            "raisedMs": item.raised_ms,
            "expiresMs": item.expires_ms,
            "cwd": item.cwd.as_ref().map(|c| c.to_string_lossy()),
        }),
        Err(why) => json!({ "folder": row.folder, "state": "refused", "why": refused_text(why) }),
    }
}

fn state_name(s: State) -> &'static str {
    match s {
        State::Open => "open",
        State::Answered => "answered",
        State::Delivered => "delivered",
        State::Closed => "closed",
        State::Expired => "expired",
        State::Orphaned => "orphaned",
        State::Superseded => "superseded",
        State::Stuck => "stuck",
    }
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Plan => "plan",
        Kind::Slate => "slate",
        Kind::Findings => "findings",
        Kind::Risk => "risk",
        Kind::Handoff => "handoff",
    }
}

fn ask_name(a: Ask) -> &'static str {
    match a {
        Ask::Approval => "approval",
        Ask::Taste => "taste",
        Ask::Hands => "hands",
    }
}

fn urgency_name(u: Urgency) -> &'static str {
    match u {
        Urgency::Blocking => "blocking",
        Urgency::Soon => "soon",
        Urgency::Fyi => "fyi",
    }
}

fn refused_text(why: &Refused) -> String {
    match why {
        Refused::Unreadable => "item.json is missing or not a plain file".into(),
        Refused::TooBig => "item.json is over 64 KiB".into(),
        Refused::Contract(Refusal::NotJson) => "item.json is not a JSON object".into(),
        Refused::Contract(Refusal::Version) => "item.json is not version 1".into(),
        Refused::Contract(Refusal::Field(f)) => format!("item.json has a bad `{f}`"),
    }
}

/// An item's `file` as text and the hash of those same bytes, from one read.
pub fn file(dir: &str, id: &str, now_ms: u64) -> Result<Value, String> {
    let (_, item, _) = open_item(dir, id, now_ms, true)?;
    let (sha, bytes) = review_folder::read_file(&item.file)
        .ok_or("the file is gone, not a plain file, or over 1 MiB")?;
    let text = String::from_utf8(bytes).map_err(|_| "the file is not UTF-8 text")?;
    Ok(json!({ "text": text, "sha": sha }))
}

fn item_folder(dir: &str, id: &str) -> Result<std::path::PathBuf, String> {
    let dir = review_folder::dir_from_label(dir)
        .ok_or("the review folder must be an absolute path with no `..`")?;
    if !is_id(id) {
        return Err("not an item id".into());
    }
    let folder = dir.join(id);
    // The folder must be a real folder, not a symlink, as the reader requires.
    if !folder.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err("no such item".into());
    }
    Ok(folder)
}

fn open_item(
    dir: &str,
    id: &str,
    now_ms: u64,
    waiting: bool,
) -> Result<(std::path::PathBuf, Item, State), String> {
    let folder = item_folder(dir, id)?;
    let (item, state) =
        review_folder::read_one(&folder, id, now_ms, waiting).map_err(|why| refused_text(&why))?;
    Ok((folder, item, state))
}

/// Writes `response.json` (`file` = "response") or `closed.json` ("closed")
/// into item `id`'s folder. `fields` is what the person chose; the app's own
/// keys (`v`, `run`, `sha`, `answered_ms`, `closed_ms`) win over any it holds.
pub fn answer(
    dir: &str,
    id: &str,
    file: &str,
    fields: Value,
    waiting: bool,
    seen_sha: Option<&str>,
    now_ms: u64,
) -> Result<Value, String> {
    let Value::Object(mut body) = fields else {
        return Err("the answer must be an object".into());
    };
    let (folder, item, state) = open_item(dir, id, now_ms, waiting)?;
    let name = match file {
        "response" => {
            if state != State::Open {
                return Err(format!("the item is {}, not open", state_name(state)));
            }
            if seen_sha != Some(item.sha.as_str()) {
                return Err("the file changed since it was drawn".into());
            }
            stamp(&mut body, &item, true, now_ms);
            "response.json"
        }
        "closed" => {
            // An answer the session hasn't taken yet stays: closing would hide it.
            if matches!(state, State::Closed | State::Delivered | State::Answered) {
                return Err(format!("the item is already {}", state_name(state)));
            }
            stamp(&mut body, &item, false, now_ms);
            "closed.json"
        }
        _ => return Err("file must be \"response\" or \"closed\"".into()),
    };
    let bytes = serde_json::to_vec(&Value::Object(body)).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > ITEM_BYTES {
        return Err("the answer is over 64 KiB".into());
    }
    create_only(&folder, name, &bytes)?;
    Ok(Value::Null)
}

fn stamp(body: &mut Map<String, Value>, item: &Item, answer: bool, now_ms: u64) {
    body.insert("v".into(), json!(super::review::VERSION));
    body.insert("run".into(), json!(item.run));
    if answer {
        body.insert("sha".into(), json!(item.sha));
        body.insert("answered_ms".into(), json!(now_ms));
    } else {
        body.insert("closed_ms".into(), json!(now_ms));
        body.entry("reason").or_insert_with(|| json!("dismissed"));
    }
}

#[cfg(unix)]
fn create_only(folder: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    use std::ffi::CString;
    use std::fs::File;
    use std::hash::{BuildHasher, Hasher};
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;

    let c = |b: &[u8]| CString::new(b).map_err(|_| "a path holds a NUL".to_string());
    let dir_path = c(folder.as_os_str().as_bytes())?;
    // SAFETY: a NUL-terminated path; the descriptor is owned right after.
    let raw = unsafe {
        libc::open(
            dir_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        return Err(format!(
            "can't open the item folder: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `raw` is a fresh descriptor nobody else owns.
    let dir = unsafe { OwnedFd::from_raw_fd(raw) };

    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos()),
    );
    h.write_u32(std::process::id());
    let tmp = c(format!(".{name}.{:016x}.tmp", h.finish()).as_bytes())?;
    let target = c(name.as_bytes())?;

    // SAFETY: `dir` is open; `tmp` is NUL-terminated.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            tmp.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        )
    };
    if fd < 0 {
        return Err(format!(
            "can't write the answer: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `fd` is a fresh descriptor nobody else owns.
    let mut out = unsafe { File::from_raw_fd(fd) };
    let wrote = out.write_all(bytes).and_then(|()| out.sync_all());
    drop(out);
    let linked = match wrote {
        // SAFETY: both names are NUL-terminated and relative to the open `dir`.
        Ok(()) => match unsafe {
            libc::linkat(
                dir.as_raw_fd(),
                tmp.as_ptr(),
                dir.as_raw_fd(),
                target.as_ptr(),
                0,
            )
        } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        },
        Err(e) => Err(e),
    };
    // SAFETY: as above; the temporary name goes whether or not the link worked.
    unsafe { libc::unlinkat(dir.as_raw_fd(), tmp.as_ptr(), 0) };
    linked.map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{name} is already there"),
        _ => format!("can't write the answer: {e}"),
    })
}

#[cfg(not(unix))]
fn create_only(_folder: &Path, _name: &str, _bytes: &[u8]) -> Result<(), String> {
    Err("review answers are written on macOS and Linux only".into())
}

// The items here carry the temp folder's path, which is a Unix path only on Unix.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SEQ: AtomicUsize = AtomicUsize::new(0);

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "rh-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("review/retry-plan")).unwrap();
            fs::write(root.join("plan.md"), "# Plan\n").unwrap();
            let sha = review_folder::file_sha(&root.join("plan.md")).unwrap();
            let item = json!({
                "v": 1, "id": "retry-plan", "kind": "plan", "run": "r_1", "title": "Retry",
                "file": root.join("plan.md"), "sha": sha, "urgency": "blocking", "raised_ms": 1000
            });
            fs::write(root.join("review/retry-plan/item.json"), item.to_string()).unwrap();
            Self(root)
        }
        fn sha(&self) -> String {
            review_folder::file_sha(&self.0.join("plan.md")).unwrap()
        }
        fn review(&self) -> String {
            self.0.join("review").to_string_lossy().into_owned()
        }
        fn read(&self, name: &str) -> Value {
            serde_json::from_str(
                &fs::read_to_string(self.0.join("review/retry-plan").join(name)).unwrap(),
            )
            .unwrap()
        }
        fn state(&self) -> String {
            let rows = items(&self.review(), true, 5000).unwrap();
            rows["rows"][0]["state"].as_str().unwrap().to_owned()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rows_carry_what_a_pane_draws() {
        let d = Dir::new();
        fs::create_dir_all(d.0.join("review/broken")).unwrap();
        fs::write(d.0.join("review/broken/item.json"), "{").unwrap();
        let got = items(&d.review(), true, 5000).unwrap();
        assert_eq!(got["more"], false);
        assert_eq!(
            got["rows"][0],
            json!({ "folder": "broken", "state": "refused", "why": "item.json is not a JSON object" })
        );
        let row = &got["rows"][1];
        assert_eq!(row["state"], "open");
        assert_eq!(row["kind"], "plan");
        assert_eq!(row["ask"], "approval");
        assert_eq!(row["urgency"], "blocking");
        assert_eq!(row["title"], "Retry");
        assert_eq!(row["raisedMs"], 1000);
        assert_eq!(row["expiresMs"], Value::Null);
        assert!(items("relative/dir", true, 0).is_err());
    }

    #[test]
    fn an_answer_is_stamped_and_written_once() {
        let d = Dir::new();
        let fields = json!({ "choice": "approve", "v": 9, "run": "forged", "sha": "forged" });
        answer(
            &d.review(),
            "retry-plan",
            "response",
            fields.clone(),
            true,
            Some(&d.sha()),
            7000,
        )
        .unwrap();
        let wrote = d.read("response.json");
        assert_eq!(wrote["choice"], "approve");
        assert_eq!(wrote["v"], 1);
        assert_eq!(wrote["run"], "r_1");
        assert_eq!(wrote["sha"].as_str().unwrap().len(), 64);
        assert_eq!(wrote["answered_ms"], 7000);
        assert_eq!(d.state(), "answered");
        let again = answer(
            &d.review(),
            "retry-plan",
            "response",
            fields,
            true,
            Some(&d.sha()),
            8000,
        )
        .unwrap_err();
        assert_eq!(again, "the item is answered, not open");
        let leftovers: Vec<_> = fs::read_dir(d.0.join("review/retry-plan"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn an_answer_never_replaces_a_file_already_there() {
        let d = Dir::new();
        fs::write(d.0.join("review/retry-plan/closed.json"), "not ours").unwrap();
        // A foreign closed.json makes the item stuck: no answer, and Clear can't replace it.
        assert_eq!(d.state(), "stuck");
        let err = answer(
            &d.review(),
            "retry-plan",
            "response",
            json!({}),
            true,
            Some(&d.sha()),
            7000,
        )
        .unwrap_err();
        assert_eq!(err, "the item is stuck, not open");
        let err = answer(
            &d.review(),
            "retry-plan",
            "closed",
            json!({}),
            true,
            Some(&d.sha()),
            7000,
        )
        .unwrap_err();
        assert_eq!(err, "closed.json is already there");
        assert_eq!(
            fs::read_to_string(d.0.join("review/retry-plan/closed.json")).unwrap(),
            "not ours"
        );
    }

    #[test]
    fn clear_writes_closed_with_a_reason() {
        let d = Dir::new();
        answer(
            &d.review(),
            "retry-plan",
            "closed",
            json!({}),
            true,
            Some(&d.sha()),
            7000,
        )
        .unwrap();
        let wrote = d.read("closed.json");
        assert_eq!(
            wrote,
            json!({ "v": 1, "run": "r_1", "closed_ms": 7000, "reason": "dismissed" })
        );
        assert_eq!(d.state(), "closed");
        let err = answer(
            &d.review(),
            "retry-plan",
            "closed",
            json!({}),
            true,
            Some(&d.sha()),
            8000,
        )
        .unwrap_err();
        assert_eq!(err, "the item is already closed");
    }

    #[test]
    fn a_changed_file_takes_no_answer() {
        let d = Dir::new();
        fs::write(d.0.join("plan.md"), "# Plan, edited\n").unwrap();
        let err = answer(
            &d.review(),
            "retry-plan",
            "response",
            json!({ "choice": "approve" }),
            true,
            Some(&d.sha()),
            7000,
        )
        .unwrap_err();
        assert_eq!(err, "the item is superseded, not open");
        assert!(!d.0.join("review/retry-plan/response.json").exists());
    }

    #[test]
    fn an_answer_binds_to_what_was_drawn_and_to_a_live_session() {
        let d = Dir::new();
        let drawn = file(&d.review(), "retry-plan", 5000).unwrap();
        assert_eq!(drawn["text"], "# Plan\n");
        assert_eq!(drawn["sha"], d.sha());
        let ok = || json!({ "choice": "approve" });
        let err = answer(
            &d.review(),
            "retry-plan",
            "response",
            ok(),
            true,
            Some(&"b".repeat(64)),
            7000,
        )
        .unwrap_err();
        assert_eq!(err, "the file changed since it was drawn");
        let err = answer(
            &d.review(),
            "retry-plan",
            "response",
            ok(),
            true,
            None,
            7000,
        )
        .unwrap_err();
        assert_eq!(err, "the file changed since it was drawn");
        let err = answer(
            &d.review(),
            "retry-plan",
            "response",
            ok(),
            false,
            Some(&d.sha()),
            7000,
        )
        .unwrap_err();
        assert_eq!(err, "the item is orphaned, not open");
        assert!(!d.0.join("review/retry-plan/response.json").exists());
        // Clear still works when the session is gone.
        answer(
            &d.review(),
            "retry-plan",
            "closed",
            json!({}),
            false,
            None,
            7000,
        )
        .unwrap();
    }

    #[test]
    fn clear_leaves_an_answer_the_session_has_not_taken() {
        let d = Dir::new();
        answer(
            &d.review(),
            "retry-plan",
            "response",
            json!({ "choice": "approve" }),
            true,
            Some(&d.sha()),
            7000,
        )
        .unwrap();
        let err = answer(
            &d.review(),
            "retry-plan",
            "closed",
            json!({}),
            true,
            None,
            8000,
        )
        .unwrap_err();
        assert_eq!(err, "the item is already answered");
    }

    #[test]
    fn a_file_that_is_not_text_is_not_drawn() {
        let d = Dir::new();
        fs::write(d.0.join("plan.md"), [0xff, 0xfe]).unwrap();
        assert_eq!(
            file(&d.review(), "retry-plan", 5000).unwrap_err(),
            "the file is not UTF-8 text"
        );
        fs::remove_file(d.0.join("plan.md")).unwrap();
        assert!(file(&d.review(), "retry-plan", 5000).is_err());
    }

    #[test]
    fn bad_calls_are_refused() {
        let d = Dir::new();
        let ok = || json!({});
        assert!(
            answer(
                &d.review(),
                "../x",
                "response",
                ok(),
                true,
                Some(&d.sha()),
                0
            )
            .is_err()
        );
        assert!(
            answer(
                &d.review(),
                "retry-plan",
                "delivered",
                ok(),
                true,
                Some(&d.sha()),
                0
            )
            .is_err()
        );
        assert!(
            answer(
                &d.review(),
                "retry-plan",
                "response",
                json!("approve"),
                true,
                Some(&d.sha()),
                0
            )
            .is_err()
        );
        assert!(
            answer(
                &d.review(),
                "missing",
                "response",
                ok(),
                true,
                Some(&d.sha()),
                0
            )
            .is_err()
        );
        let big = json!({ "notes": "x".repeat(ITEM_BYTES as usize) });
        assert_eq!(
            answer(
                &d.review(),
                "retry-plan",
                "response",
                big,
                true,
                Some(&d.sha()),
                7000
            )
            .unwrap_err(),
            "the answer is over 64 KiB"
        );
        std::os::unix::fs::symlink(d.0.join("review/retry-plan"), d.0.join("review/linked"))
            .unwrap();
        assert_eq!(
            answer(
                &d.review(),
                "linked",
                "response",
                ok(),
                true,
                Some(&d.sha()),
                7000
            )
            .unwrap_err(),
            "no such item"
        );
    }

    #[test]
    fn the_future_resolves_to_the_rows() {
        let d = Dir::new();
        let value = futures_lite_block_on(items_future(d.review(), true));
        let rows = crate::mods::from_host(&value.unwrap());
        assert_eq!(rows["rows"][0]["id"], "retry-plan");
    }

    fn futures_lite_block_on<F: std::future::Future>(f: F) -> F::Output {
        // The test build runs the work inline, so the channel already holds the result.
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let mut f = std::pin::pin!(f);
        match f.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(v) => v,
            std::task::Poll::Pending => panic!("not ready"),
        }
    }
}
