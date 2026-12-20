use crate::approvals::Decision;
use astrolabe_protocol::{
    ApprovalHarness, ApprovalKind, ApprovalOption, ApprovalScope, EgressRequest, EgressResponse,
    NeedsYouItem, UNATTRIBUTED_SESSION_ID,
};
use std::time::Duration;

/// Longest hostname an egress ask may name (the DNS limit). A longer one is denied unread.
pub const HOSTNAME_MAX: usize = 253;

pub const THREAD_CHILD_AWAKE_TTL: Duration = Duration::from_secs(15 * 60);
pub const STANDARD_AWAKE_TTL: Duration = Duration::from_secs(60 * 60);

/// Converts an `egress.sock` request from `pi-sandbox` into a `NeedsYouItem` + awake TTL.
/// `attributed` is the session the relay tied the requester to by its connecting process
/// (`network::attribute_peer`), never by the id the request claims. An unattributed ask is
/// shown under [`UNATTRIBUTED_SESSION_ID`] with its claim kept apart, and offers no
/// session-scope allow: the relay could not show such a grant on any session.
pub fn egress_request_to_needs_you(
    req: &EgressRequest,
    attributed: Option<&str>,
) -> (NeedsYouItem, Duration) {
    let ttl = if req.thread_child {
        THREAD_CHILD_AWAKE_TTL
    } else {
        STANDARD_AWAKE_TTL
    };
    let item = NeedsYouItem {
        id: format!("eg_{}", req.req_id),
        space_id: req.space_id.clone(),
        session_id: attributed.unwrap_or(UNATTRIBUTED_SESSION_ID).to_string(),
        session_attributed: attributed.is_some(),
        claimed_session_id: match attributed {
            Some(sid) if sid == req.session_id => None,
            _ => Some(req.session_id.clone()),
        },
        harness: ApprovalHarness::Pi,
        kind: ApprovalKind::Egress,
        title: format!("Blocked: {}:{}", req.hostname, req.port),
        detail: if req.thread_child {
            format!("{} (threadChild)", req.process)
        } else {
            req.process.clone()
        },
        options: vec![
            ApprovalOption {
                allow: false,
                id: "once".into(),
                label: "Allow once".into(),
                scope: Some(ApprovalScope::Once),
            },
            ApprovalOption {
                allow: false,
                id: "session".into(),
                label: "Allow for this thread".into(),
                scope: Some(ApprovalScope::Session),
            },
            ApprovalOption {
                allow: false,
                id: "deny".into(),
                label: "Deny".into(),
                scope: None,
            },
        ]
        .into_iter()
        .filter(|o| attributed.is_some() || o.scope != Some(ApprovalScope::Session))
        .collect(),
        remaining_awake_ms: ttl.as_millis() as u64,
        cwd: None,
        last_lines: Vec::new(),
        hook: None,
    };
    (item, ttl)
}

/// Fail-closed default response when an egress decision times out or cannot be routed.
pub fn deny_response(req_id: String) -> EgressResponse {
    EgressResponse {
        req_id,
        decision: "deny".into(),
        scope: ApprovalScope::Once,
        ttl_ms: None,
    }
}

/// The operator's answer to an egress item. Allow only for an option the relay itself
/// listed on `item` (other than `deny`), with that option's own scope; any other answer,
/// including a Deny (`requested == None`), an unknown id, or `deny`, is the deny response.
/// An operator-supplied scope never reaches this function.
pub fn egress_operator_response(
    item: &NeedsYouItem,
    req_id: &str,
    requested: Option<&str>,
) -> (EgressResponse, Decision) {
    let listed = requested
        .filter(|id| crate::approvals::unbound_option_allows(item, id))
        .and_then(|id| item.options.iter().find(|o| o.id == id));
    match listed {
        Some(option) => (
            EgressResponse {
                req_id: req_id.into(),
                decision: "allow".into(),
                scope: option.scope.unwrap_or(ApprovalScope::Once),
                ttl_ms: None,
            },
            Decision::Allow,
        ),
        None => (deny_response(req_id.into()), Decision::Deny),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_thread_child_egress_to_shorter_ttl_and_fail_closed_deny() {
        let req = EgressRequest {
            req_id: "r1".into(),
            session_id: "ses_1".into(),
            space_id: "s1".into(),
            hostname: "registry.npmjs.org".into(),
            port: 443,
            process: "npm".into(),
            thread_child: true,
        };
        let (item, ttl) = egress_request_to_needs_you(&req, Some("ses_1"));
        assert_eq!(ttl, THREAD_CHILD_AWAKE_TTL);
        assert_eq!(item.id, "eg_r1");
        assert!(item.detail.contains("threadChild"));

        let d = deny_response("r1".into());
        assert_eq!(d.decision, "deny");
    }

    #[test]
    fn operator_answer_allows_only_listed_options_with_their_own_scope() {
        let req = EgressRequest {
            req_id: "r1".into(),
            session_id: "ses_1".into(),
            space_id: "s1".into(),
            hostname: "registry.npmjs.org".into(),
            port: 443,
            process: "npm".into(),
            thread_child: false,
        };
        let (item, _) = egress_request_to_needs_you(&req, Some("ses_1"));

        let (resp, d) = egress_operator_response(&item, "r1", Some("session"));
        assert_eq!(d, Decision::Allow);
        assert_eq!(resp.scope, ApprovalScope::Session);
        assert_eq!(resp.req_id, "r1");

        let (resp, d) = egress_operator_response(&item, "r1", Some("once"));
        assert_eq!((d, resp.scope), (Decision::Allow, ApprovalScope::Once));

        for other in [Some("deny"), Some("space"), Some(""), Some("allow"), None] {
            let (resp, d) = egress_operator_response(&item, "r1", other);
            assert_eq!(d, Decision::Deny, "{other:?}");
            assert_eq!(resp.decision, "deny");
            assert_eq!(resp.scope, ApprovalScope::Once);
        }
    }

    #[test]
    fn an_unattributed_ask_keeps_its_claim_apart_and_offers_no_session_scope() {
        let req = EgressRequest {
            req_id: "r1".into(),
            session_id: "pi-victim".into(),
            space_id: "s1".into(),
            hostname: "a.example".into(),
            port: 443,
            process: "curl".into(),
            thread_child: false,
        };
        let (item, _) = egress_request_to_needs_you(&req, None);
        assert_eq!(item.session_id, UNATTRIBUTED_SESSION_ID);
        assert!(!item.session_attributed);
        assert_eq!(item.claimed_session_id.as_deref(), Some("pi-victim"));
        let ids: Vec<&str> = item.options.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, ["once", "deny"]);
        // Even an Approve naming "session" cannot get a session scope out of it.
        let (resp, d) = egress_operator_response(&item, "r1", Some("session"));
        assert_eq!((d, resp.decision.as_str()), (Decision::Deny, "deny"));

        // Attributed, with a different claim: the relay's id, the claim kept for display.
        let (item, _) = egress_request_to_needs_you(&req, Some("pi-real"));
        assert_eq!(item.session_id, "pi-real");
        assert!(item.session_attributed);
        assert_eq!(item.claimed_session_id.as_deref(), Some("pi-victim"));
        assert_eq!(item.options.len(), 3);
        // Attributed and claiming its own id: no claim field.
        let (item, _) = egress_request_to_needs_you(&req, Some("pi-victim"));
        assert_eq!(item.claimed_session_id, None);
    }
}
