//! An agent's question to the person: Claude Code's `AskUserQuestion`, which arrives as a
//! tool permission request. It waits in the approval queue like any harness request, but is
//! listed under `forms` with its choices, and is answered by `answer_form` with what the
//! person picked or typed instead of an allow.

use astrolabe_protocol::{
    ErrorCode, FormAnswers, FormOption, FormQuestion, QUESTIONS_MAX, QUESTION_OPTIONS_MAX,
    QUESTION_TEXT_MAX, answer_text,
};
use serde_json::{Map, Value};
use std::collections::HashSet;

/// Whether a question is listed as a form with its choices. Off until the app draws the
/// question card: without one, a form could not be answered, while the approval card this
/// falls back to can at least turn the question down.
pub const QUESTION_CARDS: bool = false;

/// What Claude is told when a question ends with no answer: skipped, timed out or drained.
pub const NO_ANSWER_MESSAGE: &str =
    "No answer was given. Use your best judgment, and say what you picked and why.";

/// The questions in a Claude `can_use_tool` request for `AskUserQuestion`. `None` for any
/// other frame, and for a question that could not be shown or answered whole (too long, too
/// many choices, a preview, or two that read the same): that one stays an ordinary approval.
pub fn claude_questions(frame: &Value) -> Option<Vec<FormQuestion>> {
    let request = frame.get("request")?;
    if request.get("subtype").and_then(Value::as_str) != Some("can_use_tool")
        || request.get("tool_name").and_then(Value::as_str) != Some("AskUserQuestion")
    {
        return None;
    }
    let questions = request
        .pointer("/input/questions")?
        .as_array()?
        .iter()
        .map(question)
        .collect::<Option<Vec<_>>>()?;
    let distinct = all_distinct(questions.iter().map(|q| q.question.as_str()));
    ((1..=QUESTIONS_MAX).contains(&questions.len()) && distinct).then_some(questions)
}

