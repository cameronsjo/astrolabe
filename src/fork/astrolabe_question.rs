//! FORK(astrolabe): the question card. An agent that asks the person something (Claude Code's
//! `AskUserQuestion`) waits in the relay as a form with choices; this card shows it and sends back
//! what the person picked or typed.
//!
//! A mod draws it with the question's id and nothing else, as it does `approvalCard`:
//!
//! ```js
//! import { questionCard } from "herdr-native";
//! div().w_full().child(questionCard(form.id).child(openTheChat))
//! ```
//!
//! The Chat pane draws the same card in the conversation. What is picked, typed or on its way is kept
//! here by the question's id, so both places show one question in one state.
//!
//! One choice of one question is sent by the click, after [`UNDO`] in which Undo takes it back. A typed
//! answer, several choices, or several questions wait for Send. Skip tells the agent there is no answer.
//!
//! No host function, global or component method lets mod JavaScript pick, send or skip: only a press on
//! something Rust drew does, and the relay takes an answer from this app alone. The colors say it is
//! not a permission: Send is the text color, never the accent an Approve has.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{AnyElement, App, ElementId, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent, SharedString, Stateful, Subscription, Window, div, prelude::*, px};
use gpui_base::input::{InputEvent, Textarea, TextareaState};
use herdr_shell::{
    ArgumentDescriptor, ArgumentSchema, ComponentArgument, ComponentDescriptor, ComponentMaterializer, ComponentPayload, ComponentRegistry,
    ConstructorDescriptor, MaterializeRequest, RegistryError,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::astrolabe;
use super::astrolabe_card::{self as card, visible};
use super::tokens;

/// The constructor a mod imports from `herdr-native`.
pub const CONSTRUCTOR: &str = "questionCard";

/// The registered component's name.
pub const COMPONENT: &str = "AstrolabeQuestion";

/// How long a click can be taken back before it is sent.
pub const UNDO: Duration = Duration::from_secs(5);

/// `inputKind` of the forms this card draws.
pub const KIND: &str = "question";

/// The choice every question also has.
const OTHER: &str = "Something else";

/// Most characters of an answer on the "Sending" and "You answered" lines.
const SAID_CHARS: usize = 80;

/// Most questions remembered; past it the answered ones are let go.
const KEPT: usize = 200;

/// A question as the relay's `state.json` has it. All of its text is the agent's.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    pub id: String,
    #[serde(default)]
    pub questions: Vec<Question>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub question: String,
    #[serde(default)]
    pub multi_select: bool,
    pub options: Vec<Choice>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Choice {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// The questions `state.json` lists, by id. One this app can't read is kept with no questions, so its
/// card says so and can still be skipped. A form of another kind is left out.
pub fn forms(state: &Value) -> HashMap<String, Rc<Form>> {
    let listed = state.get("forms").and_then(Value::as_array).into_iter().flatten();
    listed
        .filter(|form| form.get("inputKind").and_then(Value::as_str) == Some(KIND))
        .filter_map(|form| {
            let id = form.get("id")?.as_str()?.to_owned();
            let form = Form::deserialize(form).unwrap_or_else(|_| Form { id: id.clone(), questions: Vec::new() });
            Some((id, Rc::new(form)))
        })
        .collect()
}

/// What the person has picked for one question.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Picked {
    /// Indexes into its options, in the order they are listed.
    choices: Vec<usize>,
    /// [`OTHER`] is picked.
    other: bool,
    typed: String,
}

impl Picked {
    fn typed(&self) -> Option<&str> {
        Some(self.typed.trim()).filter(|t| self.other && !t.is_empty())
    }

    /// Whether it can be sent: something is picked, and [`OTHER`] has its words.
    fn ready(&self) -> bool {
        if self.other { self.typed().is_some() } else { !self.choices.is_empty() }
    }
}

/// Where an answer is.
#[derive(Clone, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Open,
    /// Picked with one click, and sent at `at` unless Undo is pressed. `turn` names this wait, so a
    /// timer from one taken back sends nothing.
    Counting { at: Instant, turn: u64 },
    Sending { skip: bool, since: Instant },
    /// The relay handed it to the agent; the form only waits to leave `state.json`.
    Sent,
}

