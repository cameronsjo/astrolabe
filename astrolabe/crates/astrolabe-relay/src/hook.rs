//! `hook.sock`: an agent's `PermissionRequest` hook (`astrolabe-hook`) asks here, and the
//! operator answers the item from the app like any other. The socket takes requests only.
//!
//! What the CAM-2611 P0 probe found (Claude Code 2.1.337), which this module relies on:
//! - The agent's own prompt shows at once, beside the held hook. Whichever is answered first
//!   wins; an answer in the pane kills the hook, and the relay sees the requester go.
//! - A hook that times out or is killed is "no decision". So the relay never denies on its
//!   own: expiry, refusal and shutdown all answer [`HOOK_NONE`], and the pane prompt stays.
//! - The deny message reaches the model, so a Deny's reason goes back with it.

use crate::approvals::Decision;
use astrolabe_protocol::{
    ApprovalHarness, ApprovalKind, ApprovalOption, ApprovalScope, HOOK_ALLOW, HOOK_DENY, HOOK_NONE,
    HookHarness, HookRequest, HookRequester, HookResponse, NeedsYouItem, UNATTRIBUTED_SESSION_ID,
    hook_tools, last_lines, tool_input_sha256,
};
use std::time::Duration;

/// How long a hook item waits, in awake time. It must stay below `astrolabe-hook`'s own
/// deadline (590 s), which stays below the hook `timeout` in the agent's settings (600 s),
/// so the relay's answer reaches a hook that is still listening.
pub const HOOK_AWAKE_TTL: Duration = Duration::from_secs(580);

/// Most hook items pending at once. One more is answered [`HOOK_NONE`] unqueued.
pub const HOOK_PENDING_MAX: usize = 32;

/// How long `hook.sock` waits for the request line after accept.
pub const HOOK_REQUEST_DEADLINE: Duration = Duration::from_secs(5);

/// The tools v1 gates ([`HOOK_TOOLS`] for Claude, [`HOOK_TOOLS_CODEX`] for Codex). Any other
/// tool gets [`HOOK_NONE`], which leaves the agent's own prompt as the only one.
pub use astrolabe_protocol::{HOOK_TOOLS, HOOK_TOOLS_CODEX};

/// Longest `reqId`, `cwd`, `agentSessionId`, `agentType` or `terminalClaim` a hook request
/// may carry. Longer is refused. (`toolName` must be one of the harness's gated tools.)
pub const HOOK_FIELD_MAX: usize = 4096;

/// Longest `toolInput`, as compact JSON, that is queued: the detail herdr-app draws in full
/// (its `DETAIL_MAX`). A longer one is refused, which leaves the agent's own prompt.
pub const HOOK_DETAIL_MAX: usize = 64 * 1024;

/// Why a hook request is not queued; logged, and answered [`HOOK_NONE`].
pub fn refuse_reason(req: &HookRequest) -> Option<&'static str> {
    if !hook_tools(req.harness).contains(&req.tool_name.as_str()) {
        return Some("tool_not_gated");
    }
    let long = [
        Some(req.req_id.as_str()),
        Some(req.cwd.as_str()),
        Some(req.agent_session_id.as_str()),
        req.agent_type.as_deref(),
        req.terminal_claim.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|f| f.len() > HOOK_FIELD_MAX);
    if long {
        return Some("field_too_long");
    }
    if req.cwd.is_empty() {
        return Some("no_cwd");
    }
    if req.tool_input.to_string().len() > HOOK_DETAIL_MAX {
        return Some("input_too_long");
    }
    None
}

