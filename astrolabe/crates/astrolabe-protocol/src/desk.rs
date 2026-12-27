//! Canonical SHA-256 `inputDigest` helpers and four-stage Standing-Rules evaluation for
//! `study-desk` (`CAM-3630`).
//!
//! `study-desk` is strictly read/propose-only: agents may list pending items, request decisions,
//! post decision slates, and propose Standing Rules, never approve, deny, answer, or activate
//! rules. Un-waivable human floors always prompt the operator and can never be bypassed by a
//! Standing Rule.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Current canonical digest schema version bound into every actionable Desk item and rule.
pub const DIGEST_VERSION_V1: u32 = 1;

/// Action kinds queued on The Desk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeskItemKind {
    Decision,
    Slate,
    RuleProposal,
}

impl DeskItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Slate => "slate",
            Self::RuleProposal => "rule_proposal",
        }
    }
}

/// Lifecycle state of a queued Desk item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeskItemStatus {
    Pending,
    Resolved,
    Expired,
}

/// State machine for a host-owned Standing Rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StandingRuleState {
    Proposed,
    Active,
    Rejected,
    Shadowed,
    Revoked,
    Expired,
    HumanFloor,
}

/// Un-waivable human floor categories that no Standing Rule may ever auto-approve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanFloorReason {
    CredentialOrSudo,
    DestructiveOrHardToReverse,
    ExternalRepoOrAccountWrite,
    ExternalThirdPartyMessage,
    StandingRuleMutation,
    FactoryHumanGo,
    DigestMissingOrMismatched,
    DigestExpired,
}

impl HumanFloorReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CredentialOrSudo => "credential_or_sudo",
            Self::DestructiveOrHardToReverse => "destructive_or_hard_to_reverse",
            Self::ExternalRepoOrAccountWrite => "external_repo_or_account_write",
            Self::ExternalThirdPartyMessage => "external_third_party_message",
            Self::StandingRuleMutation => "standing_rule_mutation",
            Self::FactoryHumanGo => "factory_human_go",
            Self::DigestMissingOrMismatched => "digest_missing_or_mismatched",
            Self::DigestExpired => "digest_expired",
        }
    }
}

/// Structured safety attributes attached to a Desk action before rule evaluation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeskActionAttributes {
    pub touches_credentials_or_sudo: bool,
    pub destructive: bool,
    pub writes_unowned_or_external: bool,
    pub sends_external_message: bool,
    pub mutates_standing_rules: bool,
    pub factory_human_go: bool,
    pub path_traversal_or_revoked_scope: bool,
}

/// A host-owned Standing Rule record. Agents can only propose rules with
/// `state: Proposed` and `approved_by_human: false`; only explicit human approval
/// of the exact `rule_digest` may move a rule to `Active`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingRule {
    pub rule_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_space: Option<String>,
    pub action_kind: String,
    pub tool_or_surface: String,
    pub state: StandingRuleState,
    pub rule_digest: String,
    pub created_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
    pub approved_by_human: bool,
}

/// Normalizes an `action_kind` string for consistent human-floor classification and rule
/// matching: trims surrounding whitespace, converts ASCII letters to lowercase, and maps
/// `'-'` to `'_'`.
pub fn normalize_action_kind(raw: &str) -> String {
    raw.trim()
        .bytes()
        .map(|b| match b {
            b'-' => '_',
            other => other.to_ascii_lowercase() as char,
        })
        .collect()
}