/// One question's state in this app.
#[derive(Clone, Debug, Default)]
struct Draft {
    picked: Vec<Picked>,
    stage: Stage,
    /// Why the last answer wasn't confirmed.
    error: Option<String>,
    /// What was sent, for the chat's line once the question is over.
    said: Option<Said>,
}

/// How a question ended here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    Answered(String),
    Skipped,
}

impl Draft {
    fn picked(&mut self, form: &Form) -> &mut Vec<Picked> {
        self.picked.resize_with(form.questions.len(), Picked::default);
        &mut self.picked
    }

    fn ready(&self, form: &Form) -> bool {
        self.picked.len() == form.questions.len() && self.picked.iter().all(Picked::ready)
    }

    /// Picks or lets go of option `ix` of question `q`; `ix` past the options is [`OTHER`].
    fn pick(&mut self, form: &Form, q: usize, ix: usize) {
        let Some(question) = form.questions.get(q) else { return };
        let other = ix >= question.options.len();
        let picked = &mut self.picked(form)[q];
        match (question.multi_select, other) {
            (true, true) => picked.other = !picked.other,
            (true, false) => match picked.choices.iter().position(|c| *c == ix) {
                Some(at) => drop(picked.choices.remove(at)),
                None => {
                    picked.choices.push(ix);
                    picked.choices.sort_unstable();
                }
            },
            // Its words stay, for coming back to it.
            (false, true) => (picked.other, picked.choices) = (true, Vec::new()),
            (false, false) => (picked.other, picked.choices) = (false, vec![ix]),
        }
    }

    /// The answers in words, one after another.
    fn words(&self, form: &Form) -> String {
        let one = |(question, picked): (&Question, &Picked)| {
            let labels = picked.choices.iter().filter_map(|ix| question.options.get(*ix)).map(|o| o.label.clone());
            labels.chain(picked.typed().map(str::to_owned)).collect::<Vec<_>>().join(", ")
        };
        form.questions.iter().zip(&self.picked).map(one).collect::<Vec<_>>().join(" · ")
    }

    /// The `answer_form` request: each question's raw text with the raw labels picked, which the relay
    /// compares with its own.
    fn line(&self, form: &Form) -> String {
        let answer = |(question, picked): (&Question, &Picked)| {
            let choices: Vec<&str> = picked.choices.iter().filter_map(|ix| question.options.get(*ix)).map(|o| o.label.as_str()).collect();
            let mut answer = json!({ "question": question.question });
            if !choices.is_empty() {
                answer["choices"] = json!(choices);
            }
            if let Some(typed) = picked.typed() {
                answer["text"] = json!(typed);
            }
            answer
        };
        let answers: Vec<Value> = form.questions.iter().zip(&self.picked).map(answer).collect();
        json!({ "op": "answer_form", "id": form.id, "value": { "answers": answers } }).to_string() + "\n"
    }
}

/// Whether a click on a choice answers by itself: one question that takes one choice.
fn one_click(form: &Form) -> bool {
    matches!(form.questions.as_slice(), [only] if !only.multi_select)
}

thread_local! {
    static DRAFTS: RefCell<HashMap<String, Draft>> = RefCell::default();
    static TURN: RefCell<u64> = const { RefCell::new(0) };
}

fn draft(id: &str) -> Draft {
    DRAFTS.with_borrow(|d| d.get(id).cloned().unwrap_or_default())
}

fn change<R>(id: &str, f: impl FnOnce(&mut Draft) -> R) -> R {
    DRAFTS.with_borrow_mut(|d| {
        if d.len() >= KEPT && !d.contains_key(id) {
            d.retain(|_, draft| draft.stage != Stage::Sent);
        }
        f(d.entry(id.to_owned()).or_default())
    })
}

/// How question `id` ended here, or `None` when it wasn't answered from this app. An answer on its way
/// counts: the relay's event that it is over can come before its reply to us.
pub fn said(id: &str) -> Option<Said> {
    DRAFTS.with_borrow(|d| d.get(id).and_then(|d| d.said.clone()))
}

/// What was typed for question `id` and never sent.
pub fn unsent(id: &str) -> Option<String> {
    let draft = draft(id);
    let typed: Vec<&str> = draft.picked.iter().filter_map(Picked::typed).collect();
    (draft.stage != Stage::Sent && !typed.is_empty()).then(|| typed.join("\n\n"))
}