fn question(raw: &Value) -> Option<FormQuestion> {
    let options = raw
        .get("options")?
        .as_array()?
        .iter()
        .map(|o| {
            // A mockup or code to compare: the card has no place for it.
            if o.get("preview").is_some_and(|p| !p.is_null()) {
                return None;
            }
            Some(FormOption {
                label: text(o, "label").filter(|t| !t.trim().is_empty())?,
                description: optional(o, "description")?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let distinct = all_distinct(options.iter().map(|o| o.label.as_str()));
    ((1..=QUESTION_OPTIONS_MAX).contains(&options.len()) && distinct).then_some(FormQuestion {
        question: text(raw, "question").filter(|t| !t.trim().is_empty())?,
        header: optional(raw, "header")?,
        multi_select: raw.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
        options,
    })
}

/// The string at `key`, unless it is missing or too long to show.
fn text(raw: &Value, key: &str) -> Option<String> {
    let s = raw.get(key)?.as_str()?;
    (s.chars().count() <= QUESTION_TEXT_MAX).then(|| s.to_owned())
}

/// As [`text`], but empty when `key` is absent.
fn optional(raw: &Value, key: &str) -> Option<String> {
    match raw.get(key) {
        None | Some(Value::Null) => Some(String::new()),
        Some(_) => text(raw, key),
    }
}

fn all_distinct<'a>(mut items: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = HashSet::new();
    items.all(|i| seen.insert(i))
}

/// Why an answer was refused. The question stays pending.
#[derive(Debug, PartialEq, Eq)]
pub struct AnswerRefusal {
    pub code: ErrorCode,
    /// The part refused: `id` (not a question), `value`, `question`, `choices` or `text`.
    pub field: &'static str,
    pub message: String,
}

/// Claude's `answers` for `questions`: each question's own text and what was picked or typed,
/// several joined by `", "`. Every question must be answered, with the text the relay holds
/// and labels it listed: `state.json` is same-user writable, so the card may have shown
/// something else. With no `questions` the item is an approval, which no answer resolves.
pub fn claude_answers(
    questions: &[FormQuestion],
    value: &Value,
) -> Result<Map<String, Value>, AnswerRefusal> {
    let refuse = |code, field, message: String| AnswerRefusal { code, field, message };
    if questions.is_empty() {
        return Err(refuse(ErrorCode::StaleCard, "id", "it is an approval, not a question".into()));
    }
    let given: FormAnswers = serde_json::from_value(value.clone()).map_err(|e| {
        refuse(ErrorCode::VersionMismatch, "value", format!("not a question's answer: {e}"))
    })?;
    if given.answers.len() != questions.len() {
        let message = format!("{} answers for {} questions", given.answers.len(), questions.len());
        return Err(refuse(ErrorCode::StaleCard, "question", message));
    }
    let mut out = Map::new();
    for (n, (q, a)) in questions.iter().zip(&given.answers).enumerate() {
        let n = n + 1;
        if a.question != q.question {
            let message = format!("question {n} is not the one the relay holds");
            return Err(refuse(ErrorCode::StaleCard, "question", message));
        }
        let listed = |c: &String| q.options.iter().any(|o| &o.label == c);
        if !a.choices.iter().all(listed) || !all_distinct(a.choices.iter().map(String::as_str)) {
            let message = format!("question {n} was answered with a choice it does not list, or one twice");
            return Err(refuse(ErrorCode::StaleCard, "choices", message));
        }
        let typed = answer_text(a.text.as_deref())
            .map_err(|e| refuse(ErrorCode::BadReason, "text", format!("question {n}: {e}")))?;
        let mut said = a.choices.clone();
        said.extend(typed);
        if said.is_empty() || (said.len() > 1 && !q.multi_select) {
            let want = if q.multi_select { "at least one answer" } else { "exactly one answer" };
            return Err(refuse(ErrorCode::StaleCard, "choices", format!("question {n} takes {want}")));
        }
        out.insert(q.question.clone(), said.join(", ").into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame(questions: Value) -> Value {
        json!({ "type": "control_request", "request_id": "r-1", "request": {
            "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": { "questions": questions }
        }})
    }

    fn two() -> Vec<FormQuestion> {
        claude_questions(&frame(json!([
            { "question": "Which database?", "header": "Database", "multiSelect": false,
              "options": [{ "label": "SQLite", "description": "One file" }, { "label": "Postgres", "description": "A server" }] },
            { "question": "Which checks?", "header": "Checks", "multiSelect": true,
              "options": [{ "label": "Lint" }, { "label": "Tests", "description": "" }] },
        ])))
        .unwrap()
    }

    #[test]
    fn only_a_question_that_can_be_shown_whole_is_one() {
        let q = two();
        assert_eq!(q[0].options[1].description, "A server");
        assert!(q[1].multi_select && q[1].options[0].description.is_empty());

        let mut bash = frame(json!([]));
        bash["request"]["tool_name"] = "Bash".into();
        assert_eq!(claude_questions(&bash), None);
        let ask = |question: Value, labels: &[&str]| {
            let options: Vec<Value> = labels.iter().map(|l| json!({ "label": l })).collect();
            json!({ "question": question, "options": options })
        };
        let long = "x".repeat(QUESTION_TEXT_MAX + 1);
        for (why, bad) in [
            ("none", json!([])),
            ("no text", json!([ask(json!(" "), &["a", "b"])])),
            ("text of another type", json!([ask(json!(1), &["a", "b"])])),
            ("too long", json!([ask(json!(long), &["a", "b"])])),
            ("no choices", json!([ask(json!("q"), &[])])),
            ("a blank choice", json!([ask(json!("q"), &["a", ""])])),
            ("the same choice twice", json!([ask(json!("q"), &["a", "a"])])),
            ("too many choices", json!([ask(json!("q"), &["1", "2", "3", "4", "5", "6", "7", "8", "9"])])),
            ("the same question twice", json!([ask(json!("q"), &["a"]), ask(json!("q"), &["b"])])),
            ("a preview", json!([{ "question": "q", "options": [{ "label": "a", "preview": "+--+" }, { "label": "b" }] }])),
            ("not a list", json!("q")),
        ] {
            assert_eq!(claude_questions(&frame(bad)), None, "{why}");
        }
    }

    #[test]
    fn an_answer_names_each_question_and_only_listed_choices() {
        let q = two();
        let db = |v: Value| json!({ "answers": [v, { "question": "Which checks?", "choices": ["Lint"] }] });
        let answers = claude_answers(
            &q,
            &json!({ "answers": [
                { "question": "Which database?", "text": "  DuckDB " },
                { "question": "Which checks?", "choices": ["Tests", "Lint"], "text": "and types" },
            ]}),
        )
        .unwrap();
        assert_eq!(
            Value::Object(answers),
            json!({ "Which database?": "DuckDB", "Which checks?": "Tests, Lint, and types" })
        );
        assert!(claude_answers(&q, &db(json!({ "question": "Which database?", "choices": ["SQLite"] }))).is_ok());

        for (bad, code, field) in [
            (json!("yes"), ErrorCode::VersionMismatch, "value"),
            (json!({ "answers": [], "more": 1 }), ErrorCode::VersionMismatch, "value"),
            (json!({ "answers": [] }), ErrorCode::StaleCard, "question"),
            (db(json!({ "question": "Another?", "choices": ["SQLite"] })), ErrorCode::StaleCard, "question"),
            (db(json!({ "question": "Which database?", "choices": ["sqlite"] })), ErrorCode::StaleCard, "choices"),
            (db(json!({ "question": "Which database?", "choices": ["SQLite", "SQLite"] })), ErrorCode::StaleCard, "choices"),
            (db(json!({ "question": "Which database?", "choices": ["SQLite", "Postgres"] })), ErrorCode::StaleCard, "choices"),
            (db(json!({ "question": "Which database?", "choices": ["SQLite"], "text": "no" })), ErrorCode::StaleCard, "choices"),
            (db(json!({ "question": "Which database?", "text": " " })), ErrorCode::StaleCard, "choices"),
            (db(json!({ "question": "Which database?", "text": "a\u{202e}b" })), ErrorCode::BadReason, "text"),
        ] {
            let refused = claude_answers(&q, &bad).unwrap_err();
            assert_eq!((refused.code, refused.field), (code, field), "{bad}");
        }
    }
}
