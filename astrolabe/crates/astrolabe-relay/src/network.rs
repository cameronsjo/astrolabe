//! What the relay knows about each session's network access, and which session an egress
//! ask belongs to. Pure decisions only; `relay.rs` does the I/O.
//!
//! An egress ask is attributed to a session only by the process that connected to
//! `egress.sock`, never by the session id it claims: `egress.sock` has no authentication,
//! so any same-user process can claim any id. The one legitimate requester is the Pi
//! process the relay itself spawned (the `pi-sandbox` proxy runs inside it).

use crate::sessions::TrackedSession;
use astrolabe_protocol::{
    HarnessKind, NetworkPosture, PaneHandle, PaneKind, SessionEntry, SessionGrant, SessionMode,
    SessionNetwork, UnknownReason,
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A child of this relay that may be the requester of an egress ask. Built only for a child
/// that has a known, non-zero pid and whose reader task has not yet seen it exit. Its pid
/// cannot have been reused: the relay holds the child unreaped until after it marks it
/// exited (see `runtime::LiveSessionHandle::exited`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveChild {
    pub session_id: String,
    pub generation: u64,
    pub harness: HarnessKind,
    pub pid: u32,
}

/// A `(session id, generation)` pair: one child's life.
pub type ChildKey = (String, u64);

/// The session and generation an egress ask from `peer_pid` belongs to: exactly a live Pi
/// child's pid, whose life has not ended. A descendant of the child, a Claude Code child,
/// pid 0, or an unknown pid is unattributed (`None`).
pub fn attribute_peer(
    peer_pid: Option<u32>,
    children: &[LiveChild],
    ended: &HashSet<ChildKey>,
) -> Option<ChildKey> {
    let pid = peer_pid.filter(|p| *p != 0)?;
    children
        .iter()
        .find(|c| c.pid == pid && c.harness == HarnessKind::Pi)
        .map(|c| (c.session_id.clone(), c.generation))
        .filter(|key| !ended.contains(key))
}

/// Why a grant was not recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantRefused {
    /// The child's life already ended.
    Ended,
    /// The session has a newer child, or none.
    NotCurrent,
}

impl GrantRefused {
    pub fn as_str(self) -> &'static str {
        match self {
            GrantRefused::Ended => "child_ended",
            GrantRefused::NotCurrent => "not_current_child",
        }
    }
}

/// What [`NetworkLedger::revoke`] did with an answer whose allow was not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revoked {
    /// The answer was a backer of a listed grant; the list is unchanged.
    BackerDropped,
    /// The listed grant passed to another answer for the same host, still listed.
    HandedOver,
    /// The host is no longer listed.
    Removed,
    NotFound,
}

/// Session grants the relay delivered, per child life, and what it needs to say whether a
/// session's list can be known. In memory only: nothing here survives a relay restart.
#[derive(Debug, Default)]
pub struct NetworkLedger {
    grants: HashMap<ChildKey, Vec<SessionGrant>>,
    /// Later answers that allowed a host already listed for the same child, as
    /// `(host, approval_id)`. A listed grant whose own allow was not delivered passes to one
    /// of these instead of going, so the list never drops a host another answer delivered.
    backers: HashMap<ChildKey, Vec<(String, String)>>,
    ended: HashSet<ChildKey>,
    /// Sessions loaded from an earlier relay's registry at start.
    loaded_at_start: HashSet<String>,
    /// Sessions this relay has spawned a child for.
    spawned_this_life: HashSet<String>,
    /// Child lives from which an attributed egress ask has reached the relay. That shows
    /// the child reached `egress.sock`, not that its sandbox enforces anything.
    confirmed: HashSet<ChildKey>,
}

impl NetworkLedger {
    pub fn new(loaded_at_start: impl IntoIterator<Item = String>) -> Self {
        Self {
            loaded_at_start: loaded_at_start.into_iter().collect(),
            ..Self::default()
        }
    }