/// A press on option `ix` of question `q`. One click answers a single question, after [`UNDO`].
fn press(form: &Rc<Form>, q: usize, ix: usize, window: &mut Window, cx: &mut App) {
    if draft(&form.id).stage != Stage::Open {
        return;
    }
    let listed = form.questions.get(q).is_some_and(|question| ix < question.options.len());
    change(&form.id, |d| {
        d.pick(form, q, ix);
        d.error = None;
    });
    if listed && one_click(form) {
        count_down(form, window, cx);
    }
    window.refresh();
}

/// Sends the answer when [`UNDO`] is over, and draws each second of it.
fn count_down(form: &Rc<Form>, window: &mut Window, cx: &mut App) {
    let turn = TURN.with_borrow_mut(|t| {
        *t += 1;
        *t
    });
    change(&form.id, |d| d.stage = Stage::Counting { at: Instant::now() + UNDO, turn });
    let form = form.clone();
    window
        .spawn(cx, async move |cx| {
            for left in (0..UNDO.as_secs()).rev() {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let waits = cx.update(|window, cx| {
                    let waits = matches!(draft(&form.id).stage, Stage::Counting { turn: t, .. } if t == turn);
                    if waits && left == 0 {
                        send(&form, window, cx);
                    }
                    window.refresh();
                    waits
                });
                match waits {
                    Ok(true) => {}
                    Ok(false) => return,
                    // Its window closed, so nothing is sent: the question is open again.
                    Err(_) => {
                        change(&form.id, |d| {
                            if matches!(d.stage, Stage::Counting { turn: t, .. } if t == turn) {
                                d.stage = Stage::Open;
                            }
                        });
                        cx.refresh();
                        return;
                    }
                }
            }
        })
        .detach();
}

fn undo(id: &str, window: &mut Window) {
    change(id, |d| {
        if matches!(d.stage, Stage::Counting { .. }) {
            d.stage = Stage::Open;
            // Words typed under "Something else" earlier are kept.
            d.picked.iter_mut().for_each(|p| p.choices.clear());
        }
    });
    window.refresh();
}

fn send(form: &Rc<Form>, window: &mut Window, cx: &mut App) {
    let draft = draft(&form.id);
    if matches!(draft.stage, Stage::Sending { .. } | Stage::Sent) || !draft.ready(form) {
        return;
    }
    deliver(&form.id, draft.line(form), Said::Answered(draft.words(form)), window, cx);
}

fn skip(id: &str, window: &mut Window, cx: &mut App) {
    if draft(id).stage != Stage::Open {
        return;
    }
    match astrolabe::deny_line(id, None) {
        Ok(line) => deliver(id, line, Said::Skipped, window, cx),
        Err(e) => change(id, |d| d.error = Some(e)),
    }
}

fn deliver(id: &str, line: String, said: Said, window: &mut Window, cx: &mut App) {
    change(id, |d| {
        d.stage = Stage::Sending { skip: said == Said::Skipped, since: Instant::now() };
        d.error = None;
        d.said = Some(said);
    });
    let key = id.to_owned();
    card::send(line, id.to_owned(), window, cx, move |result| {
        change(&key, |d| match result {
            Ok(_) => d.stage = Stage::Sent,
            Err(e) => (d.stage, d.said, d.error) = (Stage::Open, None, Some(e)),
        });
    });
    window.refresh();
}

/// `text` in one escaped line, cut to [`SAID_CHARS`].
pub fn short(text: &str) -> String {
    let line = visible(text, false);
    if line.chars().count() <= SAID_CHARS {
        return line;
    }
    let mut out: String = line.chars().take(SAID_CHARS - 1).collect();
    out.push('…');
    out
}

/// What one drawn card keeps: its keyboard focus and a box for each question's typed answer.
struct Boxes {
    focus: FocusHandle,
    typed: Vec<Entity<TextareaState>>,
    _heard: Vec<Subscription>,
}

impl Boxes {
    fn new(form: &Form, window: &mut Window, cx: &mut gpui::Context<Self>) -> Self {
        let was = draft(&form.id);
        let (mut typed, mut heard) = (Vec::new(), Vec::new());
        for q in 0..form.questions.len() {
            let text = was.picked.get(q).map(|p| p.typed.clone()).unwrap_or_default();
            let field = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(true).auto_grow(1, 6).placeholder("Your answer").default_value(text));
            let id = form.id.clone();
            heard.push(cx.subscribe(&field, move |_, field, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let words = field.read(cx).value().to_string();
                    change(&id, |d| {
                        if let Some(picked) = d.picked.get_mut(q) {
                            picked.typed = words;
                        }
                    });
                    cx.notify();
                }
            }));
            typed.push(field);
        }
        Self { focus: cx.focus_handle(), typed, _heard: heard }
    }
}

