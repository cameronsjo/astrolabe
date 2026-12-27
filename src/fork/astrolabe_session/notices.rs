//! FORK(astrolabe-session): What Claude Code's hooks and notices say, in words a person reads. No GPUI.

use serde_json::Value;

use super::protocol::HookRun;
use super::view::strip_invisible;

/// The most of one hook's words that is kept, in bytes: enough to read, and quick to lay out.
const WORDS_MAX: usize = 64 * 1024;

/// A hook that ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookNote {
    /// What it ran for, as Claude Code names it: `SessionStart:startup`, `PreToolUse:Bash`.
    pub ran_for: String,
    pub failed: bool,
    pub exit_code: Option<i64>,
    /// What it said, as Markdown; empty when it said nothing.
    pub text: String,
    /// A few words for what it said.
    pub title: String,
}

impl HookNote {
    pub fn new(ran_for: &str, output: Option<&str>, run: Option<HookRun>) -> Self {
        let run = run.unwrap_or_default();
        let (title, text) = readable(&cut(said(output.unwrap_or_default())));
        Self { ran_for: ran_for.to_owned(), failed: run.failed, exit_code: run.exit_code, text, title }
    }

    fn at_start(&self) -> bool {
        self.ran_for.starts_with("SessionStart")
    }

    /// A hook that ran for a step, went well and said nothing is not worth a line.
    pub fn worth_showing(&self) -> bool {
        self.failed || !self.text.is_empty() || self.at_start()
    }
}

/// "Session started · 6 hooks ran", and how many failed.
pub fn hooks_line(hooks: &[&HookNote]) -> (String, usize) {
    let Some(first) = hooks.first() else { return (String::new(), 0) };
    let count = if hooks.len() == 1 { "1 hook ran".to_owned() } else { format!("{} hooks ran", hooks.len()) };
    let (event, what) = first.ran_for.split_once(':').unwrap_or((&first.ran_for, ""));
    let lead = match (event, what) {
        ("SessionStart", "resume") => "Session resumed".to_owned(),
        ("SessionStart", "clear") => "Session cleared".to_owned(),
        ("SessionStart", "compact") => "Session summarized".to_owned(),
        ("SessionStart", _) => "Session started".to_owned(),
        (event, "") => event.to_owned(),
        (event, what) => format!("{event} {what}"),
    };
    (format!("{lead} · {count}"), hooks.iter().filter(|h| h.failed).count())
}

/// What a hook's output says: the text inside Claude Code's JSON envelope, or the output itself.
fn said(output: &str) -> String {
    let output = output.trim();
    let Ok(Value::Object(top)) = serde_json::from_str::<Value>(output) else { return output.to_owned() };
    let inner = top.get("hookSpecificOutput");
    let parts = [
        top.get("systemMessage"),
        top.get("stopReason"),
        top.get("reason"),
        inner.and_then(|i| i.get("permissionDecisionReason")),
        inner.and_then(|i| i.get("additionalContext")),
    ];
    let words: Vec<&str> = parts.into_iter().flatten().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect();
    // Without words, JSON that decides something, or has a field this doesn't know, shows whole.
    let quiet = |(key, value): (&String, &Value)| match key.as_str() {
        "suppressOutput" => true,
        "continue" => value != &Value::Bool(false),
        "systemMessage" | "stopReason" | "reason" => value.as_str().is_none_or(|s| s.trim().is_empty()),
        "hookSpecificOutput" => value.as_object().is_none_or(|o| o.keys().all(|k| ["hookEventName", "additionalContext"].contains(&k.as_str()))),
        _ => false,
    };
    if words.is_empty() && !top.iter().all(quiet) {
        let pretty = serde_json::to_string_pretty(&Value::Object(top)).unwrap_or_default();
        return format!("```json\n{pretty}\n```");
    }
    words.join("\n\n")
}

fn cut(mut text: String) -> String {
    if text.len() > WORDS_MAX {
        text.truncate(text.floor_char_boundary(WORDS_MAX));
        text.push_str("\n\n… (truncated)");
    }
    text
}

/// A name for the text, and the text with the tags around its parts turned into headings.
fn readable(text: &str) -> (String, String) {
    let mut out: Vec<String> = Vec::new();
    let mut title: Option<String> = None;
    let mut fence = false;
    for line in text.lines() {
        let bare = line.trim();
        if bare.starts_with("```") {
            fence = !fence;
        }
        if !fence {
            if let Some(name) = lone_tag(bare) {
                if name.starts_with('/') {
                    continue;
                }
                let words = tag_words(name);
                // The first tag names the whole, so it is not said again inside.
                if title.is_none() && out.iter().all(|l| l.trim().is_empty()) {
                    title = Some(words);
                } else {
                    out.push(format!("### {words}"));
                }
                continue;
            }
            if bare.starts_with("<!--") && bare.ends_with("-->") {
                continue;
            }
        }
        out.push(line.to_owned());
    }
    let body = out.join("\n").trim().to_owned();
    let title = title.unwrap_or_else(|| {
        let first = body.lines().map(|l| l.trim().trim_start_matches(['#', '*', '-', '>', '`', ' '])).find(|l| !l.is_empty());
        shorten(first.unwrap_or_default().trim_end_matches(['*', '`', ':']))
    });
    (strip_invisible(&title), body)
}