/// Returns `true` when `digest` strictly matches `"sha256:<64-lowercase-hex>"`.
pub fn is_valid_sha256_digest(digest: &str) -> bool {
    let Some(hex) = digest.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl StandingRule {
    /// Returns `true` only when the rule is active, explicitly approved by a human,
    /// not expired at `now_ms`, and matches the requested scope, normalized action kind, and
    /// surface.
    pub fn matches_active(
        &self,
        scope_space: Option<&str>,
        action_kind: &str,
        tool_or_surface: &str,
        now_ms: u64,
    ) -> bool {
        if self.state != StandingRuleState::Active || !self.approved_by_human {
            return false;
        }
        if self.expires_at_ms.is_some_and(|exp| now_ms >= exp) {
            return false;
        }
        if normalize_action_kind(&self.action_kind) != normalize_action_kind(action_kind)
            || self.tool_or_surface != tool_or_surface
        {
            return false;
        }
        match self.scope_space.as_deref() {
            None => true,
            Some(required) => scope_space == Some(required),
        }
    }
}

/// Result of the four-stage deterministic Desk evaluation pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum DeskEvaluation {
    /// Stage 1: hard deny (path traversal or revoked scope).
    HardDeny { reason: String },
    /// Stage 2: un-waivable human floor (Standing Rules are skipped).
    HumanFloor { reason: HumanFloorReason },
    /// Stage 3: matched an active, human-approved, non-expired Standing Rule.
    StandingRuleAllow { rule_id: String },
    /// Stage 4: prompt the operator with a digest-bound Decision Card.
    PromptCard { can_create_rule: bool },
}

fn write_canonical_json(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::Number(n) => {
            let s = serde_json::to_string(n).expect("serialize JSON number");
            out.extend_from_slice(s.as_bytes());
        }
        Value::String(s) => {
            let enc = serde_json::to_string(s).expect("serialize JSON string");
            out.extend_from_slice(enc.as_bytes());
        }
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_canonical_json(item, out);
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push(b'{');
            for (i, key) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                let enc_key = serde_json::to_string(key).expect("serialize JSON object key");
                out.extend_from_slice(enc_key.as_bytes());
                out.push(b':');
                write_canonical_json(&map[*key], out);
            }
            out.push(b'}');
        }
    }
}

/// Serializes `value` deterministically with recursively sorted object keys and no whitespace
/// so two structurally identical payloads yield byte-identical output.
pub fn canonical_json_bytes(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_canonical_json(value, &mut out);
    out
}