/// The card. `heading` draws the question itself over its choices, for a place that has no row
/// naming it; `after` goes behind Skip.
#[derive(IntoElement)]
pub struct QuestionCard {
    id: String,
    heading: bool,
    after: Vec<AnyElement>,
}

/// The card as the Chat pane draws it: a box of its own, with the question.
pub fn in_chat(id: &str) -> AnyElement {
    card::frame()
        .bg(gpui::transparent_black())
        .border_color(crate::settings::color("foreground"))
        .px(px(14.))
        .py(px(13.))
        .child(QuestionCard { id: id.to_owned(), heading: true, after: Vec::new() })
        .into_any_element()
}

impl RenderOnce for QuestionCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let quiet = |text: String| div().w_full().text_size(tokens::text::META).text_color(crate::settings::color("dim")).child(SharedString::from(text)).into_any_element();
        let form = match card::question_form(&self.id) {
            Ok(Some(form)) => form,
            Ok(None) => return quiet("This question is no longer waiting.".into()),
            Err(e) => return card::error_lines(&e).into_any_element(),
        };
        let boxes = window.use_keyed_state(ElementId::Name(format!("question-{}", form.id).into()), cx, |window, cx| Boxes::new(&form, window, cx));
        let draft = draft(&form.id);
        let (focus, fields) = boxes.read_with(cx, |boxes, _| (boxes.focus.clone(), boxes.typed.clone()));

        // What is typed in the other place shows here too.
        for (field, picked) in fields.iter().zip(&draft.picked) {
            if field.read(cx).value() != picked.typed.as_str() && !field.focus_handle(cx).is_focused(window) {
                field.update(cx, |field, cx| field.set_value(picked.typed.clone(), window, cx));
            }
        }

        let body = match draft.stage {
            Stage::Counting { at, .. } => counting(&form, &draft, at).into_any_element(),
            Stage::Sent => quiet(match &draft.said {
                Some(Said::Skipped) => "Skipped. The agent was told there is no answer.".into(),
                _ => format!("Sent “{}”", short(&draft.words(&form))),
            }),
            Stage::Open | Stage::Sending { .. } => asked(&form, &draft, self.heading, &fields, self.after).into_any_element(),
        };
        // The heading stays while an answer is on its way, so the card still says what it answers.
        let titled = self.heading && form.questions.len() == 1;
        let keys = form.clone();
        let here = focus.clone();
        let boxes = fields.clone();
        div()
            .id(ElementId::Name(format!("question-card-{}", form.id).into()))
            .track_focus(&focus.tab_stop(true))
            .w_full()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap(px(7.))
            // A letter picks only with the keyboard on the card itself, never in a box being typed in.
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if !here.is_focused(window) || event.keystroke.modifiers.modified() {
                    return;
                }
                if let Some((q, ix)) = letter(&event.keystroke.key).and_then(|ix| target(&keys, ix)) {
                    cx.stop_propagation();
                    press(&keys, q, ix, window, cx);
                    type_in(&keys, q, ix, boxes.get(q), window, cx);
                }
            })
            .when(titled, |el| el.child(title(&form.questions[0].question)))
            .child(body)
            .into_any_element()
    }
}

/// Gives [`OTHER`]'s box the keyboard once that is what was picked, so the next letter is typed and
/// picks nothing.
fn type_in(form: &Form, q: usize, ix: usize, field: Option<&Entity<TextareaState>>, window: &mut Window, cx: &mut App) {
    let other = form.questions.get(q).is_some_and(|question| ix == question.options.len());
    if let Some(field) = field.filter(|_| other && draft(&form.id).picked.get(q).is_some_and(|p| p.other)) {
        field.update(cx, |field, cx| field.focus(window, cx));
    }
}

/// `a` is the first choice.
fn letter(key: &str) -> Option<usize> {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_lowercase() => Some(c as usize - 'a' as usize),
        _ => None,
    }
}

