//! FORK(review-items): the review-item contract. An agent session asks the
//! person to review something (a plan, a set of questions, findings, a risk
//! call, a handoff) by writing a folder; the app shows it and writes the
//! answer back into the same folder. `docs/fork/review-items.md` is the spec.
//!
//! This module holds the contract's two pure parts: [`parse_item`] reads an
//! `item.json`, and [`state`] decides an item's state from the files in its
//! folder, the clock, the reviewed file's current hash and whether anything
//! still waits for the answer. Both are checked against the shared fixtures in
//! `tests/fixtures/review-items/`, which the writing side tests against too.
//!
//! Everything in a folder was written by another process. [`parse_item`]
//! refuses what doesn't fit the contract instead of guessing, and every
//! string it keeps is display text, never markup or a command.

use std::path::PathBuf;

use serde_json::Value;

/// The contract version this module reads.
pub const VERSION: u64 = 1;
/// Most characters of a title kept; a longer title is refused, not cut.
const TITLE_CHARS: usize = 200;
/// Most bytes of a path kept; a longer one is refused.
const PATH_BYTES: usize = 4096;

/// What the item asks the person to review. The kind picks the pane and its
/// buttons; the contract carries no button list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A plan document: Approve, Approve with notes, Send feedback.
    Plan,
    /// A set of questions with options (the Decisions pane's slate).
    Slate,
    /// Review findings pinned to a document or diff.
    Findings,
    /// A choice between options scored for risk.
    Risk,
    /// What a finished session left for the next one.
    Handoff,
}

/// Which of the person's three questions the item asks. Needs you groups by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A yes or no on something risky or hard to undo.
    Approval,
    /// A judgment call with no single right answer.
    Taste,
    /// Work only the person can do: their machine, an account only they reach.
    Hands,
}

impl Kind {
    /// The question a kind asks when the item names none.
    pub fn default_ask(self) -> Ask {
        match self {
            Kind::Plan | Kind::Risk => Ask::Approval,
            Kind::Slate | Kind::Findings => Ask::Taste,
            Kind::Handoff => Ask::Hands,
        }
    }
}

/// How soon the person should look. Needs you sorts by this, then by expiry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Urgency {
    /// The session can't go on until it is answered.
    Blocking,
    /// The session goes on, but the answer changes what it does next.
    Soon,
    /// For the record; no answer is needed.
    Fyi,
}

/// One parsed `item.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The item's folder name: `[a-z0-9-]`, 1 to 64 characters.
    pub id: String,
    pub kind: Kind,
    /// `ask` from the item, or the kind's default.
    pub ask: Ask,
    /// The writer's nonce for this raise. An answer counts only with the same run.
    pub run: String,
    pub title: String,
    /// The file under review, absolute.
    pub file: PathBuf,
    /// SHA-256 of `file`'s bytes when the item was raised, lowercase hex.
    pub sha: String,
    pub urgency: Urgency,
    /// When it was raised, ms since the Unix epoch.
    pub raised_ms: u64,
    /// When the writer stops waiting, ms since the Unix epoch.
    pub expires_ms: Option<u64>,
    /// The folder the session works in, absolute, for display.
    pub cwd: Option<PathBuf>,
}

/// Why an `item.json` was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotJson,
    Version,
    Field(&'static str),
}

/// An item's state. "Shown" is not here: whether the app has drawn an item is
/// the app's own business, not something the folder records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Waiting for the person.
    Open,
    /// The person answered; the writer hasn't taken it yet.
    Answered,
    /// The writer took the answer (`delivered.json`). Done.
    Delivered,
    /// The person dismissed it (`closed.json`). Done.
    Closed,
    /// Its `expires_ms` passed with no answer. The writer stopped waiting.
    Expired,
    /// Nothing waits for the answer any more: the session's terminal is gone
    /// or no longer points at this folder. An answer it holds goes nowhere.
    Orphaned,
    /// The reviewed file changed or went away after the item was raised, so
    /// an answer would approve something the person never read.
    Superseded,
    /// A `response.json` or `closed.json` is there but isn't for this raise
    /// (another run or version, or not readable). Answers are create-only, so
    /// the app can't write one: the session has to raise a new folder.
    Stuck,
}