/// The name in a line that is only a tag: `using-cadence`, `/using-cadence`.
fn lone_tag(line: &str) -> Option<&str> {
    let inner = line.strip_prefix('<')?.strip_suffix('>')?;
    let name = inner.split_whitespace().next()?;
    let bare = name.strip_prefix('/').unwrap_or(name);
    let named = bare.starts_with(|c: char| c.is_ascii_alphabetic()) && bare.chars().all(|c| c.is_ascii_alphanumeric() || "-_:".contains(c));
    (named && !inner.contains(['<', '>'])).then_some(name)
}

/// "using-cadence" reads "Using cadence".
fn tag_words(name: &str) -> String {
    let words = name.replace(['-', '_'], " ");
    let mut chars = words.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn shorten(text: &str) -> String {
    let start: String = text.chars().take(70).collect();
    if start.len() < text.len() { start.trim_end().to_owned() + "…" } else { start }
}

/// Notices that tell a person nothing.
pub fn is_noise(subtype: &str) -> bool {
    subtype == "commands_changed"
}

/// A notice as a line of words, and what opens under it.
pub fn notice_words(subtype: &str, message: &str, detail: Option<&str>) -> (String, Option<String>) {
    let detail = detail.map(str::trim).filter(|d| !d.is_empty()).map(str::to_owned);
    let own = |words: &str| if message == subtype || message.is_empty() { words.to_owned() } else { message.to_owned() };
    let line = match subtype {
        "api_retry" => match message.strip_prefix("attempt ") {
            Some(n) => format!("Couldn\u{2019}t reach Claude. Trying again, attempt {n}."),
            None => own("Couldn\u{2019}t reach Claude. Trying again."),
        },
        "compact_boundary" | "compact" => "Earlier messages were summarized to free up space.".to_owned(),
        "auto_compaction_start" => "Summarizing earlier messages to free up space.".to_owned(),
        "turn_diff" => "What this turn changed".to_owned(),
        "rate_limit" => own("Claude\u{2019}s usage limit was reached."),
        "" => message.to_owned(),
        _ => own(&tag_words(subtype)),
    };
    (line, detail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_without_words_still_shows_and_long_words_are_cut() {
        let text = |output: &str| HookNote::new("PreToolUse:Bash", Some(output), None).text;
        for says in [r#"{"continue":false}"#, r#"{"decision":"block"}"#, r#"{"hookSpecificOutput":{"permissionDecision":"deny"}}"#] {
            assert!(text(says).starts_with("```json"), "{says}");
        }
        for quiet in ["{}", r#"{"continue":true,"suppressOutput":true}"#, r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse"}}"#] {
            assert_eq!(text(quiet), "", "{quiet}");
        }
        let long = text(&"é".repeat(WORDS_MAX));
        assert!(long.len() < WORDS_MAX + 40 && long.ends_with("(truncated)"));
    }

    fn note(out: &str) -> HookNote {
        HookNote::new("SessionStart:startup", Some(out), None)
    }

    #[test]
    fn a_hooks_json_reads_as_its_words() {
        let out = serde_json::json!({"hookSpecificOutput": {"hookEventName": "SessionStart",
            "additionalContext": "<using-cadence>\n**Route by the task.**\n\n</using-cadence>\n\n<structured-prompting>\n<!-- dprint-ignore -->\nTags \u{2014} data\n</structured-prompting>"}});
        let n = note(&out.to_string());
        assert_eq!(n.title, "Using cadence");
        assert_eq!(n.text, "**Route by the task.**\n\n\n### Structured prompting\nTags \u{2014} data");
    }

    #[test]
    fn plain_output_is_named_by_its_first_line() {
        assert_eq!(note("## Tone\n\nShort.").title, "Tone");
        assert_eq!(note(&"x".repeat(90)).title, "x".repeat(70) + "…");
        assert!(!note("a\u{202e}b").title.contains('\u{202e}'));
        assert_eq!(note(" \n").text, "");
        assert_eq!(note("{\"continue\":true}").text, "");
    }

    #[test]
    fn json_nobody_knows_is_still_shown() {
        assert_eq!(note("{\"port\":1}").text, "```json\n{\n  \"port\": 1\n}\n```");
    }

    #[test]
    fn code_keeps_its_tags() {
        assert_eq!(note("```\n<div>\n```").text, "```\n<div>\n```");
        assert_eq!(lone_tag("<a><b>"), None);
        assert_eq!(lone_tag("<5>"), None);
        assert_eq!(lone_tag("<a href=\"x\">"), Some("a"));
    }

    #[test]
    fn hooks_are_counted_and_failures_named() {
        let bad = HookNote::new("SessionStart:resume", Some("oops"), Some(HookRun { event: "SessionStart".into(), failed: true, exit_code: Some(1) }));
        let ok = HookNote::new("SessionStart:resume", None, None);
        assert_eq!(hooks_line(&[&ok, &bad]), ("Session resumed · 2 hooks ran".into(), 1));
        let tool = HookNote::new("PreToolUse:Bash", None, None);
        assert!(!tool.worth_showing() && ok.worth_showing());
        assert_eq!(hooks_line(&[&tool]).0, "PreToolUse Bash · 1 hook ran");
    }

    #[test]
    fn notices_read_as_sentences() {
        assert_eq!(notice_words("api_retry", "attempt 3", None).0, "Couldn’t reach Claude. Trying again, attempt 3.");
        assert_eq!(notice_words("api_retry", "api_retry", None).0, "Couldn’t reach Claude. Trying again.");
        assert_eq!(notice_words("error", "It broke.", Some(" ")), ("It broke.".into(), None));
        assert_eq!(notice_words("replay_reset", "replay_reset", None).0, "Replay reset");
    }
}