/// The question a letter answers: the first one with nothing picked, else the last. `None` for a
/// letter past its choices.
fn target(form: &Form, ix: usize) -> Option<(usize, usize)> {
    if form.questions.is_empty() {
        return None;
    }
    let draft = draft(&form.id);
    let q = (0..form.questions.len()).find(|q| !draft.picked.get(*q).is_some_and(Picked::ready)).unwrap_or(form.questions.len() - 1);
    (ix <= form.questions[q].options.len()).then_some((q, ix))
}

fn title(question: &str) -> gpui::Div {
    div()
        .w_full()
        .text_size(tokens::text::BODY)
        .font_weight(FontWeight::MEDIUM)
        .text_color(crate::settings::color("foreground"))
        .child(SharedString::from(visible(question, true)))
}

/// "Sending “After 3 tries” in 4", with Undo.
fn counting(form: &Rc<Form>, draft: &Draft, at: Instant) -> gpui::Div {
    let left = at.saturating_duration_since(Instant::now()).as_secs_f32().ceil().max(1.) as u64;
    let id = form.id.clone();
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .text_size(tokens::text::BODY)
        .child(div().min_w(px(0.)).child(SharedString::from(format!("Sending “{}” in {left}", short(&draft.words(form))))))
        .child(button(format!("question-{id}-undo"), "Undo", false, true).on_click(move |_, window, _| undo(&id, window)))
}

/// The choices of every question, and Send and Skip under them.
fn asked(form: &Rc<Form>, draft: &Draft, heading: bool, fields: &[Entity<TextareaState>], after: Vec<AnyElement>) -> gpui::Div {
    let open = draft.stage == Stage::Open;
    let several = form.questions.len() > 1;
    let empty = Picked::default();
    let mut out = div().w_full().flex().flex_col().gap(px(7.));
    if form.questions.is_empty() {
        out = out.child(card::small("This app can't show this question. Skip it, or answer the agent in its chat.".into()));
    }
    for (q, question) in form.questions.iter().enumerate() {
        let picked = draft.picked.get(q).unwrap_or(&empty);
        if several {
            let count = card::small(format!("{} of {}", q + 1, form.questions.len()));
            out = out.child(div().w_full().when(q > 0, |el| el.pt(px(7.)).border_t_1().border_color(crate::settings::color("border"))).child(title(&question.question)).child(count));
        }
        let mark = if question.multi_select { Mark::Square } else if one_click(form) { Mark::None } else { Mark::Circle };
        let others = std::iter::once((OTHER, "Type your own answer", picked.other));
        let listed = question.options.iter().enumerate().map(|(ix, o)| (o.label.as_str(), o.description.as_str(), picked.choices.contains(&ix)));
        for (ix, (label, description, on)) in listed.chain(others).enumerate() {
            let row = choice(format!("question-{}-{q}-{ix}", form.id), label, description, ix, on, mark, open);
            let (form, field) = (form.clone(), fields.get(q).cloned());
            out = out.child(row.when(open, |row| {
                row.on_click(move |_, window, cx| {
                    press(&form, q, ix, window, cx);
                    type_in(&form, q, ix, field.as_ref(), window, cx);
                })
            }));
        }
        if let Some(field) = fields.get(q).filter(|_| picked.other) {
            out = out.child(
                div()
                    .w_full()
                    .px(px(11.))
                    .py(px(8.))
                    .rounded(tokens::radius::CONTROL)
                    .border_1()
                    .border_color(crate::settings::color("border"))
                    .bg(crate::settings::color("background"))
                    .text_size(tokens::text::BODY)
                    .child(Textarea::new(field)),
            );
        }
    }
    let sending = match draft.stage {
        // Quick answers never flash a word (`docs/fork/interactions.md`).
        Stage::Sending { skip, since } if since.elapsed() >= Duration::from_millis(300) => Some(if skip { "Skipping" } else { "Sending" }),
        _ => None,
    };
    let needs_send = !form.questions.is_empty() && !one_click(form) || draft.picked.iter().any(|p| p.other);
    let ready = open && draft.ready(form);
    let (sent, skipped) = (form.clone(), form.id.clone());
    out.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .when(needs_send, |el| {
                let send_button = button(format!("question-{}-send", form.id), "Send", true, ready);
                el.child(send_button.when(ready, |b| b.on_click(move |_, window, cx| send(&sent, window, cx))))
            })
            .child(button(format!("question-{}-skip", form.id), "Skip", false, open).when(open, |b| b.on_click(move |_, window, cx| skip(&skipped, window, cx))))
            .children(after)
            .when_some(sending, |el, word| el.child(card::working(word))),
    )
    .when_some(draft.error.as_ref(), |el, e| el.child(card::error_lines(&format!("Your answer wasn't confirmed. {e}"))))
    // `heading` names a single question; several name themselves above.
    .when(heading, |el| el.pt(px(2.)))
}

