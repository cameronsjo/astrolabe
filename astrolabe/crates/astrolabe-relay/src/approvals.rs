use astrolabe_protocol::{
    ApprovalKind, ApprovalOption, ApprovalScope, FORM_QUESTION, FormQuestion, HarnessKind,
    NeedsYouItem, PendingFormItem, SHOWN_V3, SHOWN_VERSIONS, ShownText, StateSnapshot,
};
use serde_json::{Map, Value, json};
use crate::questions::NO_ANSWER_MESSAGE;
use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Message Claude Code receives when the operator (or a fail-closed path) denies a tool call.
pub const CLAUDE_DENY_MESSAGE: &str = "Denied by the operator via Astrolabe";

/// Where an approval's answer goes: the harness child that asked, and the request id it used.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalBinding {
    pub session_id: String,
    pub harness: HarnessKind,
    /// Spawn generation of the child that asked, so a respawned child never gets an old answer.
    pub generation: u64,
    /// The id the harness put on the request (`request_id` for Claude, `id` for Pi/ACP/Codex).
    pub harness_request_id: String,
    pub kind: ApprovalKind,
    /// Claude's original tool `input`, echoed back as `updatedInput` on allow.
    pub tool_input: Option<Value>,
    /// The only option ids that resolve to allow; anything else is a deny.
    pub allow_option_ids: Vec<String>,
    /// For a Pi `select`: each option id and the choice text Pi gets back for it.
    pub select_values: Vec<(String, String)>,
    /// Original JSON-RPC request `id` (integer or string) for ACP and Codex App Server replies.
    pub rpc_id: Option<Value>,
    /// When the harness gives up on its dialog and drops late answers (Pi's `timeout`,
    /// counted from when the relay read the request). An operator answer must be written
    /// before it, or it is recorded undelivered. `None` when the harness never gives up.
    pub harness_deadline: Option<Instant>,
    /// What Claude asked, when the request is a question ([`crate::questions`]). It is then
    /// listed under `forms`, no option allows it, and only `answer_form` answers it.
    pub questions: Vec<FormQuestion>,
}

impl ApprovalBinding {
    pub fn new(
        session_id: &str,
        harness: HarnessKind,
        generation: u64,
        harness_request_id: &str,
        kind: ApprovalKind,
        options: &[ApprovalOption],
        tool_input: Option<Value>,
    ) -> Self {
        Self::with_rpc(
            session_id,
            harness,
            generation,
            harness_request_id,
            kind,
            options,
            tool_input,
            None,
            None,
        )
    }

    /// Creates a binding for JSON-RPC harnesses (ACP, Codex App Server), preserving the wire
    /// `rpc_id` and any harness-derived allow option list.
    #[allow(clippy::too_many_arguments)]
    pub fn with_rpc(
        session_id: &str,
        harness: HarnessKind,
        generation: u64,
        harness_request_id: &str,
        kind: ApprovalKind,
        options: &[ApprovalOption],
        tool_input: Option<Value>,
        rpc_id: Option<Value>,
        explicit_allow_ids: Option<Vec<String>>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            harness,
            generation,
            harness_request_id: harness_request_id.into(),
            kind,
            tool_input,
            allow_option_ids: explicit_allow_ids
                .unwrap_or_else(|| allow_option_ids_for(harness, kind, options)),
            select_values: if kind == ApprovalKind::PiSelect {
                options
                    .iter()
                    .map(|o| (o.id.clone(), o.label.clone()))
                    .collect()
            } else {
                Vec::new()
            },
            rpc_id,
            harness_deadline: None,
            questions: Vec::new(),
        }
    }

    pub fn is_question(&self) -> bool {
        !self.questions.is_empty()
    }

    /// Makes this the binding of a question: nothing but an answer resolves it as allow.
    pub fn ask(&mut self, questions: Vec<FormQuestion>) {
        self.allow_option_ids.clear();
        self.questions = questions;
    }

    /// How long an operator answer may wait for its write ack: the usual window, cut to
    /// whatever is left before the harness deadline.
    pub fn write_budget(&self, ack_window: Duration, now: Instant) -> Duration {
        match self.harness_deadline {
            Some(deadline) => ack_window.min(deadline.saturating_duration_since(now)),
            None => ack_window,
        }
    }
}

/// When a harness dialog read at `now` gives up, from its timeout in ms. `None` when it
/// never does, or when the timeout is too large to add to `now` (a harness-sent number).
pub fn harness_deadline(now: Instant, timeout_ms: Option<u64>) -> Option<Instant> {
    timeout_ms.and_then(|t| now.checked_add(Duration::from_millis(t)))
}

/// The option ids that mean allow for a request of this harness and kind. Kinds the
/// relay cannot answer as allow get an empty list, so every answer to them is a deny.
pub fn allow_option_ids_for(
    harness: HarnessKind,
    kind: ApprovalKind,
    options: &[ApprovalOption],
) -> Vec<String> {
    match (harness, kind) {
        (HarnessKind::ClaudeCode, ApprovalKind::Tool) => vec!["allow".into()],
        (HarnessKind::Codex, ApprovalKind::Tool) => vec!["allow".into()],
        (HarnessKind::Acp, ApprovalKind::Tool) => options
            .iter()
            .filter(|o| o.scope == Some(ApprovalScope::Once))
            .map(|o| o.id.clone())
            .collect(),
        (HarnessKind::Pi, ApprovalKind::PiConfirm) => vec!["confirm".into()],
        (HarnessKind::Pi, ApprovalKind::PiSelect) => options.iter().map(|o| o.id.clone()).collect(),
        _ => Vec::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    /// No decision: a hook item that expired, was drained at shutdown, or whose agent's own
    /// prompt was answered (the requester hung up), or a request Claude Code withdrew. The
    /// relay allowed nothing; what the agent did is the agent's prompt's business.
    None,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Allow => "allow",
            Decision::Deny => "deny",
            Decision::None => "none",
        }
    }
}