    pub fn ended(&self) -> &HashSet<ChildKey> {
        &self.ended
    }

    /// Records that this relay spawned a child for `session_id`: from now on its list is
    /// this relay's own. True the first time, when the session's entry may change.
    pub fn note_spawn(&mut self, session_id: &str) -> bool {
        if self.spawned_this_life.contains(session_id) {
            return false;
        }
        self.spawned_this_life.insert(session_id.to_string())
    }

    /// Records a session grant for the child `key`, only while `key` is the session's
    /// current child (`current_generation`) and its life has not ended. A host already
    /// granted to that child is not listed twice: the later answer is kept as a backer of the
    /// listed grant. `Ok(true)` when this call listed the host, `Ok(false)` when it backs one
    /// already listed. Either way [`Self::revoke`] takes back exactly this answer.
    pub fn grant(
        &mut self,
        key: &ChildKey,
        current_generation: Option<u64>,
        grant: SessionGrant,
    ) -> Result<bool, GrantRefused> {
        if self.ended.contains(key) {
            return Err(GrantRefused::Ended);
        }
        if current_generation != Some(key.1) {
            return Err(GrantRefused::NotCurrent);
        }
        let list = self.grants.entry(key.clone()).or_default();
        if list.iter().any(|g| g.host == grant.host) {
            self.backers
                .entry(key.clone())
                .or_default()
                .push((grant.host, grant.approval_id));
            return Ok(false);
        }
        list.push(grant);
        Ok(true)
    }

    /// Takes back answer `approval_id` for the child `key`: its allow was never written to
    /// the requester. A listed grant with a backer passes to that backer and stays listed;
    /// one with none is removed.
    pub fn revoke(&mut self, key: &ChildKey, approval_id: &str) -> Revoked {
        if let Some(backers) = self.backers.get_mut(key)
            && let Some(i) = backers.iter().position(|(_, id)| id == approval_id)
        {
            backers.remove(i);
            return Revoked::BackerDropped;
        }
        let Some(list) = self.grants.get_mut(key) else {
            return Revoked::NotFound;
        };
        let Some(i) = list.iter().position(|g| g.approval_id == approval_id) else {
            return Revoked::NotFound;
        };
        if let Some(backers) = self.backers.get_mut(key)
            && let Some(j) = backers.iter().position(|(host, _)| *host == list[i].host)
        {
            list[i].approval_id = backers.remove(j).1;
            return Revoked::HandedOver;
        }
        list.remove(i);
        Revoked::Removed
    }

    /// Answer `approval_id`'s allow was written. A delivered listed grant needs no backers
    /// for its host any more, so they go. A delivered backer takes over the listing from the
    /// answer still in flight, so that answer's failure can no longer unlist the host. Either
    /// way no backer outlives both writes. True when the listed grant changed hands.
    pub fn delivered(&mut self, key: &ChildKey, approval_id: &str) -> bool {
        let Some(backers) = self.backers.get_mut(key) else {
            return false;
        };
        let Some(list) = self.grants.get_mut(key) else {
            return false;
        };
        if let Some(g) = list.iter().find(|g| g.approval_id == approval_id) {
            backers.retain(|(host, _)| *host != g.host);
            return false;
        }
        let Some(i) = backers.iter().position(|(_, id)| id == approval_id) else {
            return false;
        };
        let (host, id) = backers.remove(i);
        match list.iter_mut().find(|g| g.host == host) {
            Some(g) => {
                g.approval_id = id;
                true
            }
            None => false,
        }
    }

    /// An ask attributed to the child `key` reached the relay, so that child's sandbox proxy
    /// is running. An ended life is never confirmed.
    pub fn confirm(&mut self, key: &ChildKey) {
        if !self.ended.contains(key) {
            self.confirmed.insert(key.clone());
        }
    }

