//! `state.json`'s `sessions` map kept entry by entry, so a state change costs the rows it
//! touched rather than every session the relay ever made. The file's bytes are the same as
//! serializing the whole snapshot at once (`approvals::state_bytes`); a test holds them to
//! that.

use crate::network::{LiveChild, NetworkLedger, session_entry};
use crate::sessions::{SessionManager, pretty_nested};
use crate::writer::Part;
use astrolabe_protocol::{SessionEntry, StateSnapshot};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

/// Where the `sessions` map sits in a pretty-printed snapshot whose map is empty. Only a
/// top-level key starts a line with two spaces and a quote, and a JSON string holds no raw
/// newline, so this occurs once.
const EMPTY_SESSIONS: &[u8] = b"\n  \"sessions\": {}";

#[derive(Debug, Default)]
pub struct SessionEntries {
    /// By id (the map's order): the entry and its bytes as they sit inside the map, from
    /// the newline before it.
    entries: BTreeMap<String, (SessionEntry, Arc<[u8]>)>,
    /// The sessions that had a live child at the last update. A child's entry reads the
    /// ledger and the runtime, which change without touching the registry row, so these
    /// are rebuilt every time.
    with_child: HashSet<String>,
    /// Rows whose entry failed to serialize, tried again at the next update.
    failed: HashSet<String>,
}

impl SessionEntries {
    /// Rebuilds the entries of the rows in `changed` and of every session with a live
    /// child now or at the last update, and drops those of rows that are gone. True when an
    /// entry was added, changed or dropped. Any other entry is a function of its row alone
    /// (`network::session_entry`), so it stands. An entry that fails to serialize keeps its
    /// old bytes and fails the update, so the file is not written without it.
    pub fn update(
        &mut self,
        sessions: &SessionManager,
        mut changed: HashSet<String>,
        children: &[LiveChild],
        ledger: &NetworkLedger,
    ) -> serde_json::Result<bool> {
        let now: HashSet<String> = children.iter().map(|c| c.session_id.clone()).collect();
        changed.extend(std::mem::take(&mut self.with_child));
        changed.extend(now.iter().cloned());
        changed.extend(std::mem::take(&mut self.failed));
        self.with_child = now;
        let mut any = false;
        let mut error = None;
        for id in changed {
            let Some(row) = sessions.get(&id) else {
                any |= self.entries.remove(&id).is_some();
                continue;
            };
            let child = children.iter().find(|c| c.session_id == id);
            let entry = session_entry(row, child, ledger);
            if self.entries.get(&id).is_some_and(|(old, _)| *old == entry) {
                continue;
            }
            match entry_bytes(&id, &entry) {
                Ok(bytes) => {
                    self.entries.insert(id, (entry, bytes));
                    any = true;
                }
                Err(e) => {
                    self.failed.insert(id);
                    error = Some(e);
                }
            }
        }
        match error {
            Some(e) => Err(e),
            None => Ok(any),
        }
    }

    /// The whole map, as `StateSnapshot::sessions` holds it.
    pub fn map(&self) -> BTreeMap<String, SessionEntry> {
        self.entries
            .iter()
            .map(|(id, (entry, _))| (id.clone(), entry.clone()))
            .collect()
    }

    /// `state.json`'s pieces: `head` (a snapshot whose `sessions` is empty) with the kept
    /// entries, shared, in its `sessions` map.
    pub fn file_parts(&self, head: &StateSnapshot) -> std::io::Result<Vec<Part>> {
        debug_assert!(head.sessions.is_empty());
        let mut head_bytes = crate::approvals::state_bytes(head)?;
        if self.entries.is_empty() {
            return Ok(vec![Part::Owned(head_bytes)]);
        }
        let at = head_bytes
            .windows(EMPTY_SESSIONS.len())
            .position(|w| w == EMPTY_SESSIONS)
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "state.json head has no empty sessions map",
                )
            })?;
        let mut tail = b"\n  }".to_vec();
        tail.extend_from_slice(&head_bytes[at + EMPTY_SESSIONS.len()..]);
        head_bytes.truncate(at);
        head_bytes.extend_from_slice(b"\n  \"sessions\": {");
        let mut parts = Vec::with_capacity(self.entries.len() * 2 + 2);
        parts.push(Part::Owned(head_bytes));
        for (i, (_, bytes)) in self.entries.values().enumerate() {
            if i > 0 {
                parts.push(Part::Static(b","));
            }
            parts.push(Part::Shared(Arc::clone(bytes)));
        }
        parts.push(Part::Owned(tail));
        Ok(parts)
    }
}