/// The allow rule for an item with no harness binding (egress and hook items): an option the
/// relay listed on `item`, other than `deny`.
pub fn unbound_option_allows(item: &NeedsYouItem, option_id: &str) -> bool {
    option_id != "deny" && item.options.iter().any(|o| o.id == option_id)
}

/// Builds the stdin line that answers `binding` with `option_id`. An option id outside
/// `allow_option_ids` (including `cancel`, `deny`, the empty string, or an unknown id)
/// produces the deny frame. Scope is always once: the relay grants nothing wider.
pub fn approval_response_frame(binding: &ApprovalBinding, option_id: &str) -> (String, Decision) {
    if !binding
        .allow_option_ids
        .iter()
        .any(|allowed| allowed == option_id)
    {
        return (deny_response_frame(binding), Decision::Deny);
    }
    let frame = match (binding.harness, binding.kind) {
        (HarnessKind::ClaudeCode, ApprovalKind::Tool) => {
            let mut response = json!({ "behavior": "allow" });
            if let Some(input) = &binding.tool_input {
                response["updatedInput"] = input.clone();
            }
            claude_control_response(&binding.harness_request_id, response)
        }
        (HarnessKind::Pi, ApprovalKind::PiConfirm) => json!({
            "type": "extension_ui_response",
            "id": binding.harness_request_id,
            "confirmed": true,
        }),
        (HarnessKind::Pi, ApprovalKind::PiSelect) => {
            // Pi wants the choice text back, not the relay-minted id.
            let Some((_, value)) = binding.select_values.iter().find(|(id, _)| id == option_id)
            else {
                return (deny_response_frame(binding), Decision::Deny);
            };
            json!({
                "type": "extension_ui_response",
                "id": binding.harness_request_id,
                "value": value,
            })
        }
        (HarnessKind::Codex, ApprovalKind::Tool) => {
            let rpc_id = binding
                .rpc_id
                .clone()
                .unwrap_or_else(|| Value::String(binding.harness_request_id.clone()));
            crate::codex_app::approval_accept_response(&rpc_id)
        }
        (HarnessKind::Acp, ApprovalKind::Tool) => {
            let rpc_id = binding
                .rpc_id
                .clone()
                .unwrap_or_else(|| Value::String(binding.harness_request_id.clone()));
            crate::acp::permission_allow_response(&rpc_id, option_id)
        }
        // allow_option_ids_for returns no allow ids for any other pair, so this is unreachable
        // through the guard above; answer it as a deny rather than trusting that.
        _ => return (deny_response_frame(binding), Decision::Deny),
    };
    (frame.to_string(), Decision::Allow)
}

/// Builds the stdin line that hands Claude the person's `answers` to its question
/// ([`crate::questions::claude_answers`]): its own input with `answers` added.
pub fn question_answer_frame(binding: &ApprovalBinding, answers: Map<String, Value>) -> String {
    let mut input = binding.tool_input.clone().unwrap_or_else(|| json!({}));
    input["answers"] = answers.into();
    claude_control_response(
        &binding.harness_request_id,
        json!({ "behavior": "allow", "updatedInput": input }),
    )
    .to_string()
}

/// The deny frame for `binding`: what timeout, child exit, and an operator Deny all write.
pub fn deny_response_frame(binding: &ApprovalBinding) -> String {
    deny_response_frame_with(binding, None)
}

/// The deny frame for `binding`, carrying the operator's `reason` (already checked by
/// `deny_reason`) where the harness takes text: Claude's deny `message`. Pi's, Codex's, and
/// ACP's answers carry no text, so there it is dropped ([`deny_reason_delivered`]).
pub fn deny_response_frame_with(binding: &ApprovalBinding, reason: Option<&str>) -> String {
    let frame = match (binding.harness, binding.kind) {
        (HarnessKind::ClaudeCode, _) => {
            let message = match reason {
                Some(r) if binding.is_question() => format!("The person did not answer. They said: {r}"),
                None if binding.is_question() => NO_ANSWER_MESSAGE.to_owned(),
                Some(r) => format!("{CLAUDE_DENY_MESSAGE}. The operator's reason: {r}"),
                None => CLAUDE_DENY_MESSAGE.to_owned(),
            };
            claude_control_response(
                &binding.harness_request_id,
                json!({ "behavior": "deny", "message": message }),
            )
        }
        (HarnessKind::Pi, ApprovalKind::PiConfirm) => json!({
            "type": "extension_ui_response",
            "id": binding.harness_request_id,
            "confirmed": false,
        }),
        (HarnessKind::Pi, _) => json!({
            "type": "extension_ui_response",
            "id": binding.harness_request_id,
            "cancelled": true,
        }),
        (HarnessKind::Codex, _) => {
            let rpc_id = binding
                .rpc_id
                .clone()
                .unwrap_or_else(|| Value::String(binding.harness_request_id.clone()));
            crate::codex_app::approval_decline_response(&rpc_id)
        }
        (HarnessKind::Acp, _) => {
            let rpc_id = binding
                .rpc_id
                .clone()
                .unwrap_or_else(|| Value::String(binding.harness_request_id.clone()));
            crate::acp::permission_cancel_response(&rpc_id)
        }
    };
    frame.to_string()
}

/// Whether a deny frame for `binding` carries a reason at all.
pub fn deny_reason_delivered(binding: &ApprovalBinding) -> bool {
    binding.harness == HarnessKind::ClaudeCode
}

pub(crate) fn claude_control_response(request_id: &str, response: Value) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": response,
        }
    })
}

/// Why an Approve's displayed text was refused. The item stays pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownRefusal {
    /// `shown_missing`, `shown_version` or `shown_mismatch` (the relay also refuses
    /// `session_in_terminal` and `deny_reason`, outside this check).
    pub reason: &'static str,
    /// `shown` when missing; otherwise the first mismatched field.
    pub field: &'static str,
}