    /// The child `key` ended: drop its grants and its confirmation, refuse any later grant
    /// for it, and forget the session's older ended lives (a newer one supersedes them).
    pub fn end(&mut self, key: &ChildKey) {
        self.grants.remove(key);
        self.backers.remove(key);
        self.confirmed.remove(key);
        self.ended
            .retain(|(sid, generation)| sid != &key.0 || *generation >= key.1);
        self.ended.insert(key.clone());
    }

    /// Relay shutdown: every grant goes. A stopped relay lists none.
    pub fn clear_all(&mut self) {
        self.grants.clear();
        self.backers.clear();
    }

    /// Drops the ended pairs, grants and confirmations of sessions that left the registry.
    pub fn prune(&mut self, registry_ids: &HashSet<&str>) {
        self.ended
            .retain(|(sid, _)| registry_ids.contains(sid.as_str()));
        self.grants
            .retain(|(sid, _), _| registry_ids.contains(sid.as_str()));
        self.backers
            .retain(|(sid, _), _| registry_ids.contains(sid.as_str()));
        self.confirmed
            .retain(|(sid, _)| registry_ids.contains(sid.as_str()));
    }

    fn grants_for(&self, key: &ChildKey) -> &[SessionGrant] {
        self.grants.get(key).map_or(&[], Vec::as_slice)
    }

    /// Grants the ledger holds for `session_id` across every child life, shown or not.
    /// `state.json` shows only the current live child's, so this is what proves a life's
    /// grants were dropped rather than merely hidden.
    pub fn held_for(&self, session_id: &str) -> usize {
        self.grants
            .iter()
            .filter(|((sid, _), _)| sid == session_id)
            .map(|(_, g)| g.len())
            .sum()
    }
}

/// Why a session's list cannot be known, first match wins; `None` when it can. `child` is
/// the session's live child, if any.
pub fn unknown_reason(
    session: &TrackedSession,
    child: Option<&LiveChild>,
    ledger: &NetworkLedger,
) -> Option<UnknownReason> {
    if session.mode == SessionMode::Terminal {
        Some(UnknownReason::InTerminal)
    } else if matches!(
        session.harness,
        HarnessKind::ClaudeCode | HarnessKind::Codex | HarnessKind::Acp
    ) {
        Some(UnknownReason::NotSandboxed)
    } else if ledger.loaded_at_start.contains(&session.session_id)
        && !ledger.spawned_this_life.contains(&session.session_id)
    {
        Some(UnknownReason::RelayRestarted)
    } else if child.is_some_and(|c| {
        !ledger
            .confirmed
            .contains(&(c.session_id.clone(), c.generation))
    }) {
        Some(UnknownReason::SandboxUnconfirmed)
    } else {
        None
    }
}

/// The `state.json` `sessions` map: one entry per registry row. `children` lists the live
/// children (any harness); a session's grants are those of its current child only.
pub fn session_entries(
    registry: &[TrackedSession],
    children: &[LiveChild],
    ledger: &NetworkLedger,
) -> BTreeMap<String, SessionEntry> {
    let mut children_by_sid: HashMap<&str, &LiveChild> = HashMap::with_capacity(children.len());
    for c in children {
        children_by_sid.entry(c.session_id.as_str()).or_insert(c);
    }
    registry
        .iter()
        .map(|s| {
            let child = children_by_sid.get(s.session_id.as_str()).copied();
            (s.session_id.clone(), session_entry(s, child, ledger))
        })
        .collect()
}