/// Computes `"sha256:<64-lowercase-hex>"` over the versioned canonical JSON envelope
/// `{"kind": kind, "payload": payload, "v": DIGEST_VERSION_V1}`.
pub fn compute_input_digest(kind: &str, payload: &Value) -> String {
    let envelope = json!({
        "v": DIGEST_VERSION_V1,
        "kind": kind,
        "payload": payload,
    });
    let canonical = canonical_json_bytes(&envelope);
    let mut hasher = Sha256::new();
    hasher.update(&canonical);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(7 + 64);
    hex.push_str("sha256:");
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Checks whether a Desk action hits an un-waivable human floor.
///
/// Attribute flags always win. Digest validity is checked only when an expected digest is
/// validated in [`evaluate_desk_action`], or here when callers pass explicit expiration/mismatch
/// state.
pub fn classify_human_floor(
    attributes: &DeskActionAttributes,
    action_kind: &str,
    expires_at_ms: Option<u64>,
    now_ms: u64,
    digest_valid: bool,
) -> Option<HumanFloorReason> {
    if !digest_valid {
        return Some(HumanFloorReason::DigestMissingOrMismatched);
    }
    if expires_at_ms.is_some_and(|exp| now_ms >= exp) {
        return Some(HumanFloorReason::DigestExpired);
    }
    let normalized = normalize_action_kind(action_kind);
    if attributes.touches_credentials_or_sudo
        || matches!(
            normalized.as_str(),
            "credential" | "credentials" | "secret" | "secrets" | "sudo"
        )
    {
        return Some(HumanFloorReason::CredentialOrSudo);
    }
    if attributes.destructive
        || matches!(
            normalized.as_str(),
            "destructive" | "delete" | "force_push" | "rm_rf"
        )
    {
        return Some(HumanFloorReason::DestructiveOrHardToReverse);
    }
    if attributes.writes_unowned_or_external
        || matches!(
            normalized.as_str(),
            "external_write" | "unowned_repo_write" | "external_repo_write"
        )
    {
        return Some(HumanFloorReason::ExternalRepoOrAccountWrite);
    }
    if attributes.sends_external_message
        || matches!(
            normalized.as_str(),
            "external_message" | "send_message" | "third_party_message"
        )
    {
        return Some(HumanFloorReason::ExternalThirdPartyMessage);
    }
    if attributes.mutates_standing_rules
        || matches!(
            normalized.as_str(),
            "standing_rule_mutation" | "standing_rule" | "standing_rules"
        )
    {
        return Some(HumanFloorReason::StandingRuleMutation);
    }
    if attributes.factory_human_go
        || matches!(normalized.as_str(), "factory_human_go" | "human_go")
    {
        return Some(HumanFloorReason::FactoryHumanGo);
    }
    None
}

/// Constant-time byte comparison for fixed/short digest strings to avoid timing side-channels.
fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Runs the four-stage deterministic Desk pipeline:
/// 1. Hard-deny gate (path traversal or revoked scope).
/// 2. Un-waivable human floor (digest integrity, expiry, credentials/sudo, destructive,
///    external writes/messages, standing-rule mutations, factory human/go).
/// 3. Host-owned Standing-Rule lookup (`Active`, `approved_by_human`, non-expired, matching scope).
/// 4. Digest-bound Decision Card prompt (`can_create_rule: true`).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_desk_action(
    scope_space: Option<&str>,
    action_kind: &str,
    tool_or_surface: &str,
    expected_digest: &str,
    provided_digest: Option<&str>,
    expires_at_ms: Option<u64>,
    now_ms: u64,
    attributes: &DeskActionAttributes,
    rules: &[StandingRule],
) -> DeskEvaluation {
    // Stage 1: Hard-deny gate.
    if attributes.path_traversal_or_revoked_scope {
        return DeskEvaluation::HardDeny {
            reason: "path traversal or revoked scope".into(),
        };
    }

    // Stage 2: Un-waivable human floors (Standing Rules never consulted).
    let digest_valid = is_valid_sha256_digest(expected_digest)
        && provided_digest
            .is_some_and(|got| is_valid_sha256_digest(got) && ct_eq(got, expected_digest));
    if let Some(floor) =
        classify_human_floor(attributes, action_kind, expires_at_ms, now_ms, digest_valid)
    {
        return DeskEvaluation::HumanFloor { reason: floor };
    }

    // Stage 3: Host-owned Standing-Rule match.
    for rule in rules {
        if rule.matches_active(scope_space, action_kind, tool_or_surface, now_ms) {
            return DeskEvaluation::StandingRuleAllow {
                rule_id: rule.rule_id.clone(),
            };
        }
    }

    // Stage 4: Prompt the operator with a digest-bound Decision Card.
    DeskEvaluation::PromptCard {
        can_create_rule: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_rule(scope: Option<&str>, action_kind: &str, surface: &str) -> StandingRule {
        StandingRule {
            rule_id: "rule-1".into(),
            scope_space: scope.map(str::to_owned),
            action_kind: action_kind.into(),
            tool_or_surface: surface.into(),
            state: StandingRuleState::Active,
            rule_digest: compute_input_digest("standing_rule", &json!({"id": "rule-1"})),
            created_at_ms: 100,
            expires_at_ms: Some(10_000),
            approved_by_human: true,
        }
    }

    #[test]
    fn canonical_digest_is_key_order_invariant() {
        let a = json!({
            "z": 1,
            "a": { "b": [1, 2], "a": "hello" }
        });
        let b = json!({
            "a": { "a": "hello", "b": [1, 2] },
            "z": 1
        });
        assert_eq!(canonical_json_bytes(&a), canonical_json_bytes(&b));
        let d1 = compute_input_digest("decision", &a);
        let d2 = compute_input_digest("decision", &b);
        assert_eq!(d1, d2);
        assert!(d1.starts_with("sha256:"));
        assert_eq!(d1.len(), 7 + 64);

        let d_other_kind = compute_input_digest("slate", &a);
        assert_ne!(d1, d_other_kind);
    }

    #[test]
    fn every_human_floor_overrides_active_standing_rule() {
        type Case<'a> = (
            &'a str,
            DeskActionAttributes,
            Option<&'a str>,
            Option<u64>,
            HumanFloorReason,
        );
        let digest = compute_input_digest("decision", &json!({"op": "test"}));
        let cases: Vec<Case<'_>> = vec![
            (
                "missing digest",
                DeskActionAttributes::default(),
                None,
                Some(5_000),
                HumanFloorReason::DigestMissingOrMismatched,
            ),
            (
                "tampered digest",
                DeskActionAttributes::default(),
                Some("sha256:0000"),
                Some(5_000),
                HumanFloorReason::DigestMissingOrMismatched,
            ),
            (
                "expired digest",
                DeskActionAttributes::default(),
                Some(&digest),
                Some(1_000),
                HumanFloorReason::DigestExpired,
            ),
            (
                "credentials/sudo",
                DeskActionAttributes { touches_credentials_or_sudo: true, ..Default::default() },
                Some(&digest),
                Some(5_000),
                HumanFloorReason::CredentialOrSudo,
            ),
            (
                "destructive",
                DeskActionAttributes { destructive: true, ..Default::default() },
                Some(&digest),
                Some(5_000),
                HumanFloorReason::DestructiveOrHardToReverse,
            ),
            (
                "external repo/account write",
                DeskActionAttributes { writes_unowned_or_external: true, ..Default::default() },
                Some(&digest),
                Some(5_000),
                HumanFloorReason::ExternalRepoOrAccountWrite,
            ),
            (
                "external message",
                DeskActionAttributes { sends_external_message: true, ..Default::default() },
                Some(&digest),
                Some(5_000),
                HumanFloorReason::ExternalThirdPartyMessage,
            ),
            (
                "standing rule mutation",
                DeskActionAttributes { mutates_standing_rules: true, ..Default::default() },
                Some(&digest),
                Some(5_000),
                HumanFloorReason::StandingRuleMutation,
            ),
            (
                "factory human/go",
                DeskActionAttributes { factory_human_go: true, ..Default::default() },
                Some(&digest),
                Some(5_000),
                HumanFloorReason::FactoryHumanGo,
            ),
        ];

        let rules = [active_rule(Some("desk"), "read_file", "study-desk")];
        for (label, attrs, got_digest, expires_at, want) in cases {
            let eval = evaluate_desk_action(
                Some("desk"),
                "read_file",
                "study-desk",
                &digest,
                got_digest,
                expires_at,
                1_000,
                &attrs,
                &rules,
            );
            assert_eq!(eval, DeskEvaluation::HumanFloor { reason: want }, "{label}");
        }
    }

    #[test]
    fn hard_deny_precedes_human_floors_and_rules() {
        let rules = [active_rule(Some("desk"), "read_file", "study-desk")];
        let eval = evaluate_desk_action(
            Some("desk"),
            "read_file",
            "study-desk",
            "sha256:abc",
            None,
            None,
            1_000,
            &DeskActionAttributes {
                path_traversal_or_revoked_scope: true,
                touches_credentials_or_sudo: true,
                ..Default::default()
            },
            &rules,
        );
        assert!(matches!(eval, DeskEvaluation::HardDeny { .. }));
    }

    #[test]
    fn standing_rule_requires_active_human_approval_scope_and_freshness() {
        let digest = compute_input_digest("decision", &json!({"k": "v"}));
        let attrs = DeskActionAttributes::default();

        // Proposed / unapproved rule never allows.
        let mut unapproved = active_rule(Some("desk"), "note", "study-desk");
        unapproved.approved_by_human = false;
        assert_eq!(
            evaluate_desk_action(Some("desk"), "note", "study-desk", &digest, Some(&digest), Some(5_000), 1_000, &attrs, &[unapproved]),
            DeskEvaluation::PromptCard { can_create_rule: true }
        );

        // Non-active states never allow.
        for state in [
            StandingRuleState::Proposed,
            StandingRuleState::Rejected,
            StandingRuleState::Shadowed,
            StandingRuleState::Revoked,
            StandingRuleState::Expired,
            StandingRuleState::HumanFloor,
        ] {
            let mut r = active_rule(Some("desk"), "note", "study-desk");
            r.state = state;
            assert_eq!(
                evaluate_desk_action(Some("desk"), "note", "study-desk", &digest, Some(&digest), Some(5_000), 1_000, &attrs, &[r]),
                DeskEvaluation::PromptCard { can_create_rule: true },
                "{state:?}"
            );
        }

        // Wrong space never allows.
        let scoped = active_rule(Some("ops"), "note", "study-desk");
        assert_eq!(
            evaluate_desk_action(Some("desk"), "note", "study-desk", &digest, Some(&digest), Some(5_000), 1_000, &attrs, &[scoped]),
            DeskEvaluation::PromptCard { can_create_rule: true }
        );

        // Expired rule never allows.
        let mut expired = active_rule(Some("desk"), "note", "study-desk");
        expired.expires_at_ms = Some(1_000);
        assert_eq!(
            evaluate_desk_action(Some("desk"), "note", "study-desk", &digest, Some(&digest), Some(5_000), 1_000, &attrs, &[expired]),
            DeskEvaluation::PromptCard { can_create_rule: true }
        );

        // Valid active rule allows.
        let good = active_rule(Some("desk"), "note", "study-desk");
        assert_eq!(
            evaluate_desk_action(Some("desk"), "note", "study-desk", &digest, Some(&digest), Some(5_000), 1_000, &attrs, &[good]),
            DeskEvaluation::StandingRuleAllow { rule_id: "rule-1".into() }
        );
    }

    #[test]
    fn action_kind_normalization_unknown_fields_and_digest_format_fail_closed() {
        let digest = compute_input_digest("decision", &json!({"k": "v"}));
        let attrs = DeskActionAttributes::default();
        for (raw, want) in [
            ("Sudo", HumanFloorReason::CredentialOrSudo),
            ("SUDO", HumanFloorReason::CredentialOrSudo),
            (" sudo ", HumanFloorReason::CredentialOrSudo),
            ("force-push", HumanFloorReason::DestructiveOrHardToReverse),
            ("External-Message", HumanFloorReason::ExternalThirdPartyMessage),
            ("standing-rules", HumanFloorReason::StandingRuleMutation),
            ("human-go", HumanFloorReason::FactoryHumanGo),
        ] {
            let rule = active_rule(Some("desk"), raw, "shell");
            assert_eq!(
                evaluate_desk_action(
                    Some("desk"),
                    raw,
                    "shell",
                    &digest,
                    Some(&digest),
                    Some(5_000),
                    1_000,
                    &attrs,
                    &[rule],
                ),
                DeskEvaluation::HumanFloor { reason: want },
                "action_kind={raw:?}"
            );
        }

        // Malformed expected_digest must fail closed even when provided_digest matches verbatim.
        for bad in ["", "abc", "sha256:short", &format!("sha256:{}", "A".repeat(64))] {
            assert!(!is_valid_sha256_digest(bad), "{bad:?}");
            assert_eq!(
                evaluate_desk_action(
                    Some("desk"),
                    "note",
                    "study-desk",
                    bad,
                    Some(bad),
                    Some(5_000),
                    1_000,
                    &attrs,
                    &[active_rule(Some("desk"), "note", "study-desk")],
                ),
                DeskEvaluation::HumanFloor {
                    reason: HumanFloorReason::DigestMissingOrMismatched
                },
                "bad digest={bad:?}"
            );
        }

        // Unknown fields on DeskActionAttributes must fail deserialization.
        assert!(
            serde_json::from_value::<DeskActionAttributes>(
                json!({ "touchesCredentialsOrSudo": true })
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<DeskActionAttributes>(json!({ "is_destructive": true }))
                .is_err()
        );
    }
}