/// Checks that the text the approver displayed is the relay's own record for `item`,
/// byte for byte: title, detail, the label of `option_id` among the item's options, the
/// session id, and the harness and kind as their serialized strings (what `state.json` shows).
/// `state.json` is writable by any same-user process, so a card the operator clicked may
/// have shown forged text on a real id; this is what catches it. An option id the item does
/// not list has no label to match and is refused as an `option_label` mismatch.
///
/// Contract v3 (`v: 3`) also compares `cwd` with the item's (`""` for none); a v3 text
/// without `cwd`, a v2 text with one, a v2 text for an item that has a `cwd` (every harness
/// approval), or any other `v` is refused (`shown_version`, field `v` or `cwd`) before
/// anything else is compared.
pub fn check_shown(
    item: &NeedsYouItem,
    option_id: &str,
    shown: Option<&ShownText>,
) -> Result<(), ShownRefusal> {
    let Some(shown) = shown else {
        return Err(ShownRefusal {
            reason: "shown_missing",
            field: "shown",
        });
    };
    let mismatch = |field| {
        Err(ShownRefusal {
            reason: "shown_mismatch",
            field,
        })
    };
    let version = |field| {
        Err(ShownRefusal {
            reason: "shown_version",
            field,
        })
    };
    match (shown.v, &shown.cwd) {
        // An item with a folder needs v3: a v2 Approve would vouch for a folder it never compared.
        (None, None) if item.cwd.is_some() => return version("v"),
        (None, None) => {}
        (None, Some(_)) => return version("cwd"),
        (Some(SHOWN_V3), Some(_)) => {}
        (Some(SHOWN_V3), None) => return version("cwd"),
        (Some(_), _) => return version("v"),
    }
    if shown.title != item.title {
        return mismatch("title");
    }
    if shown.detail != item.detail {
        return mismatch("detail");
    }
    match item.options.iter().find(|o| o.id == option_id) {
        Some(option) if option.label == shown.option_label => {}
        _ => return mismatch("option_label"),
    }
    if shown.session_id != item.session_id {
        return mismatch("session_id");
    }
    if !serializes_as(item.harness, &shown.harness) {
        return mismatch("harness");
    }
    if !serializes_as(item.kind, &shown.kind) {
        return mismatch("kind");
    }
    if let Some(cwd) = &shown.cwd
        && cwd != item.cwd.as_deref().unwrap_or_default()
    {
        return mismatch("cwd");
    }
    Ok(())
}

/// Whether `value` serializes to exactly the JSON string `shown`. A value that does not
/// serialize to a string never matches (fails closed).
fn serializes_as(value: impl serde::Serialize, shown: &str) -> bool {
    matches!(serde_json::to_value(value), Ok(Value::String(s)) if s == shown)
}

#[derive(Debug, Clone)]
pub struct PendingApproval {
    pub item: NeedsYouItem,
    pub created_at: Instant,
    pub awake_ttl: Duration,
    /// `None` for egress items, which are answered through their `egress.sock` waiter.
    pub binding: Option<ApprovalBinding>,
}

impl PendingApproval {
    /// Whether the relay answers `option_id` on this item as allow. Every answer path uses
    /// this rule ([`approval_response_frame`] through the binding, and the egress and hook
    /// responses through [`unbound_option_allows`]), and `state.json` publishes it per
    /// option as `allow`.
    pub fn option_allows(&self, option_id: &str) -> bool {
        match &self.binding {
            Some(b) => b.allow_option_ids.iter().any(|a| a == option_id),
            None => unbound_option_allows(&self.item, option_id),
        }
    }

    pub fn is_question(&self) -> bool {
        self.binding.as_ref().is_some_and(ApprovalBinding::is_question)
    }

    /// How an end with no operator choice (expiry, exit, hang-up, shutdown) is recorded:
    /// deny, except for a hook item, whose hook is answered "no decision".
    pub fn unchosen(&self) -> Decision {
        if self.item.hook.is_some() {
            Decision::None
        } else {
            Decision::Deny
        }
    }

    fn expired_at(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.created_at) >= self.awake_ttl
    }
}

/// A second request with the same `(session_id, harness_request_id)` as one still pending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicate {
    pub existing_id: String,
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Mints a relay-owned approval id: `<prefix>_<counter><random>`. The counter makes ids
/// unique within the process; the random part keeps them unpredictable across restarts.
pub fn mint_approval_id(prefix: &str) -> String {
    let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(counter);
    format!("{prefix}_{counter:x}{:016x}", hasher.finish())
}

/// Fail-closed approval queue using monotonic awake time (pauses across macOS sleep).
#[derive(Debug, Default)]
pub struct ApprovalQueue {
    pending: HashMap<String, PendingApproval>,
}

impl ApprovalQueue {
    /// Queues `item` under a newly minted id (prefix `apr` for harness approvals, `hk` for
    /// hook items, `eg` for egress) and returns that id. Refuses a second pending request
    /// with the same `(session_id, harness_request_id)` instead of replacing the first.
    pub fn enqueue(
        &mut self,
        mut item: NeedsYouItem,
        binding: Option<ApprovalBinding>,
        awake_ttl: Duration,
        now: Instant,
    ) -> Result<String, Duplicate> {
        if let Some(b) = &binding
            && let Some((existing_id, _)) = self.pending.iter().find(|(_, p)| {
                p.binding.as_ref().is_some_and(|pb| {
                    pb.session_id == b.session_id && pb.harness_request_id == b.harness_request_id
                })
            })
        {
            return Err(Duplicate {
                existing_id: existing_id.clone(),
            });
        }
        let prefix = if binding.is_some() {
            "apr"
        } else if item.hook.is_some() {
            "hk"
        } else {
            "eg"
        };
        let id = mint_approval_id(prefix);
        item.id = id.clone();
        self.pending.insert(
            id.clone(),
            PendingApproval {
                item,
                created_at: now,
                awake_ttl,
                binding,
            },
        );
        Ok(id)
    }