impl State {
    /// Only an open item takes an answer.
    #[allow(dead_code)]
    pub fn answerable(self) -> bool {
        self == State::Open
    }
}

/// What the app knows about an item's folder at one moment.
#[derive(Clone, Debug, Default)]
pub struct Folder<'a> {
    /// `response.json`, if there is one.
    pub response: Option<&'a str>,
    /// `closed.json`, if there is one.
    pub closed: Option<&'a str>,
    /// `delivered.json`, if there is one.
    pub delivered: Option<&'a str>,
}

/// Reads one `item.json` found in the folder named `folder_name`.
pub fn parse_item(folder_name: &str, text: &str) -> Result<Item, Refusal> {
    let v: Value = serde_json::from_str(text).map_err(|_| Refusal::NotJson)?;
    let o = v.as_object().ok_or(Refusal::NotJson)?;
    if o.get("v").and_then(Value::as_u64) != Some(VERSION) {
        return Err(Refusal::Version);
    }
    let s = |k: &'static str| o.get(k).and_then(Value::as_str).ok_or(Refusal::Field(k));
    let id = s("id")?;
    if id != folder_name || !is_id(id) {
        return Err(Refusal::Field("id"));
    }
    let kind = match s("kind")? {
        "plan" => Kind::Plan,
        "slate" => Kind::Slate,
        "findings" => Kind::Findings,
        "risk" => Kind::Risk,
        "handoff" => Kind::Handoff,
        _ => return Err(Refusal::Field("kind")),
    };
    let ask = match o.get("ask") {
        None | Some(Value::Null) => kind.default_ask(),
        Some(x) => match x.as_str() {
            Some("approval") => Ask::Approval,
            Some("taste") => Ask::Taste,
            Some("hands") => Ask::Hands,
            _ => return Err(Refusal::Field("ask")),
        },
    };
    let run = s("run")?;
    if !is_run(run) {
        return Err(Refusal::Field("run"));
    }
    let raw_title = s("title")?;
    let title = raw_title.trim();
    if title.is_empty() || raw_title.chars().count() > TITLE_CHARS || raw_title.chars().any(hidden)
    {
        return Err(Refusal::Field("title"));
    }
    let file = absolute(s("file")?).ok_or(Refusal::Field("file"))?;
    let sha = s("sha")?;
    if sha.len() != 64
        || !sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Refusal::Field("sha"));
    }
    let urgency = match s("urgency")? {
        "blocking" => Urgency::Blocking,
        "soon" => Urgency::Soon,
        "fyi" => Urgency::Fyi,
        _ => return Err(Refusal::Field("urgency")),
    };
    let raised_ms = o
        .get("raised_ms")
        .and_then(Value::as_u64)
        .ok_or(Refusal::Field("raised_ms"))?;
    let expires_ms = match o.get("expires_ms") {
        None | Some(Value::Null) => None,
        Some(x) => match x.as_u64() {
            Some(t) if t > raised_ms => Some(t),
            _ => return Err(Refusal::Field("expires_ms")),
        },
    };
    let cwd = match o.get("cwd") {
        None | Some(Value::Null) => None,
        Some(x) => Some(x.as_str().and_then(absolute).ok_or(Refusal::Field("cwd"))?),
    };
    Ok(Item {
        id: id.to_owned(),
        kind,
        ask,
        run: run.to_owned(),
        title: title.to_owned(),
        file,
        sha: sha.to_owned(),
        urgency,
        raised_ms,
        expires_ms,
        cwd,
    })
}

