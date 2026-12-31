//! `astrolabe-ctl phone asks`: what the relay is holding for an answer, for the Astrolabe app on a phone.
//!
//! The phone already reads this Mac's terminals from herdr-core. An approval or a question the relay
//! holds is in neither, so the phone could say "All clear" while the Mac didn't. This says which ones
//! there are, and nothing more: the relay takes an answer from the app on this Mac alone.
//!
//! The phone starts it over SSH and asks again every few seconds: one JSON-RPC line in, one out, the
//! way it talks to herdr-core. It only reads `state.json`, and ends when the phone does.

use crate::mcp::open_private_regular_read;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;

/// The most read of one request, and of `state.json`.
const REQUEST_MAX: u64 = 4096;
const STATE_MAX: usize = 4 * 1024 * 1024;
/// How long it waits for the next request, in seconds. A phone that went away without a word ends here.
const REQUEST_WAIT: u32 = 60;
/// The most asks sent, and the most characters of each text.
const MOST: usize = 50;
const TEXT_MAX: usize = 300;

pub(crate) fn serve(state_dir: &Path) -> io::Result<()> {
    answer(
        io::stdin().lock(),
        io::stdout().lock(),
        &state_dir.join("state.json"),
        // SAFETY: alarm only sets a timer; when it runs out the process ends, and it holds nothing.
        || unsafe {
            libc::alarm(REQUEST_WAIT);
        },
    )
}

/// One answer for each line of `requests`, until they end.
fn answer(
    mut requests: impl BufRead,
    mut answers: impl Write,
    state: &Path,
    waiting: impl Fn(),
) -> io::Result<()> {
    loop {
        waiting();
        let mut line = Vec::new();
        requests
            .by_ref()
            .take(REQUEST_MAX)
            .read_until(b'\n', &mut line)?;
        // The end, or a line longer than any the phone sends.
        if line.last() != Some(&b'\n') {
            return Ok(());
        }
        let request: Value = serde_json::from_slice(&line).unwrap_or(Value::Null);
        let id = request["id"].as_u64().unwrap_or(0);
        let said = if request["method"] == "asks" {
            json!({ "jsonrpc": "2.0", "id": id, "result": asks(open_private_regular_read(state, STATE_MAX)) })
        } else {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": 1, "message": "this only answers asks" } })
        };
        writeln!(answers, "{said}")?;
        answers.flush()?;
    }
}

/// `{readable, asks: [{id, kind, title, about, folder}]}`: the relay's part of what the Mac app
/// counts under Needs you. No file means no relay and nothing waiting; one that can't be read may
/// hold anything, so it isn't an empty list.
fn asks(file: Result<Option<Vec<u8>>, String>) -> Value {
    let state = match file {
        Ok(None) => return json!({ "readable": true, "asks": [] }),
        Ok(Some(bytes)) => serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(Value::is_object),
        Err(_) => None,
    };
    let Some(state) = state else {
        return json!({ "readable": false, "asks": [] });
    };
    let about = |item: &Value| {
        let session = item["sessionId"].as_str().unwrap_or("");
        cut(state["sessions"][session]["topic"].as_str().unwrap_or(""))
    };
    let mut seen = BTreeSet::new();
    let mut all = Vec::new();
    // As the Mac app lists them: approvals, then forms, each id once.
    for (list, is_form) in [("needsYou", false), ("forms", true)] {
        for item in state[list].as_array().into_iter().flatten() {
            let Some(id) = item["id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            if !seen.insert((is_form, id)) {
                continue;
            }
            let (kind, title) = if is_form {
                form(item)
            } else {
                ("approval", cut(item["title"].as_str().unwrap_or("")))
            };
            all.push(json!({
                "id": id,
                "kind": kind,
                "title": title,
                "about": about(item),
                "folder": cut(item["cwd"].as_str().unwrap_or("")),
            }));
        }
    }
    if all.len() > MOST {
        // One more row says how many aren't here, so a long list can't hide what is at its end.
        let rest = all.len() - MOST;
        all.truncate(MOST);
        all.push(json!({ "id": "more", "kind": "more", "title": format!("{rest} more waiting"), "about": "", "folder": "" }));
    }
    json!({ "readable": true, "asks": all })
}