    /// The pending item `id`, without removing it.
    pub fn get(&self, id: &str) -> Option<&PendingApproval> {
        self.pending.get(id)
    }

    /// Removes and returns a pending, unexpired item before anything is written for it, so
    /// the same item can never be resolved twice. An expired item stays queued for the
    /// sweep, which denies it; an operator answer after expiry therefore writes nothing.
    pub fn claim(&mut self, id: &str, now: Instant) -> Option<PendingApproval> {
        if self.pending.get(id)?.expired_at(now) {
            return None;
        }
        self.pending.remove(id)
    }

    /// Removes and returns `id` whether or not it has expired. For an egress item whose
    /// answer can no longer be delivered (its requester hung up, its child ended, the relay
    /// is stopping): whoever removes it first records its one resolution.
    pub fn remove(&mut self, id: &str) -> Option<PendingApproval> {
        self.pending.remove(id)
    }

    /// True while any harness-bound item for `session_id` is still pending.
    pub fn has_pending_for(&self, session_id: &str) -> bool {
        self.pending.values().any(|p| {
            p.binding
                .as_ref()
                .is_some_and(|b| b.session_id == session_id)
        })
    }

    /// Removes every harness-bound item for `session_id`, whatever child generation asked.
    pub fn drain_session(&mut self, session_id: &str) -> Vec<PendingApproval> {
        self.drain_where(|b| b.session_id == session_id)
    }

    /// Removes the harness-bound items that one child generation of `session_id` asked for.
    pub fn drain_generation(&mut self, session_id: &str, generation: u64) -> Vec<PendingApproval> {
        self.drain_where(|b| b.session_id == session_id && b.generation == generation)
    }

    /// Removes the item that one child generation of `session_id` asked for as
    /// `harness_request_id`, expired or not: that child stopped waiting for it.
    pub fn withdraw(
        &mut self,
        session_id: &str,
        generation: u64,
        harness_request_id: &str,
    ) -> Option<PendingApproval> {
        self.drain_where(|b| {
            b.session_id == session_id
                && b.generation == generation
                && b.harness_request_id == harness_request_id
        })
        .pop()
    }

    /// Removes every egress item (relay shutdown), expired or not.
    pub fn drain_egress(&mut self) -> Vec<PendingApproval> {
        let ids: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, p)| p.binding.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        ids.iter()
            .filter_map(|id| self.pending.remove(id))
            .collect()
    }

    /// Removes every harness-bound item (relay shutdown).
    pub fn drain_all_bound(&mut self) -> Vec<PendingApproval> {
        self.drain_where(|_| true)
    }

    fn drain_where(&mut self, pred: impl Fn(&ApprovalBinding) -> bool) -> Vec<PendingApproval> {
        let mut out: Vec<PendingApproval> = self
            .pending
            .extract_if(|_, p| p.binding.as_ref().is_some_and(&pred))
            .map(|(_, p)| p)
            .collect();
        out.sort_by(|a, b| a.item.id.cmp(&b.item.id));
        out
    }

    /// Removes and returns every item whose monotonic awake TTL has elapsed. The caller
    /// writes the deny for each one (fail closed).
    pub fn sweep_expired(&mut self, now: Instant) -> Vec<PendingApproval> {
        let mut out: Vec<PendingApproval> = self
            .pending
            .extract_if(|_, p| p.expired_at(now))
            .map(|(_, p)| p)
            .collect();
        out.sort_by(|a, b| a.item.id.cmp(&b.item.id));
        out
    }

    /// Time until the earliest pending item expires, or `None` when nothing is pending.
    pub fn next_expiry(&self, now: Instant) -> Option<Duration> {
        self.pending
            .values()
            .map(|p| {
                p.awake_ttl
                    .saturating_sub(now.saturating_duration_since(p.created_at))
            })
            .min()
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn snapshot(&self, relay_pid: u32, port: u16, now: Instant) -> StateSnapshot {
        let remaining = |p: &PendingApproval| {
            let elapsed = now.saturating_duration_since(p.created_at);
            p.awake_ttl.saturating_sub(elapsed).as_millis() as u64
        };
        let mut forms: Vec<PendingFormItem> = self
            .pending
            .values()
            .filter_map(|p| {
                let asked = &p.binding.as_ref().filter(|b| b.is_question())?.questions;
                Some(PendingFormItem {
                    id: p.item.id.clone(),
                    space_id: p.item.space_id.clone(),
                    session_id: p.item.session_id.clone(),
                    title: p.item.title.clone(),
                    input_kind: FORM_QUESTION.into(),
                    questions: asked.clone(),
                    remaining_awake_ms: Some(remaining(p)),
                    cwd: p.item.cwd.clone(),
                    last_lines: p.item.last_lines.clone(),
                })
            })
            .collect();
        forms.sort_by(|a, b| a.id.cmp(&b.id));
        let mut needs_you: Vec<NeedsYouItem> = self
            .pending
            .values()
            .filter(|p| !p.is_question())
            .map(|p| {
                let mut item = p.item.clone();
                item.remaining_awake_ms = remaining(p);
                for option in &mut item.options {
                    option.allow = p.option_allows(&option.id);
                }
                item
            })
            .collect();
        needs_you.sort_by(|a, b| a.id.cmp(&b.id));

        StateSnapshot {
            version: 1,
            relay_pid,
            port,
            pending_count: needs_you.len(),
            needs_you,
            forms,
            sessions: BTreeMap::new(),
            shown_versions: SHOWN_VERSIONS.to_vec(),
            deny_reason: true,
            option_allow: true,
            acp_presets: None,
        }
    }
}