/// The item for a hook request, in the same shape as a relay Claude Code session's tool
/// approval (title, the input as JSON for the detail, allow once or deny), plus the folder,
/// the agent's last lines, and who asked. `harness` names the agent the hook ran for
/// (`claude-code` or `codex`). The id is minted by the queue.
pub fn hook_request_to_needs_you(req: &HookRequest, requester: HookRequester) -> NeedsYouItem {
    let harness = match req.harness {
        HookHarness::Claude => ApprovalHarness::ClaudeCode,
        HookHarness::Codex => ApprovalHarness::Codex,
    };
    NeedsYouItem {
        id: String::new(),
        space_id: String::new(),
        session_id: UNATTRIBUTED_SESSION_ID.to_string(),
        session_attributed: false,
        claimed_session_id: None,
        harness,
        kind: ApprovalKind::Tool,
        // A Codex permission request asks to run outside its sandbox: the title says so.
        title: match req.harness {
            HookHarness::Claude => format!("Allow {}?", req.tool_name),
            HookHarness::Codex => format!("Allow {} outside the sandbox?", req.tool_name),
        },
        detail: req.tool_input.to_string(),
        options: vec![
            ApprovalOption {
                allow: false,
                id: "allow".into(),
                label: "Allow once".into(),
                scope: Some(ApprovalScope::Once),
            },
            ApprovalOption {
                allow: false,
                id: "deny".into(),
                label: "Deny".into(),
                scope: None,
            },
        ],
        remaining_awake_ms: HOOK_AWAKE_TTL.as_millis() as u64,
        cwd: Some(req.cwd.clone()),
        last_lines: last_lines(&req.transcript_tail.join("\n")),
        hook: Some(requester),
    }
}

/// The answer that leaves the agent's own prompt in charge.
pub fn none_response(req_id: &str, input_sha256: &str) -> HookResponse {
    HookResponse {
        req_id: req_id.into(),
        decision: HOOK_NONE.into(),
        input_sha256: input_sha256.into(),
        reason: None,
    }
}

/// The operator's answer to a hook item. Allow only for an option the relay listed on
/// `item` other than `deny`; anything else, including a Deny (`requested == None`), is a
/// deny carrying `reason`.
pub fn hook_operator_response(
    item: &NeedsYouItem,
    req_id: &str,
    input_sha256: &str,
    requested: Option<&str>,
    reason: Option<&str>,
) -> (HookResponse, Decision) {
    let listed =
        requested.is_some_and(|id| crate::approvals::unbound_option_allows(item, id));
    if listed {
        (
            HookResponse {
                req_id: req_id.into(),
                decision: HOOK_ALLOW.into(),
                input_sha256: input_sha256.into(),
                reason: None,
            },
            Decision::Allow,
        )
    } else {
        (
            HookResponse {
                req_id: req_id.into(),
                decision: HOOK_DENY.into(),
                input_sha256: input_sha256.into(),
                reason: reason.map(str::to_string),
            },
            Decision::Deny,
        )
    }
}