/// The item's state. `file_sha` is the reviewed file's SHA-256 now (`None`
/// when it can't be read), `now_ms` the clock, and `waiting` whether the
/// session's terminal is alive and its label still names this item's folder.
///
/// An answer, close or delivery marker counts only when its `run` is the
/// item's; an answer also needs the item's `sha`. A file that changed after
/// it was answered makes the item superseded, so an answer given on one
/// version never approves another.
pub fn state(
    item: &Item,
    folder: &Folder,
    file_sha: Option<&str>,
    now_ms: u64,
    waiting: bool,
) -> State {
    let ours = |text: Option<&str>, needs_sha: bool| {
        text.and_then(|t| serde_json::from_str::<Value>(t).ok())
            .is_some_and(|v| {
                v.get("v").and_then(Value::as_u64) == Some(VERSION)
                    && v.get("run").and_then(Value::as_str) == Some(item.run.as_str())
                    && (!needs_sha
                        || v.get("sha").and_then(Value::as_str) == Some(item.sha.as_str()))
            })
    };
    if ours(folder.closed, false) {
        return State::Closed;
    }
    if ours(folder.delivered, false) {
        return State::Delivered;
    }
    if !waiting {
        return State::Orphaned;
    }
    if file_sha != Some(item.sha.as_str()) {
        return State::Superseded;
    }
    if ours(folder.response, true) {
        return State::Answered;
    }
    if folder.response.is_some() || folder.closed.is_some() {
        return State::Stuck;
    }
    if item.expires_ms.is_some_and(|t| now_ms >= t) {
        return State::Expired;
    }
    State::Open
}

pub(super) fn is_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The same rule as the Decisions pane's run id.
fn is_run(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Characters that draw as nothing or change how text around them reads:
/// controls, format and bidi marks, line separators, fillers and variation
/// selectors. Refused in a title and in a path, so what the person sees is
/// what the item names.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00ad}'
                | '\u{034f}'
                | '\u{061c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{13430}'..='\u{1343f}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e007f}'
                | '\u{e0100}'..='\u{e01ef}'
        )
}