/// What stands before a choice: nothing when a click answers, else what says it can be picked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    None,
    Circle,
    Square,
}

/// One choice: its label, its letter at the end, and what it means under them.
fn choice(id: String, label: &str, description: &str, ix: usize, on: bool, mark: Mark, open: bool) -> Stateful<gpui::Div> {
    let ink = crate::settings::color("foreground");
    let dim = crate::settings::color("dim");
    let spot = (mark != Mark::None).then(|| {
        let round = if mark == Mark::Circle { tokens::radius::PILL } else { tokens::radius::MARK };
        let inner = div().size(px(6.)).rounded(round).bg(ink);
        div()
            .flex_none()
            .mt(px(2.))
            .size(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(round)
            .border_1()
            .border_color(if on { ink } else { dim })
            .when(on, |el| el.child(inner))
    });
    let letter = char::from(b'A' + u8::try_from(ix).unwrap_or(25).min(25));
    let name = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || name)
        .w_full()
        .min_w(px(0.))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.))
        .px(px(12.))
        .py(px(9.))
        .rounded(tokens::radius::CARD)
        .border_1()
        .border_color(if on { ink } else { crate::settings::color("border") })
        .bg(crate::settings::color(if on { "selected" } else { "raised" }))
        .when(open, |el| el.cursor_pointer().hover(|s| s.border_color(dim)))
        .when(!open, |el| el.opacity(0.45))
        .children(spot)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(div().text_size(tokens::text::BODY).font_weight(FontWeight::MEDIUM).text_color(ink).child(SharedString::from(visible(label, false))))
                .when(!description.trim().is_empty(), |el| el.child(card::small(visible(description, true)))),
        )
        .child(div().flex_none().text_size(tokens::text::META).text_color(dim).child(SharedString::from(letter.to_string())))
}

/// Send (`main`) is filled with the text color; the others are outlined.
fn button(id: String, label: &'static str, main: bool, enabled: bool) -> Stateful<gpui::Div> {
    let name = id.clone();
    card::button_frame(id, false, enabled)
        .debug_selector(move || name)
        .when(main, |b| b.bg(crate::settings::color("foreground")).border_color(crate::settings::color("foreground")).text_color(crate::settings::color("background")))
        .h(px(28.))
        .px(px(12.))
        .child(label)
}

/// Registers `questionCard(id)` in `herdr-native`'s catalog (`src/browser/element.rs`).
pub fn register(registry: &mut ComponentRegistry) -> Result<(), RegistryError> {
    registry.register(
        ComponentDescriptor::new(COMPONENT, Arc::new(Materializer))
            .with_constructors(vec![ConstructorDescriptor::new(CONSTRUCTOR, vec![ArgumentDescriptor::new("id", ArgumentSchema::String)], payload)])
            .with_methods(Vec::new())
            .with_documentation(
                "The choices of a question an Astrolabe agent asked, drawn by Herdr: `questionCard(id)` with the relay's form id. \
                 The person picks or types an answer in it, or skips it. Draw the question's own words above it. \
                 The id is the only input; the card ignores styles, puts its children after Skip, and no API answers on a mod's behalf.",
            ),
    )?;
    Ok(())
}

/// The question a card names.
struct Named {
    id: String,
}

fn payload(args: &[ComponentArgument]) -> Result<ComponentPayload, String> {
    match args {
        [ComponentArgument::String(id)] => Ok(ComponentPayload::new(Named { id: id.clone() })),
        _ => Err("questionCard(id): id is the question's id, a string".into()),
    }
}

struct Materializer;