/// [`tool_input_sha256`] of the request's input, kept with its waiter.
pub fn input_sha256(req: &HookRequest) -> String {
    tool_input_sha256(&req.tool_input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn req() -> HookRequest {
        serde_json::from_value(json!({
            "reqId": "r1",
            "harness": "claude",
            "toolName": "Bash",
            "toolInput": {"command": "touch probe", "description": "make a file"},
            "cwd": "/w",
            "agentSessionId": "7c80",
            "terminalClaim": "t23y",
            "transcriptTail": ["I will make the file.", "\u{1b}[31mnow\u{1b}[0m"]
        }))
        .unwrap()
    }

    fn requester() -> HookRequester {
        HookRequester {
            pid: 10,
            parent_pid: Some(9),
            exe: None,
            parent_exe: None,
            agent_session_id: "7c80".into(),
            agent_type: None,
            terminal_claim: Some("t23y".into()),
        }
    }

    #[test]
    fn an_item_is_unattributed_allow_once_or_deny_with_folder_and_clean_lines() {
        let item = hook_request_to_needs_you(&req(), requester());
        assert_eq!(item.session_id, UNATTRIBUTED_SESSION_ID);
        assert!(!item.session_attributed);
        assert_eq!(item.harness, ApprovalHarness::ClaudeCode);
        assert_eq!(item.title, "Allow Bash?");
        assert_eq!(
            item.detail,
            r#"{"command":"touch probe","description":"make a file"}"#
        );
        let ids: Vec<_> = item.options.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["allow", "deny"]);
        assert_eq!(item.options[0].scope, Some(ApprovalScope::Once));
        assert_eq!(item.cwd.as_deref(), Some("/w"));
        assert_eq!(item.last_lines, ["I will make the file.", "now"]);
        assert_eq!(item.hook, Some(requester()));
        let wire = serde_json::to_value(&item).unwrap();
        assert_eq!(wire["hook"]["terminalClaim"], "t23y");
        assert_eq!(wire["hook"]["parentPid"], 9);
    }

    #[test]
    fn a_codex_request_becomes_a_codex_item_with_no_lines() {
        let mut v = serde_json::to_value(req()).unwrap();
        v["harness"] = json!("codex");
        v["transcriptTail"] = json!([]);
        let r: HookRequest = serde_json::from_value(v).unwrap();
        assert_eq!(r.harness, HookHarness::Codex);
        assert_eq!(refuse_reason(&r), None);
        let mut edit = r.clone();
        edit.tool_name = "Edit".into();
        assert_eq!(refuse_reason(&edit), Some("tool_not_gated"));
        let item = hook_request_to_needs_you(&r, requester());
        assert_eq!(item.harness, ApprovalHarness::Codex);
        assert_eq!(item.session_id, UNATTRIBUTED_SESSION_ID);
        assert!(!item.session_attributed);
        assert_eq!(item.title, "Allow Bash outside the sandbox?");
        assert!(item.last_lines.is_empty());
        let wire = serde_json::to_value(&item).unwrap();
        assert_eq!(wire["harness"], "codex");
        assert_eq!(wire["title"], "Allow Bash outside the sandbox?");
        // An Approve must name the harness as the item serializes it: `codex`.
        let shown = |harness: &str| astrolabe_protocol::ShownText {
            v: Some(3),
            cwd: item.cwd.clone(),
            title: item.title.clone(),
            detail: item.detail.clone(),
            option_label: "Allow once".into(),
            session_id: item.session_id.clone(),
            harness: harness.into(),
            kind: "tool".into(),
        };
        assert!(crate::approvals::check_shown(&item, "allow", Some(&shown("codex"))).is_ok());
        let refused = crate::approvals::check_shown(&item, "allow", Some(&shown("claude-code")));
        assert_eq!(refused.unwrap_err().field, "harness");
        assert!(wire.get("lastLines").is_none());
    }

    #[test]
    fn a_request_with_an_unknown_field_or_harness_does_not_parse() {
        let mut v = serde_json::to_value(req()).unwrap();
        v["decision"] = json!("allow");
        assert!(serde_json::from_value::<HookRequest>(v).is_err());
        let mut v = serde_json::to_value(req()).unwrap();
        v["harness"] = json!("pi");
        assert!(serde_json::from_value::<HookRequest>(v).is_err());
    }

    #[test]
    fn only_gated_tools_with_a_folder_and_short_fields_queue() {
        assert_eq!(refuse_reason(&req()), None);
        let mut r = req();
        r.tool_name = "Read".into();
        assert_eq!(refuse_reason(&r), Some("tool_not_gated"));
        let mut r = req();
        r.cwd = String::new();
        assert_eq!(refuse_reason(&r), Some("no_cwd"));
        let mut r = req();
        r.terminal_claim = Some("x".repeat(HOOK_FIELD_MAX + 1));
        assert_eq!(refuse_reason(&r), Some("field_too_long"));
        let mut r = req();
        r.tool_input = serde_json::json!({"content": "x".repeat(HOOK_DETAIL_MAX)});
        assert_eq!(refuse_reason(&r), Some("input_too_long"));
    }

    #[test]
    fn allow_needs_a_listed_option_and_a_deny_carries_the_reason() {
        let item = hook_request_to_needs_you(&req(), requester());
        let (r, d) = hook_operator_response(&item, "r1", "h", Some("allow"), None);
        assert_eq!((r.decision.as_str(), d), (HOOK_ALLOW, Decision::Allow));
        assert_eq!(r.input_sha256, "h");
        for asked in [Some("deny"), Some("always"), None] {
            let (r, d) = hook_operator_response(&item, "r1", "h", asked, Some("use x"));
            assert_eq!(
                (r.decision.as_str(), d),
                (HOOK_DENY, Decision::Deny),
                "{asked:?}"
            );
            assert_eq!(r.reason.as_deref(), Some("use x"));
        }
        assert_eq!(none_response("r1", "h").decision, HOOK_NONE);
    }

    #[test]
    fn the_input_hash_ignores_key_order() {
        let a = json!({"command": "ls", "description": "d"});
        let b: serde_json::Value =
            serde_json::from_str(r#"{"description":"d","command":"ls"}"#).unwrap();
        assert_eq!(tool_input_sha256(&a), tool_input_sha256(&b));
        assert_eq!(tool_input_sha256(&a).len(), 64);
        assert_ne!(
            tool_input_sha256(&a),
            tool_input_sha256(&json!({"command": "ls"}))
        );
    }
}