/// An absolute path with no `..` and no [`hidden`] characters.
pub(super) fn absolute(s: &str) -> Option<PathBuf> {
    if s.len() > PATH_BYTES || s.chars().any(hidden) {
        return None;
    }
    // Checked as text, so the shared cases pass on Windows too
    // (`Path::is_absolute` says no to `/tmp/x` there). `\` counts as a
    // separator for `..` because Windows reads it as one.
    let rest = s.strip_prefix('/')?;
    // A second separator up front is a network share on Windows.
    let share = rest.starts_with(['/', '\\']);
    let dotdot = s.split(['/', '\\']).any(|c| c == "..");
    (!share && !dotdot).then(|| PathBuf::from(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    /// How many shared cases there are, so one can't stop running unnoticed.
    const CASES: usize = 54;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/review-items/cases")
    }

    fn read(dir: &Path, name: &str) -> Option<String> {
        fs::read_to_string(dir.join(name)).ok()
    }

    fn expected(name: &str) -> Option<State> {
        Some(match name {
            "open" => State::Open,
            "answered" => State::Answered,
            "delivered" => State::Delivered,
            "closed" => State::Closed,
            "expired" => State::Expired,
            "orphaned" => State::Orphaned,
            "superseded" => State::Superseded,
            "stuck" => State::Stuck,
            _ => return None,
        })
    }

    /// Every shared case: an `item.json` the contract refuses expects
    /// `"refused"`; any other names the state `case.json` expects.
    #[test]
    fn shared_cases() {
        let mut ran = 0;
        let mut dirs: Vec<_> = fs::read_dir(fixtures())
            .expect("fixtures")
            .map(|e| e.unwrap().path())
            .collect();
        dirs.sort();
        for dir in dirs {
            let name = dir.file_name().unwrap().to_str().unwrap().to_owned();
            let case: Value = serde_json::from_str(&read(&dir, "case.json").expect("case.json"))
                .expect("case.json parses");
            let want = case["expect"].as_str().expect("expect");
            let item = read(&dir, "item.json").expect("item.json");
            // A case's item lives in a folder named by `folder` (default: the item's own id).
            let folder_name = case["folder"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    serde_json::from_str::<Value>(&item)
                        .ok()
                        .and_then(|v| v["id"].as_str().map(str::to_owned))
                        .unwrap_or_default()
                });
            match parse_item(&folder_name, &item) {
                Err(why) => assert_eq!(
                    want, "refused",
                    "{name}: refused ({why:?}), expected {want}"
                ),
                Ok(it) => {
                    let (response, closed, delivered) = (
                        read(&dir, "response.json"),
                        read(&dir, "closed.json"),
                        read(&dir, "delivered.json"),
                    );
                    let folder = Folder {
                        response: response.as_deref(),
                        closed: closed.as_deref(),
                        delivered: delivered.as_deref(),
                    };
                    let got = state(
                        &it,
                        &folder,
                        case["file_sha"].as_str(),
                        case["now_ms"].as_u64().expect("now_ms"),
                        case["waiting"].as_bool().expect("waiting"),
                    );
                    assert_eq!(Some(got), expected(want), "{name}");
                    if let Some(ask) = case["expect_ask"].as_str() {
                        let got = match it.ask {
                            Ask::Approval => "approval",
                            Ask::Taste => "taste",
                            Ask::Hands => "hands",
                        };
                        assert_eq!(got, ask, "{name}: ask");
                    }
                }
            }
            ran += 1;
        }
        assert_eq!(ran, CASES, "a shared case was added or lost: update CASES");
    }

    /// The judge has to be able to fail: an answer given on another version
    /// or for another run must never count, or this test goes red.
    #[test]
    fn a_stale_answer_never_counts() {
        let sha = "a".repeat(64);
        let item = parse_item("p", &format!(r#"{{"v":1,"id":"p","kind":"plan","run":"r1","title":"t","file":"/x/plan.md","sha":"{sha}","urgency":"blocking","raised_ms":1}}"#)).unwrap();
        let old = format!(
            r#"{{"v":1,"run":"r1","sha":"{}","choice":"approve"}}"#,
            "b".repeat(64)
        );
        let other_run = format!(r#"{{"v":1,"run":"r0","sha":"{sha}","choice":"approve"}}"#);
        for response in [old.as_str(), other_run.as_str(), "not json", "{}"] {
            let f = Folder {
                response: Some(response),
                ..Default::default()
            };
            assert_eq!(
                state(&item, &f, Some(&sha), 2, true),
                State::Stuck,
                "{response}"
            );
        }
        let good = format!(r#"{{"v":1,"run":"r1","sha":"{sha}","choice":"approve"}}"#);
        assert_eq!(
            state(
                &item,
                &Folder {
                    response: Some(&good),
                    ..Default::default()
                },
                Some(&sha),
                2,
                true
            ),
            State::Answered
        );
    }

    #[test]
    fn ask_defaults_by_kind_and_an_item_can_override_it() {
        let item = |kind: &str, ask: &str| {
            let sha = "a".repeat(64);
            let text = format!(
                r#"{{"v":1,"id":"x","kind":"{kind}"{ask},"run":"r","title":"t","file":"/f","sha":"{sha}","urgency":"soon","raised_ms":1}}"#
            );
            parse_item("x", &text)
        };
        for (kind, ask) in [
            ("plan", Ask::Approval),
            ("risk", Ask::Approval),
            ("slate", Ask::Taste),
            ("findings", Ask::Taste),
            ("handoff", Ask::Hands),
        ] {
            assert_eq!(item(kind, "").unwrap().ask, ask, "{kind}");
        }
        assert_eq!(item("plan", r#","ask":"taste""#).unwrap().ask, Ask::Taste);
        assert_eq!(item("plan", r#","ask":null"#).unwrap().ask, Ask::Approval);
        assert_eq!(
            item("plan", r#","ask":"Taste""#),
            Err(Refusal::Field("ask"))
        );
    }

    #[test]
    fn only_open_takes_an_answer() {
        assert!(State::Open.answerable());
        for s in [
            State::Answered,
            State::Delivered,
            State::Closed,
            State::Expired,
            State::Orphaned,
            State::Superseded,
            State::Stuck,
        ] {
            assert!(!s.answerable(), "{s:?}");
        }
    }
}