impl ComponentMaterializer for Materializer {
    fn materialize(&self, mut request: MaterializeRequest<'_>) -> anyhow::Result<AnyElement> {
        let id = request.payload().downcast_ref::<Named>().map(|n| n.id.clone()).ok_or_else(|| anyhow::anyhow!("questionCard: no id"))?;
        let _ = request.take_style();
        let after = request.take_children()?;
        Ok(QuestionCard { id, heading: false, after }.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fork::astrolabe_card::{SENT, TEST_STATE};
    use gpui::{Modifiers, TestAppContext, VisualTestContext, point};

    fn form(questions: Value) -> Rc<Form> {
        let state = json!({ "needsYou": [], "forms": [{ "id": "apr_1", "sessionId": "cc-1", "title": "t", "inputKind": "question", "questions": questions }] });
        TEST_STATE.set(Some(state.to_string()));
        SENT.take();
        DRAFTS.take();
        forms(&state)["apr_1"].clone()
    }

    fn one() -> Value {
        json!([{ "question": "When should the retry give up?", "header": "Retry", "multiSelect": false,
            "options": [{ "label": "After 3 tries", "description": "About 7 seconds" }, { "label": "Never" }] }])
    }

    fn two() -> Value {
        json!([
            { "question": "Where?", "options": [{ "label": "A file" }, { "label": "The terminal" }] },
            { "question": "Which checks?", "multiSelect": true, "options": [{ "label": "Lint" }, { "label": "Tests" }, { "label": "Types" }] },
        ])
    }

    fn sent() -> Vec<Value> {
        SENT.with_borrow(|s| s.iter().map(|l| serde_json::from_str(l).unwrap()).collect())
    }

    #[test]
    fn only_a_question_is_a_form_this_card_draws() {
        let state: Value = serde_json::from_str(include_str!("../../astrolabe/tests/fixtures/state-sessions.json")).unwrap();
        let listed = forms(&state);
        assert_eq!(listed.keys().collect::<Vec<_>>(), ["apr_3c4d5e6f7a8b"], "a text form is not one");
        let asked = &listed["apr_3c4d5e6f7a8b"].questions[0];
        assert_eq!((asked.question.as_str(), asked.multi_select, asked.options.len()), ("Where should the notes live?", false, 2));
        assert!(forms(&json!({})).is_empty());
        let odd = forms(&json!({ "forms": [{ "id": "x", "inputKind": "question", "questions": [{ "ask": 1 }] }, { "inputKind": "question", "questions": one() }, 3] }));
        assert_eq!(odd.keys().collect::<Vec<_>>(), ["x"], "one with no id can't be named");
        assert!(odd["x"].questions.is_empty() && target(&odd["x"], 0).is_none());
    }

    #[test]
    fn what_is_picked_becomes_the_relays_answer() {
        let form = form(two());
        let mut draft = Draft::default();
        assert!(!draft.ready(&form));
        draft.pick(&form, 0, 0);
        draft.pick(&form, 0, 1);
        assert!(!draft.ready(&form), "every question needs an answer");
        for ix in [2, 0, 1, 1, 3] {
            draft.pick(&form, 1, ix);
        }
        assert!(!draft.ready(&form), "something else has no words yet");
        draft.picked[1].typed = "  Spelling ".into();
        assert!(draft.ready(&form));
        assert_eq!(draft.words(&form), "The terminal · Lint, Types, Spelling");
        let line = draft.line(&form);
        assert!(line.ends_with('\n'));
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap(),
            json!({ "op": "answer_form", "id": "apr_1", "value": { "answers": [
                { "question": "Where?", "choices": ["The terminal"] },
                { "question": "Which checks?", "choices": ["Lint", "Types"], "text": "Spelling" },
            ] } })
        );
        // A typed answer replaces a choice, and a choice leaves its words out.
        draft.pick(&form, 0, 2);
        draft.picked[0].typed = "A database".into();
        assert_eq!(draft.words(&form), "A database · Lint, Types, Spelling");
        draft.pick(&form, 0, 0);
        assert_eq!(draft.words(&form), "A file · Lint, Types, Spelling");
    }

    #[test]
    fn a_letter_answers_the_first_open_question() {
        assert_eq!((letter("a"), letter("d"), letter("enter"), letter("1")), (Some(0), Some(3), None, None));
        let form = form(two());
        assert_eq!((target(&form, 2), target(&form, 3)), (Some((0, 2)), None), "the last one is something else");
        change("apr_1", |d| d.pick(&form, 0, 0));
        assert_eq!(target(&form, 3), Some((1, 3)));
    }

    struct Shown;
    impl gpui::Render for Shown {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().size_full().child(in_chat("apr_1"))
        }
    }