/// Atomically writes `state.json` with mode `0600` (write temp + rename).
pub fn write_state_atomic(path: &Path, snapshot: &StateSnapshot) -> std::io::Result<()> {
    write_state_bytes(path, &state_bytes(snapshot)?)
}

/// The bytes `state.json` holds for `snapshot`.
pub fn state_bytes(snapshot: &StateSnapshot) -> std::io::Result<Vec<u8>> {
    serde_json::to_vec_pretty(snapshot)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// Atomically writes already-serialized `state.json` bytes with mode `0600`.
pub fn write_state_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::writer::write_atomic(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(id: &str) -> ApprovalOption {
        ApprovalOption {
            allow: false,
            id: id.into(),
            label: id.into(),
            scope: None,
        }
    }

    fn labeled(id: &str, label: &str) -> ApprovalOption {
        ApprovalOption {
            allow: false,
            id: id.into(),
            label: label.into(),
            scope: None,
        }
    }

    fn sample_item() -> NeedsYouItem {
        NeedsYouItem {
            id: String::new(),
            space_id: "s1".into(),
            session_id: "ses_1".into(),
            session_attributed: true,
            claimed_session_id: None,
            harness: HarnessKind::Pi.into(),
            kind: ApprovalKind::PiConfirm,
            title: "Run bash".into(),
            detail: "rm -rf dist".into(),
            options: vec![opt("confirm"), opt("cancel")],
            remaining_awake_ms: 900_000,
            cwd: None,
            last_lines: Vec::new(),
            hook: None,
        }
    }

    fn claude_binding() -> ApprovalBinding {
        ApprovalBinding::new(
            "cc-1",
            HarnessKind::ClaudeCode,
            1,
            "req_42",
            ApprovalKind::Tool,
            &[opt("allow"), opt("deny")],
            Some(json!({ "command": "cargo test" })),
        )
    }

    #[test]
    fn write_budget_never_runs_past_the_harness_deadline() {
        let ack = Duration::from_secs(2);
        let now = Instant::now();
        let mut b = pi_confirm_binding();
        // No harness deadline: the full ack window.
        assert_eq!(b.write_budget(ack, now), ack);
        // Plenty left: still the full window.
        b.harness_deadline = Some(now + Duration::from_secs(30));
        assert_eq!(b.write_budget(ack, now), ack);
        // A short Pi timeout: only what is left before Pi gives up.
        b.harness_deadline = Some(now + Duration::from_millis(400));
        assert_eq!(b.write_budget(ack, now), Duration::from_millis(400));
        // Already past: nothing, so an allow frame is cancelled, never written.
        b.harness_deadline = Some(now);
        assert_eq!(
            b.write_budget(ack, now + Duration::from_millis(10)),
            Duration::ZERO
        );
    }

    #[test]
    fn a_huge_harness_timeout_never_panics() {
        let now = Instant::now();
        assert_eq!(harness_deadline(now, None), None);
        assert_eq!(
            harness_deadline(now, Some(400)),
            Some(now + Duration::from_millis(400))
        );
        // Whether `Instant` can hold now + u64::MAX ms depends on the platform (Linux and
        // macOS can). Overflow means no deadline; otherwise the deadline is far past any
        // write window. Either way it must not panic, and the budget stays the ack window.
        let huge = harness_deadline(now, Some(u64::MAX));
        if let Some(deadline) = huge {
            assert!(deadline > now + Duration::from_secs(365 * 24 * 3600));
        }
        let mut b = pi_confirm_binding();
        b.harness_deadline = huge;
        let ack = Duration::from_secs(2);
        assert_eq!(b.write_budget(ack, now), ack);
    }

    fn pi_confirm_binding() -> ApprovalBinding {
        ApprovalBinding::new(
            "pi-1",
            HarnessKind::Pi,
            1,
            "ui-1",
            ApprovalKind::PiConfirm,
            &[opt("confirm"), opt("cancel")],
            None,
        )
    }

    fn pi_select_binding() -> ApprovalBinding {
        ApprovalBinding::new(
            "pi-1",
            HarnessKind::Pi,
            1,
            "ui-2",
            ApprovalKind::PiSelect,
            &[
                labeled("opt-0", "alpha"),
                labeled("opt-1", "beta \u{2014} the second"),
            ],
            None,
        )
    }

    fn parse(line: &str) -> Value {
        serde_json::from_str(line).expect("frame is JSON")
    }

    /// `state.json`'s per-option `allow` is exactly the set each answer path resolves as
    /// allow, for every item the relay builds: every bound (harness, kind) pair, an egress
    /// ask and a hook item (old cameronsjo/astrolabe#16).
    #[test]
    fn published_allow_flags_match_what_each_answer_path_allows() {
        let mut q = ApprovalQueue::default();
        let now = Instant::now();
        let ttl = Duration::from_secs(60);
        let kinds = [
            ApprovalKind::Tool,
            ApprovalKind::PiConfirm,
            ApprovalKind::PiSelect,
            ApprovalKind::TerminalApproval,
            ApprovalKind::Egress,
            ApprovalKind::UrlOpen,
            ApprovalKind::Factory,
        ];
        let options = vec![
            opt("allow"),
            opt("deny"),
            opt("confirm"),
            opt("cancel"),
            opt("opt-0"),
        ];
        let mut bindings = Vec::new();
        for (n, harness) in [
            HarnessKind::ClaudeCode,
            HarnessKind::Pi,
            HarnessKind::Codex,
            HarnessKind::Acp,
        ]
        .into_iter()
        .enumerate()
        {
            for (k, kind) in kinds.into_iter().enumerate() {
                let mut item = sample_item();
                item.harness = harness.into();
                item.kind = kind;
                let mut item_options = options.clone();
                if harness == HarnessKind::Acp {
                    item_options.push(ApprovalOption {
                        allow: false,
                        id: "acp-once".into(),
                        label: "acp-once".into(),
                        scope: Some(ApprovalScope::Once),
                    });
                }
                item.options = item_options.clone();
                let b = ApprovalBinding::new(
                    "s",
                    harness,
                    1,
                    &format!("r{n}-{k}"),
                    kind,
                    &item_options,
                    None,
                );
                bindings.push(b.clone());
                q.enqueue(item, Some(b), ttl, now).unwrap();
            }
        }
        let egress = astrolabe_protocol::EgressRequest {
            req_id: "e1".into(),
            session_id: "pi-1".into(),
            space_id: "s1".into(),
            hostname: "example.com".into(),
            port: 443,
            process: "curl".into(),
            thread_child: false,
        };
        let (eg_item, _) = crate::egress::egress_request_to_needs_you(&egress, Some("pi-1"));
        q.enqueue(eg_item, None, ttl, now).unwrap();
        let hook_req: astrolabe_protocol::HookRequest = serde_json::from_value(json!({
            "reqId": "h1", "harness": "claude", "toolName": "Bash",
            "toolInput": {"command": "true"}, "cwd": "/w", "agentSessionId": "a1",
            "transcriptTail": []
        }))
        .unwrap();
        let requester = astrolabe_protocol::HookRequester {
            pid: 10,
            parent_pid: None,
            exe: None,
            parent_exe: None,
            agent_session_id: "a1".into(),
            agent_type: None,
            terminal_claim: None,
        };
        q.enqueue(
            crate::hook::hook_request_to_needs_you(&hook_req, requester),
            None,
            ttl,
            now,
        )
        .unwrap();

        let snap = q.snapshot(1, 1, now);
        assert!(snap.option_allow);
        let mut seen_allow = 0;
        for item in &snap.needs_you {
            let p = q.get(&item.id).unwrap();
            for o in &item.options {
                let answered = match (&p.binding, item.id.split('_').next()) {
                    (Some(b), _) => approval_response_frame(b, &o.id).1,
                    (None, Some("eg")) => {
                        crate::egress::egress_operator_response(&p.item, "e1", Some(&o.id)).1
                    }
                    (None, Some("hk")) => {
                        crate::hook::hook_operator_response(&p.item, "h1", "", Some(&o.id), None)
                            .1
                    }
                    other => panic!("unexpected item {other:?}"),
                };
                assert_eq!(
                    o.allow,
                    answered == Decision::Allow,
                    "{} {:?} {:?} option {}",
                    item.id,
                    item.harness,
                    item.kind,
                    o.id
                );
                seen_allow += usize::from(o.allow);
            }
        }
        // Not vacuous: some options allow and most do not (every unsupported pair denies).
        let total: usize = snap.needs_you.iter().map(|i| i.options.len()).sum();
        assert!(seen_allow > 0 && seen_allow < total, "{seen_allow} of {total}");
    }

    #[test]
    fn claude_allow_echoes_input_and_everything_else_denies() {
        let b = claude_binding();
        let (line, d) = approval_response_frame(&b, "allow");
        assert_eq!(d, Decision::Allow);
        let v = parse(&line);
        assert_eq!(v["type"], "control_response");
        assert_eq!(v["response"]["subtype"], "success");
        assert_eq!(v["response"]["request_id"], "req_42");
        assert_eq!(v["response"]["response"]["behavior"], "allow");
        assert_eq!(
            v["response"]["response"]["updatedInput"],
            json!({ "command": "cargo test" })
        );

        for other in ["deny", "cancel", "", "once", "session", "Allow", "allow "] {
            let (line, d) = approval_response_frame(&b, other);
            assert_eq!(d, Decision::Deny, "option {other:?}");
            let v = parse(&line);
            assert_eq!(v["response"]["request_id"], "req_42");
            assert_eq!(v["response"]["response"]["behavior"], "deny");
            assert_eq!(v["response"]["response"]["message"], CLAUDE_DENY_MESSAGE);
            assert!(v["response"]["response"].get("updatedInput").is_none());
        }
    }

    #[test]
    fn a_deny_reason_reaches_claude_only() {
        let b = claude_binding();
        let v = parse(&deny_response_frame_with(
            &b,
            Some("use the test db\nnot prod"),
        ));
        assert_eq!(v["response"]["response"]["behavior"], "deny");
        assert_eq!(
            v["response"]["response"]["message"],
            format!("{CLAUDE_DENY_MESSAGE}. The operator's reason: use the test db\nnot prod")
        );
        assert!(deny_reason_delivered(&b));
        assert_eq!(deny_response_frame_with(&b, None), deny_response_frame(&b));
        // Pi's answer carries no text: the frame is the plain deny, and it says so.
        let p = pi_confirm_binding();
        assert_eq!(
            deny_response_frame_with(&p, Some("why")),
            deny_response_frame(&p)
        );
        assert!(!deny_reason_delivered(&p));
    }

    #[test]
    fn pi_confirm_maps_only_confirm_to_true() {
        let b = pi_confirm_binding();
        let (line, d) = approval_response_frame(&b, "confirm");
        assert_eq!(d, Decision::Allow);
        assert_eq!(
            parse(&line),
            json!({ "type": "extension_ui_response", "id": "ui-1", "confirmed": true })
        );
        for other in ["cancel", "deny", "", "allow", "unknown"] {
            let (line, d) = approval_response_frame(&b, other);
            assert_eq!(d, Decision::Deny, "option {other:?}");
            assert_eq!(
                parse(&line),
                json!({ "type": "extension_ui_response", "id": "ui-1", "confirmed": false })
            );
        }
    }

    #[test]
    fn pi_select_answers_only_a_listed_option() {
        let b = pi_select_binding();
        // Pi gets the choice text back for the minted id the operator picked.
        let (line, d) = approval_response_frame(&b, "opt-1");
        assert_eq!(d, Decision::Allow);
        assert_eq!(
            parse(&line),
            json!({ "type": "extension_ui_response", "id": "ui-2", "value": "beta \u{2014} the second" })
        );
        // A choice's text is not an id: answering with it denies.
        for other in [
            "cancel",
            "deny",
            "",
            "gamma",
            "alpha",
            "beta \u{2014} the second",
            "opt-2",
            "opt-",
        ] {
            let (line, d) = approval_response_frame(&b, other);
            assert_eq!(d, Decision::Deny, "option {other:?}");
            assert_eq!(
                parse(&line),
                json!({ "type": "extension_ui_response", "id": "ui-2", "cancelled": true })
            );
        }
    }

    #[test]
    fn unanswerable_kinds_never_allow() {
        let b = ApprovalBinding::new(
            "pi-1",
            HarnessKind::Pi,
            1,
            "x",
            ApprovalKind::Egress,
            &[opt("once")],
            None,
        );
        assert!(b.allow_option_ids.is_empty());
        assert_eq!(approval_response_frame(&b, "once").1, Decision::Deny);
    }

    #[test]
    fn shown_v3_compares_cwd_and_versions_never_mix() {
        let mut item = sample_item();
        item.cwd = Some("/w/app".into());
        let option = item.options[0].clone();
        let v2 = ShownText {
            v: None,
            cwd: None,
            title: item.title.clone(),
            detail: item.detail.clone(),
            option_label: option.label.clone(),
            session_id: item.session_id.clone(),
            harness: serde_json::to_value(item.harness).unwrap().as_str().unwrap().into(),
            kind: serde_json::to_value(item.kind).unwrap().as_str().unwrap().into(),
        };
        let v3 = |cwd: &str| ShownText {
            v: Some(SHOWN_V3),
            cwd: Some(cwd.into()),
            ..v2.clone()
        };
        let refused = |reason, field| Err(ShownRefusal { reason, field });
        let check = |s: ShownText| check_shown(&item, &option.id, Some(&s));
        // An item with a folder needs v3: v2 is refused before any text.
        assert_eq!(check(v2.clone()), refused("shown_version", "v"));
        assert_eq!(check(v3("/w/app")), Ok(()));
        assert_eq!(check(v3("/w/other")), refused("shown_mismatch", "cwd"));
        assert_eq!(check(v3("/w/app/")), refused("shown_mismatch", "cwd"));
        assert_eq!(check(v3("")), refused("shown_mismatch", "cwd"));
        // The versions never mix, and an unknown one is refused before any text.
        let mut no_cwd = v3("/w/app");
        no_cwd.cwd = None;
        assert_eq!(check(no_cwd), refused("shown_version", "cwd"));
        let mut v2_cwd = v2.clone();
        v2_cwd.cwd = Some("/w/app".into());
        assert_eq!(check(v2_cwd), refused("shown_version", "cwd"));
        for v in [2, 4, 0] {
            let mut s = v3("/w/app");
            s.v = Some(v);
            s.title = "forged".into();
            assert_eq!(check(s), refused("shown_version", "v"), "v{v}");
        }
        // An item with no cwd (an egress ask) takes v2, or v3 with "" only.
        item.cwd = None;
        assert_eq!(check_shown(&item, &option.id, Some(&v2)), Ok(()));
        assert_eq!(check_shown(&item, &option.id, Some(&v3(""))), Ok(()));
        assert_eq!(
            check_shown(&item, &option.id, Some(&v3("/w/app"))),
            refused("shown_mismatch", "cwd")
        );
        // A field this relay does not know fails to parse: never silently dropped.
        let mut raw = serde_json::to_value(v3("/w/app")).unwrap();
        raw["terminal"] = "t3".into();
        assert!(serde_json::from_value::<ShownText>(raw).is_err());
    }

    #[test]
    fn shown_text_must_match_the_relay_record_byte_for_byte() {
        let mut item = sample_item();
        item.options = vec![
            ApprovalOption {
                allow: false,
                id: "confirm".into(),
                label: "Confirm".into(),
                scope: None,
            },
            ApprovalOption {
                allow: false,
                id: "cancel".into(),
                label: "Cancel".into(),
                scope: None,
            },
        ];
        let shown = |title: &str, detail: &str, label: &str| ShownText {
            v: None,
            cwd: None,
            title: title.into(),
            detail: detail.into(),
            option_label: label.into(),
            session_id: "ses_1".into(),
            harness: "pi".into(),
            kind: "pi_confirm".into(),
        };
        let with = |f: fn(&mut ShownText)| {
            let mut s = shown("Run bash", "rm -rf dist", "Confirm");
            f(&mut s);
            Some(s)
        };
        let ok = shown("Run bash", "rm -rf dist", "Confirm");
        let missing = Err(ShownRefusal {
            reason: "shown_missing",
            field: "shown",
        });
        let bad = |field| {
            Err(ShownRefusal {
                reason: "shown_mismatch",
                field,
            })
        };
        let rows: Vec<(&str, Option<ShownText>, Result<(), ShownRefusal>)> = vec![
            ("confirm", Some(ok.clone()), Ok(())),
            (
                "cancel",
                Some(shown("Run bash", "rm -rf dist", "Cancel")),
                Ok(()),
            ),
            ("confirm", None, missing),
            (
                "confirm",
                Some(shown("Run bash ", "rm -rf dist", "Confirm")),
                bad("title"),
            ),
            (
                "confirm",
                Some(shown("", "rm -rf dist", "Confirm")),
                bad("title"),
            ),
            (
                "confirm",
                Some(shown("Run bash", "ls", "Confirm")),
                bad("detail"),
            ),
            // a cleaned-up (whitespace-collapsed) detail is not the raw string
            (
                "confirm",
                Some(shown("Run bash", "rm  -rf dist", "Confirm")),
                bad("detail"),
            ),
            (
                "confirm",
                Some(shown("Run bash", "rm -rf dist", "Cancel")),
                bad("option_label"),
            ),
            (
                "confirm",
                Some(shown("Run bash", "rm -rf dist", "confirm")),
                bad("option_label"),
            ),
            // an option id the item does not list has no label to match
            (
                "allow",
                Some(shown("Run bash", "rm -rf dist", "Confirm")),
                bad("option_label"),
            ),
            ("", Some(ok.clone()), bad("option_label")),
            // the first mismatched field is the one reported
            ("confirm", Some(shown("x", "y", "z")), bad("title")),
            // a forged card can point at another session with matching text
            (
                "confirm",
                with(|s| s.session_id = "ses_2".into()),
                bad("session_id"),
            ),
            ("confirm", with(|s| s.session_id.clear()), bad("session_id")),
            (
                "confirm",
                with(|s| s.session_id = "ses_1 ".into()),
                bad("session_id"),
            ),
            // harness and kind compare as their serialized strings, not Rust names
            (
                "confirm",
                with(|s| s.harness = "claude-code".into()),
                bad("harness"),
            ),
            ("confirm", with(|s| s.harness = "Pi".into()), bad("harness")),
            ("confirm", with(|s| s.harness.clear()), bad("harness")),
            ("confirm", with(|s| s.kind = "tool".into()), bad("kind")),
            (
                "confirm",
                with(|s| s.kind = "PiConfirm".into()),
                bad("kind"),
            ),
            (
                "confirm",
                with(|s| s.kind = "pi-confirm".into()),
                bad("kind"),
            ),
            ("confirm", with(|s| s.kind.clear()), bad("kind")),
            // option_label is checked before the new fields
            (
                "confirm",
                Some(ShownText {
                    v: None,
                    cwd: None,
                    session_id: "ses_2".into(),
                    ..shown("Run bash", "rm -rf dist", "Cancel")
                }),
                bad("option_label"),
            ),
        ];
        for (option_id, s, want) in rows {
            assert_eq!(
                check_shown(&item, option_id, s.as_ref()),
                want,
                "option {option_id:?}, shown {s:?}"
            );
        }
    }

    #[test]
    fn enqueue_mints_ids_and_refuses_duplicate_harness_request() {
        let mut q = ApprovalQueue::default();
        let t0 = Instant::now();
        let id1 = q
            .enqueue(
                sample_item(),
                Some(pi_confirm_binding()),
                Duration::from_secs(10),
                t0,
            )
            .unwrap();
        assert!(id1.starts_with("apr_"), "{id1}");
        let dup = q.enqueue(
            sample_item(),
            Some(pi_confirm_binding()),
            Duration::from_secs(10),
            t0,
        );
        assert_eq!(
            dup,
            Err(Duplicate {
                existing_id: id1.clone()
            })
        );
        let eg = q
            .enqueue(sample_item(), None, Duration::from_secs(10), t0)
            .unwrap();
        assert!(eg.starts_with("eg_"), "{eg}");
        assert_ne!(id1, eg);
        assert_eq!(
            q.snapshot(1, 1, t0)
                .needs_you
                .iter()
                .filter(|i| i.id == id1)
                .count(),
            1
        );
    }

    #[test]
    fn claim_removes_once_and_refuses_expired() {
        let mut q = ApprovalQueue::default();
        let t0 = Instant::now();
        let id = q
            .enqueue(
                sample_item(),
                Some(pi_confirm_binding()),
                Duration::from_secs(10),
                t0,
            )
            .unwrap();
        assert!(q.claim(&id, t0 + Duration::from_secs(1)).is_some());
        assert!(q.claim(&id, t0 + Duration::from_secs(1)).is_none());

        let id2 = q
            .enqueue(
                sample_item(),
                Some(pi_confirm_binding()),
                Duration::from_secs(10),
                t0,
            )
            .unwrap();
        assert!(q.claim(&id2, t0 + Duration::from_secs(10)).is_none());
        let swept = q.sweep_expired(t0 + Duration::from_secs(10));
        assert_eq!(swept.len(), 1);
        assert_eq!(swept[0].item.id, id2);
    }

    #[test]
    fn fails_closed_on_awake_ttl_expiry() {
        let mut q = ApprovalQueue::default();
        let t0 = Instant::now();
        q.enqueue(
            sample_item(),
            Some(pi_confirm_binding()),
            Duration::from_secs(10),
            t0,
        )
        .unwrap();
        assert!(q.sweep_expired(t0 + Duration::from_secs(5)).is_empty());
        assert_eq!(
            q.next_expiry(t0 + Duration::from_secs(5)),
            Some(Duration::from_secs(5))
        );

        let expired = q.sweep_expired(t0 + Duration::from_secs(10));
        assert_eq!(expired.len(), 1);
        assert_eq!(
            q.snapshot(1, 48110, t0 + Duration::from_secs(10))
                .pending_count,
            0
        );
        assert_eq!(q.next_expiry(t0), None);
    }

    #[test]
    fn drains_by_session_and_generation_but_not_egress() {
        let mut q = ApprovalQueue::default();
        let t0 = Instant::now();
        let ttl = Duration::from_secs(10);
        let mut gen2 = pi_confirm_binding();
        gen2.generation = 2;
        gen2.harness_request_id = "ui-9".into();
        q.enqueue(sample_item(), Some(pi_confirm_binding()), ttl, t0)
            .unwrap();
        q.enqueue(sample_item(), Some(gen2), ttl, t0).unwrap();
        q.enqueue(sample_item(), None, ttl, t0).unwrap();

        assert_eq!(q.drain_generation("pi-1", 2).len(), 1);
        assert_eq!(q.drain_session("pi-1").len(), 1);
        assert_eq!(q.pending_count(), 1, "egress item stays queued");
        assert!(q.drain_all_bound().is_empty());
    }
}