/// One registry row's `state.json` entry. It reads the ledger only through `child` (its
/// grants and whether it is confirmed) and through whether this relay spawned the session
/// ([`NetworkLedger::note_spawn`]), so a row with no child changes only with the row itself
/// or a first spawn.
pub fn session_entry(
    s: &TrackedSession,
    child: Option<&LiveChild>,
    ledger: &NetworkLedger,
) -> SessionEntry {
    let reason = unknown_reason(s, child, ledger);
    let session_grants = match (reason, child) {
        (None, Some(c)) => ledger
            .grants_for(&(c.session_id.clone(), c.generation))
            .to_vec(),
        _ => Vec::new(),
    };
    let pane = (s.mode == SessionMode::Ui).then(|| PaneHandle {
        kind: PaneKind::SessionPage,
        path: format!("/session/{}", s.session_id),
    });
    SessionEntry {
        harness: s.harness,
        space: s.space.clone(),
        mode: s.mode,
        live: child.is_some(),
        pane,
        network: SessionNetwork {
            posture: NetworkPosture::Unknown,
            session_grants,
            grants_known: reason.is_none(),
            unknown_reason: reason,
        },
        topic: s.topic.clone(),
        state: Some(s.state),
        created_at_ms: s.created_at_ms,
        node_id: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astrolabe_protocol::SessionPhase;
    use std::path::PathBuf;

    fn pi(sid: &str, generation: u64, pid: u32) -> LiveChild {
        LiveChild {
            session_id: sid.into(),
            generation,
            harness: HarnessKind::Pi,
            pid,
        }
    }

    fn claude(sid: &str, generation: u64, pid: u32) -> LiveChild {
        LiveChild {
            harness: HarnessKind::ClaudeCode,
            ..pi(sid, generation, pid)
        }
    }

    fn key(sid: &str, generation: u64) -> ChildKey {
        (sid.into(), generation)
    }

    fn grant(host: &str) -> SessionGrant {
        SessionGrant {
            host: host.into(),
            approval_id: format!("eg_{host}"),
            granted_at_ms: 1,
        }
    }

    fn row(sid: &str, harness: HarnessKind, mode: SessionMode) -> TrackedSession {
        TrackedSession {
            mode,
            ..TrackedSession::new(sid, harness, PathBuf::from("/x"))
        }
    }

    #[test]
    fn attribute_peer_takes_only_the_exact_live_pi_child() {
        let children = vec![
            pi("pi-a", 1, 100),
            pi("pi-b", 2, 200),
            claude("cc-c", 3, 300),
        ];
        let none = HashSet::new();
        let ended_a: HashSet<ChildKey> = [key("pi-a", 1)].into();
        // (case, peer pid, ended pairs, expected attribution)
        type Case<'a> = (
            &'a str,
            Option<u32>,
            &'a HashSet<ChildKey>,
            Option<ChildKey>,
        );
        let cases: &[Case] = &[
            ("exact Pi child", Some(100), &none, Some(key("pi-a", 1))),
            (
                "second Pi child picked",
                Some(200),
                &none,
                Some(key("pi-b", 2)),
            ),
            ("a descendant pid", Some(101), &none, None),
            ("a Claude Code child", Some(300), &none, None),
            ("an ended life", Some(100), &ended_a, None),
            ("pid zero", Some(0), &none, None),
            ("no peer pid", None, &none, None),
        ];
        for (name, peer, ended, want) in cases {
            assert_eq!(&attribute_peer(*peer, &children, ended), want, "{name}");
        }
    }

    #[test]
    fn ledger_grants_only_to_the_current_unended_child() {
        let mut l = NetworkLedger::default();
        assert_eq!(
            l.grant(&key("pi-a", 1), Some(1), grant("a.example")),
            Ok(true)
        );
        // Same host again: listed once, and the second call did not list it.
        let again = SessionGrant {
            approval_id: "eg_again".into(),
            ..grant("a.example")
        };
        assert_eq!(l.grant(&key("pi-a", 1), Some(1), again), Ok(false));
        assert_eq!(l.grants_for(&key("pi-a", 1)).len(), 1);
        // Revoking the backer leaves the listed grant alone.
        let k = key("pi-a", 1);
        assert_eq!(l.revoke(&k, "eg_again"), Revoked::BackerDropped);
        assert_eq!(l.revoke(&key("pi-a", 2), "eg_a.example"), Revoked::NotFound);
        assert_eq!(l.grants_for(&k).len(), 1);
        assert_eq!(l.revoke(&k, "eg_a.example"), Revoked::Removed);
        assert!(l.grants_for(&k).is_empty());
        let backer = |id: &str| SessionGrant {
            approval_id: id.into(),
            ..grant("a.example")
        };
        // A listed grant whose allow failed passes to a backer, and on down the chain.
        l.grant(&k, Some(1), grant("a.example")).unwrap();
        assert_eq!(l.grant(&k, Some(1), backer("eg_b")), Ok(false));
        assert_eq!(l.grant(&k, Some(1), backer("eg_c")), Ok(false));
        assert_eq!(l.revoke(&k, "eg_a.example"), Revoked::HandedOver);
        assert_eq!(l.grants_for(&k)[0].approval_id, "eg_b");
        assert_eq!(l.revoke(&k, "eg_b"), Revoked::HandedOver);
        assert_eq!(l.grants_for(&k)[0].approval_id, "eg_c");
        assert_eq!(l.revoke(&k, "eg_c"), Revoked::Removed);
        // A backer delivered while the listed answer is in flight takes over the listing,
        // so the listed answer's failure leaves the host listed.
        l.grant(&k, Some(1), grant("a.example")).unwrap();
        assert_eq!(l.grant(&k, Some(1), backer("eg_d")), Ok(false));
        assert!(l.delivered(&k, "eg_d"));
        assert!(l.backers[&k].is_empty());
        assert_eq!(l.grants_for(&k)[0].approval_id, "eg_d");
        assert_eq!(l.revoke(&k, "eg_a.example"), Revoked::NotFound);
        assert_eq!(l.grants_for(&k).len(), 1);
        // A delivered listed grant drops its host's backers; their failure changes nothing.
        assert_eq!(l.grant(&k, Some(1), backer("eg_f")), Ok(false));
        assert!(!l.delivered(&k, "eg_d"));
        assert!(l.backers[&k].is_empty());
        assert_eq!(l.revoke(&k, "eg_f"), Revoked::NotFound);
        assert_eq!(l.grants_for(&k)[0].approval_id, "eg_d");
        assert_eq!(l.revoke(&k, "eg_d"), Revoked::Removed);
        // Ending the life drops its backers; a late revoke adds nothing back.
        l.grant(&k, Some(1), grant("a.example")).unwrap();
        assert_eq!(l.grant(&k, Some(1), backer("eg_e")), Ok(false));
        l.end(&k);
        assert!(!l.backers.contains_key(&k));
        assert_eq!(l.revoke(&k, "eg_e"), Revoked::NotFound);
        assert!(!l.backers.contains_key(&k));
        // Reopen the life so the checks below start from a clean ledger.
        l.ended.remove(&k);
        l.grant(&key("pi-a", 1), Some(1), grant("a.example")).unwrap();
        // A newer child is current: the old life's grant is refused.
        assert_eq!(
            l.grant(&key("pi-a", 1), Some(2), grant("b.example")),
            Err(GrantRefused::NotCurrent)
        );
        assert_eq!(
            l.grant(&key("pi-a", 1), None, grant("b.example")),
            Err(GrantRefused::NotCurrent)
        );
        l.end(&key("pi-a", 1));
        assert!(l.grants_for(&key("pi-a", 1)).is_empty());
        // An ended life records nothing, even while the runtime still names it current.
        assert_eq!(
            l.grant(&key("pi-a", 1), Some(1), grant("c.example")),
            Err(GrantRefused::Ended)
        );
        assert!(l.grants_for(&key("pi-a", 1)).is_empty());
    }

    #[test]
    fn a_confirmation_holds_for_one_child_life_only() {
        let row = row("pi-a", HarnessKind::Pi, SessionMode::Ui);
        let first = pi("pi-a", 1, 10);
        let second = pi("pi-a", 2, 11);
        let mut l = NetworkLedger::default();
        let reason = |l: &NetworkLedger, c: &LiveChild| unknown_reason(&row, Some(c), l);
        assert_eq!(reason(&l, &first), Some(UnknownReason::SandboxUnconfirmed));
        l.confirm(&key("pi-a", 1));
        assert_eq!(reason(&l, &first), None);
        // The next child is a new life: unconfirmed until it asks.
        assert_eq!(reason(&l, &second), Some(UnknownReason::SandboxUnconfirmed));
        // An ended life loses its confirmation and cannot get it back.
        l.end(&key("pi-a", 1));
        l.confirm(&key("pi-a", 1));
        assert_eq!(reason(&l, &first), Some(UnknownReason::SandboxUnconfirmed));
        // No live child: nothing to confirm.
        assert_eq!(unknown_reason(&row, None, &l), None);
    }

    #[test]
    fn clear_all_drops_every_life_and_end_drops_only_its_own() {
        let mut l = NetworkLedger::default();
        l.grant(&key("pi-a", 1), Some(1), grant("a.example"))
            .unwrap();
        l.grant(&key("pi-a", 1), Some(1), grant("b.example"))
            .unwrap();
        l.grant(&key("pi-b", 4), Some(4), grant("c.example"))
            .unwrap();
        assert_eq!((l.held_for("pi-a"), l.held_for("pi-b")), (2, 1));
        l.end(&key("pi-b", 4));
        assert_eq!((l.held_for("pi-a"), l.held_for("pi-b")), (2, 0));
        l.clear_all();
        assert_eq!(l.held_for("pi-a"), 0);
    }

    #[test]
    fn ending_one_life_leaves_the_others_and_drops_older_ended_pairs() {
        let mut l = NetworkLedger::default();
        l.grant(&key("pi-a", 1), Some(1), grant("a.example"))
            .unwrap();
        l.grant(&key("pi-b", 5), Some(5), grant("b.example"))
            .unwrap();
        l.end(&key("pi-a", 1));
        assert_eq!(l.grants_for(&key("pi-b", 5)).len(), 1);
        l.end(&key("pi-a", 3));
        assert!(!l.ended().contains(&key("pi-a", 1)));
        assert!(l.ended().contains(&key("pi-a", 3)));
        // An older Ended arriving late does not drop the newer pair.
        l.end(&key("pi-a", 2));
        assert!(l.ended().contains(&key("pi-a", 3)));
        // Pruned with its registry row.
        l.prune(&HashSet::from(["pi-b"]));
        assert!(l.ended().iter().all(|(s, _)| s == "pi-b"));
    }

    #[test]
    fn session_entries_say_what_is_known_and_why_not() {
        let mut l = NetworkLedger::new(["pi-old".to_string(), "pi-back".to_string()]);
        l.note_spawn("pi-back");
        // pi-a and pi-back have had an attributed ask from their current child; pi-empty's
        // child has not, and pi-a's confirmation of an older life does not carry over.
        l.confirm(&key("pi-a", 2));
        l.confirm(&key("pi-back", 5));
        l.confirm(&key("pi-empty", 2));
        l.grant(&key("pi-a", 2), Some(2), grant("a.example"))
            .unwrap();
        l.grant(&key("pi-a", 1), Some(1), grant("stale.example"))
            .unwrap();
        let registry = vec![
            row("pi-a", HarnessKind::Pi, SessionMode::Ui),
            row("pi-empty", HarnessKind::Pi, SessionMode::Ui),
            row("cc-c", HarnessKind::ClaudeCode, SessionMode::Ui),
            row("pi-term", HarnessKind::Pi, SessionMode::Terminal),
            row("cc-term", HarnessKind::ClaudeCode, SessionMode::Terminal),
            row("pi-old", HarnessKind::Pi, SessionMode::Ui),
            row("pi-back", HarnessKind::Pi, SessionMode::Detached),
            row("pi-new", HarnessKind::Pi, SessionMode::Ui),
        ];
        let children = vec![
            pi("pi-a", 2, 10),
            pi("pi-empty", 3, 11),
            claude("cc-c", 4, 12),
            pi("pi-back", 5, 13),
        ];
        let e = session_entries(&registry, &children, &l);
        let net = |sid: &str| &e[sid].network;

        assert_eq!(
            net("pi-a").session_grants,
            vec![grant("a.example")],
            "only the current child's grants"
        );
        assert!(net("pi-a").grants_known);
        assert_eq!(net("pi-a").posture, NetworkPosture::Unknown);
        assert!(e["pi-a"].live);
        assert_eq!(
            e["pi-a"].pane.as_ref().map(|p| p.path.as_str()),
            Some("/session/pi-a")
        );

        assert_eq!(
            net("pi-empty").unknown_reason,
            Some(UnknownReason::SandboxUnconfirmed),
            "a live Pi child with no ask yet: its sandbox is unconfirmed"
        );
        assert!(!net("pi-empty").grants_known && net("pi-empty").session_grants.is_empty());
        assert_eq!(
            net("cc-c").unknown_reason,
            Some(UnknownReason::NotSandboxed)
        );
        assert!(!net("cc-c").grants_known);

        assert_eq!(
            net("pi-term").unknown_reason,
            Some(UnknownReason::InTerminal)
        );
        assert_eq!(
            net("cc-term").unknown_reason,
            Some(UnknownReason::InTerminal),
            "terminal wins"
        );
        assert!(e["pi-term"].pane.is_none());

        assert_eq!(
            net("pi-old").unknown_reason,
            Some(UnknownReason::RelayRestarted)
        );
        assert!(!e["pi-old"].live);
        assert!(net("pi-back").grants_known, "spawned since restart: known");
        assert!(e["pi-back"].pane.is_none(), "detached has no pane");
        assert!(
            net("pi-new").grants_known,
            "registered this life, never spawned: known, empty"
        );
        assert!(net("pi-new").session_grants.is_empty());
        assert_eq!(e.len(), registry.len());
    }

    #[test]
    fn session_entries_carry_topic_state_and_start_time() {
        let mut named = row("cc-a", HarnessKind::ClaudeCode, SessionMode::Ui);
        named.topic = Some("Fix the login test".into());
        named.state = SessionPhase::Working;
        named.created_at_ms = 42;
        let registry = vec![named, row("pi-b", HarnessKind::Pi, SessionMode::Terminal)];
        let l = NetworkLedger::new(Vec::<String>::new());
        let e = session_entries(&registry, &[claude("cc-a", 1, 10)], &l);
        assert_eq!(e["cc-a"].topic.as_deref(), Some("Fix the login test"));
        assert_eq!(e["cc-a"].state, Some(SessionPhase::Working));
        assert_eq!(e["cc-a"].created_at_ms, 42);
        assert_eq!(e["pi-b"].topic, None, "no prompt yet: no topic");
        assert_eq!(e["pi-b"].state, Some(SessionPhase::Starting));
        let v = serde_json::to_value(&e["cc-a"]).unwrap();
        assert_eq!(v["state"], "working");
        assert_eq!(v["createdAtMs"], 42);
        assert!(
            serde_json::to_value(&e["pi-b"])
                .unwrap()
                .get("topic")
                .is_none()
        );
    }

    /// Task 2a: the relay keeps a child's pid from being reused until it marks the child
    /// exited, because a child whose stdout hit EOF stays a zombie while its `Child` is held
    /// and not waited on. Pins that property of the process runtime.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_exited_child_keeps_its_pid_until_it_is_reaped() {
        use tokio::io::AsyncReadExt;
        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("spawn sh");
        let pid = child.id().expect("pid") as i32;
        let mut out = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut out)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        // SAFETY: kill with signal 0 only checks that the pid exists; it sends nothing.
        let exists = unsafe { libc::kill(pid, 0) } == 0;
        assert!(
            exists,
            "pid {pid} was reaped while its Child was still held"
        );
        let status = child.wait().await.expect("wait");
        assert!(status.success());
        // SAFETY: as above.
        let after = unsafe { libc::kill(pid, 0) } == 0;
        assert!(!after, "pid {pid} still exists after wait");
    }
}