    fn open(cx: &mut TestAppContext) -> &mut VisualTestContext {
        cx.update(gpui_base::init);
        let (_, cx) = cx.add_window_view(|_, _| Shown);
        cx.run_until_parked();
        cx
    }

    fn click(cx: &mut VisualTestContext, id: &'static str) {
        let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is not drawn")).center();
        cx.simulate_click(point(at.x, at.y), Modifiers::default());
        cx.run_until_parked();
    }

    fn seconds(cx: &mut VisualTestContext, n: u64) {
        for _ in 0..n {
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn one_click_sends_after_five_seconds_unless_undone(cx: &mut TestAppContext) {
        form(one());
        let cx = open(cx);
        click(cx, "question-apr_1-0-0");
        seconds(cx, 4);
        assert!(sent().is_empty());
        click(cx, "question-apr_1-undo");
        seconds(cx, 6);
        assert!(sent().is_empty(), "taken back");

        // The timer of the one taken back doesn't send the next one early.
        click(cx, "question-apr_1-0-0");
        seconds(cx, 3);
        click(cx, "question-apr_1-undo");
        click(cx, "question-apr_1-0-1");
        seconds(cx, 4);
        assert!(sent().is_empty());
        seconds(cx, 1);
        let answers = json!([{ "question": "When should the retry give up?", "choices": ["Never"] }]);
        assert_eq!(sent(), [json!({ "op": "answer_form", "id": "apr_1", "value": { "answers": answers } })]);
        seconds(cx, 6);
        assert_eq!(sent().len(), 1, "sent once");
    }

    #[gpui::test]
    fn a_typed_answer_and_several_questions_wait_for_send(cx: &mut TestAppContext) {
        form(one());
        let shown = open(cx);
        click(shown, "question-apr_1-0-2");
        shown.simulate_input("after an hour");
        shown.run_until_parked();
        seconds(shown, 6);
        assert!(sent().is_empty());
        assert_eq!(unsent("apr_1").as_deref(), Some("after an hour"));
        // Words typed where the question is also drawn show in this box.
        shown.update(|window, cx| window.blur(cx));
        change("apr_1", |d| d.picked[0].typed = "after two hours".into());
        shown.update(|window, _| window.refresh());
        shown.run_until_parked();
        click(shown, "question-apr_1-0-2");
        shown.simulate_input("!");
        shown.run_until_parked();
        let typed = unsent("apr_1").unwrap();
        assert!(typed.contains("after two hours") && typed.contains('!'), "{typed}");
        change("apr_1", |d| d.picked[0].typed = "after an hour".into());
        click(shown, "question-apr_1-send");
        assert_eq!(sent()[0]["value"]["answers"][0]["text"], "after an hour");
    }

    #[gpui::test]
    fn a_letter_for_something_else_starts_typing_it(cx: &mut TestAppContext) {
        form(one());
        let cx = open(cx);
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("c");
        cx.simulate_input("always");
        cx.run_until_parked();
        seconds(cx, 6);
        assert!(sent().is_empty(), "the letters picked nothing");
        assert_eq!(unsent("apr_1").as_deref(), Some("always"));
    }

    #[gpui::test]
    fn a_question_this_app_cannot_read_can_still_be_skipped(cx: &mut TestAppContext) {
        let state = json!({ "needsYou": [], "forms": [{ "id": "apr_1", "inputKind": "question", "questions": [{ "ask": 1 }] }] });
        TEST_STATE.set(Some(state.to_string()));
        SENT.take();
        DRAFTS.take();
        let cx = open(cx);
        assert!(cx.debug_bounds("question-apr_1-send").is_none());
        click(cx, "question-apr_1-skip");
        assert_eq!(sent(), [json!({ "op": "deny", "id": "apr_1" })]);
    }

    #[gpui::test]
    fn skip_turns_the_question_down_at_once(cx: &mut TestAppContext) {
        form(two());
        let cx = open(cx);
        click(cx, "question-apr_1-0-1");
        seconds(cx, 6);
        assert!(sent().is_empty(), "several questions never go by a click");
        click(cx, "question-apr_1-skip");
        assert_eq!(sent(), [json!({ "op": "deny", "id": "apr_1" })]);
    }
}