/// One `"<id>": {…}` member of the map, indented as it sits in the file, after a newline.
fn entry_bytes(id: &str, entry: &SessionEntry) -> serde_json::Result<Arc<[u8]>> {
    let mut out = b"\n    ".to_vec();
    serde_json::to_writer(&mut out, id)?;
    out.extend_from_slice(b": ");
    let value = pretty_nested(entry, 2)?;
    // `pretty_nested` indents the first line too; a member's value follows its key.
    out.extend_from_slice(&value[4..]);
    Ok(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionState, TrackedSession};
    use astrolabe_protocol::{HarnessKind, SessionGrant};
    use std::path::PathBuf;

    /// The shared fixture's head (pending items, forms and flags), with `sessions`.
    fn snapshot(sessions: BTreeMap<String, SessionEntry>) -> StateSnapshot {
        let raw = include_str!("../../../tests/fixtures/state-sessions.json");
        let mut snap: StateSnapshot = serde_json::from_str(raw).unwrap();
        assert!(!snap.needs_you.is_empty() && !snap.forms.is_empty());
        snap.sessions = sessions;
        snap.acp_presets = Some(vec!["gemini".into()]);
        snap
    }

    fn row(id: &str, harness: HarnessKind, topic: Option<&str>) -> TrackedSession {
        let mut s = TrackedSession::new(id, harness, PathBuf::from("/w"));
        s.topic = topic.map(Into::into);
        s.state = SessionState::Exited;
        s
    }

    /// Kept entries give exactly the bytes of the whole snapshot serialized at once, also
    /// after rows change, go live, get grants and are dropped.
    #[test]
    fn the_file_is_byte_for_byte_the_whole_snapshot() {
        let mut mgr = SessionManager::default();
        let mut ledger = NetworkLedger::new(["pi-old".to_string()]);
        let mut cache = SessionEntries::default();
        let check = |mgr: &mut SessionManager, cache: &mut SessionEntries, ledger: &NetworkLedger, children: &[LiveChild]| {
            let changed = mgr.take_changed();
            cache.update(mgr, changed, children, ledger).unwrap();
            let want = crate::network::session_entries(&mgr.list(), children, ledger);
            assert_eq!(cache.map(), want);
            let head = snapshot(BTreeMap::new());
            assert_eq!(
                String::from_utf8(crate::writer::concat(&cache.file_parts(&head).unwrap())).unwrap(),
                String::from_utf8(crate::approvals::state_bytes(&snapshot(want)).unwrap()).unwrap()
            );
        };
        check(&mut mgr, &mut cache, &ledger, &[]);
        mgr.register(row("cc-1", HarnessKind::ClaudeCode, Some("quote \" and \\ and\nnewline ✓")));
        mgr.register(row("pi-old", HarnessKind::Pi, None));
        mgr.register(row("pi-2", HarnessKind::Pi, Some("b")));
        check(&mut mgr, &mut cache, &ledger, &[]);
        mgr.observe("cc-1", crate::phase::Observed::Spawning);
        let child = LiveChild {
            session_id: "pi-2".into(),
            generation: 1,
            harness: HarnessKind::Pi,
            pid: 9,
        };
        ledger.note_spawn("pi-2");
        check(&mut mgr, &mut cache, &ledger, std::slice::from_ref(&child));
        // A grant changes only the ledger: the child's entry is rebuilt anyway.
        ledger.confirm(&("pi-2".into(), 1));
        ledger
            .grant(
                &("pi-2".into(), 1),
                Some(1),
                SessionGrant {
                    host: "example.com".into(),
                    approval_id: "eg_1".into(),
                    granted_at_ms: 3,
                },
            )
            .unwrap();
        check(&mut mgr, &mut cache, &ledger, std::slice::from_ref(&child));
        // The child goes away: its entry is rebuilt once more, without it.
        check(&mut mgr, &mut cache, &ledger, &[]);
        mgr.forget_for_test("cc-1");
        check(&mut mgr, &mut cache, &ledger, &[]);
        let changed = mgr.take_changed();
        assert!(!cache.update(&mgr, changed, &[], &ledger).unwrap(), "nothing changed");
    }
}