/// A question reads as what it asks, or how many there are; another form as its title.
fn form(item: &Value) -> (&'static str, String) {
    match item["questions"].as_array().map(Vec::as_slice) {
        Some([one]) if item["inputKind"] == "question" => {
            ("question", cut(one["question"].as_str().unwrap_or("")))
        }
        Some(several @ [_, ..]) if item["inputKind"] == "question" => {
            ("question", format!("{} questions for you", several.len()))
        }
        _ => ("form", cut(item["title"].as_str().unwrap_or(""))),
    }
}

/// An agent wrote these words. The phone cleans them for display; this only keeps them short.
fn cut(text: &str) -> String {
    let mut short: String = text.chars().take(TEXT_MAX).collect();
    if short.len() < text.len() {
        short.pop();
        short.push('…');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(state: Value) -> Value {
        asks(Ok(Some(state.to_string().into_bytes())))
    }

    #[test]
    fn it_lists_what_the_mac_counts_and_nothing_that_could_answer_it() {
        let said = read(json!({
            "needsYou": [
                { "id": "a1", "sessionId": "s1", "title": "Allow Bash?", "detail": "rm -rf build", "cwd": "/Users/you/web",
                  "options": [{ "id": "allow" }], "lastLines": ["secret"] },
                { "id": "a1", "title": "again" },
                { "title": "no id" },
                "nonsense"
            ],
            "forms": [
                { "id": "a1", "sessionId": "s9", "inputKind": "question", "questions": [{ "question": "Which port?" }] },
                { "id": "f2", "inputKind": "question", "questions": [{ "question": "a" }, { "question": "b" }] },
                { "id": "f3", "inputKind": "input", "title": "Name it" }
            ],
            "sessions": { "s1": { "topic": "Fix the build" } }
        }));
        assert_eq!(
            said,
            json!({ "readable": true, "asks": [
                { "id": "a1", "kind": "approval", "title": "Allow Bash?", "about": "Fix the build", "folder": "/Users/you/web" },
                { "id": "a1", "kind": "question", "title": "Which port?", "about": "", "folder": "" },
                { "id": "f2", "kind": "question", "title": "2 questions for you", "about": "", "folder": "" },
                { "id": "f3", "kind": "form", "title": "Name it", "about": "", "folder": "" }
            ] })
        );
    }

    #[test]
    fn no_relay_is_nothing_waiting_and_a_file_it_cannot_read_is_not() {
        assert_eq!(asks(Ok(None))["readable"], true);
        for bad in [
            Err("not yours".to_string()),
            Ok(Some(b"{\"needs".to_vec())),
            Ok(Some(b"[]".to_vec())),
        ] {
            assert_eq!(asks(bad)["readable"], false);
        }
        assert_eq!(read(json!({}))["readable"], true);
    }

    #[test]
    fn long_lists_and_texts_are_cut() {
        let many: Vec<Value> = (0..200)
            .map(|n| json!({ "id": format!("a{n}"), "title": "é".repeat(5000) }))
            .collect();
        let said = read(json!({ "needsYou": many }));
        assert_eq!(said["asks"].as_array().unwrap().len(), MOST + 1);
        assert_eq!(said["asks"][MOST]["title"], "150 more waiting");
        assert!(said["asks"][0]["title"].as_str().unwrap().ends_with('…'));
        assert_eq!(
            said["asks"][0]["title"].as_str().unwrap().chars().count(),
            TEXT_MAX
        );
    }

    #[test]
    fn it_answers_line_by_line_until_the_phone_hangs_up() {
        let folder = std::env::temp_dir().join(format!("astrolabe-asks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let requests = "{\"id\":1,\"method\":\"asks\"}\n{\"id\":2,\"method\":\"approve\"}\nnonsense\n{\"id\":3,\"method\":\"asks\"}\n{\"id\":4";
        let mut out = Vec::new();
        let waits = std::cell::Cell::new(0);
        answer(
            requests.as_bytes(),
            &mut out,
            &folder.join("state.json"),
            || waits.set(waits.get() + 1),
        )
        .unwrap();
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0]["result"]["readable"], true);
        assert!(lines[1]["result"].is_null() && lines[1]["error"]["message"].is_string());
        assert!(lines[2]["error"]["message"].is_string());
        assert_eq!(lines[3]["id"], 3);
        assert_eq!(waits.get(), 5);
        // A line too long to be the phone's ends it.
        let mut out = Vec::new();
        answer(vec![b'a'; 10_000].as_slice(), &mut out, &folder, || {}).unwrap();
        assert!(out.is_empty());
    }
}
