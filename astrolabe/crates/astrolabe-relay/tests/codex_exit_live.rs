//! A directly spawned Codex child that exits mid-turn still gets its held turn diff posted.
//! Alone in its binary because it sets `PATH`: the relay looks `codex` up there.

use astrolabe_protocol::RelayEvent;
use astrolabe_relay::event_log::EventBus;
use astrolabe_relay::runtime::{HarnessBins, SessionRuntime, SpawnPlan};
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

#[test]
fn a_spawned_codex_child_that_exits_mid_turn_posts_its_turn_diff_once() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("codex-exit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let codex = dir.join("codex");
    std::fs::write(
        &codex,
        r#"#!/bin/sh
echo '{"method":"turn/diff/updated","params":{"turnId":"t1","diff":"+one"}}'
echo '{"method":"turn/diff/updated","params":{"turnId":"t1","diff":"+one +two"}}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    // SAFETY: this is the binary's only test and no runtime thread exists yet.
    unsafe { std::env::set_var("PATH", &dir) };

    let rt = tokio::runtime::Runtime::new().unwrap();
    let diffs = rt.block_on(async {
        let (notice_tx, mut notice_rx) = mpsc::unbounded_channel();
        let mut runtime = SessionRuntime::new(HarnessBins::default(), notice_tx);
        let events_tx = EventBus::new(64);
        let mut ev_rx = events_tx.subscribe("cx-exit");
        let _writer = runtime
            .ensure_session(
                "cx-exit",
                dir.clone(),
                SpawnPlan::default(),
                events_tx,
                None,
                Arc::new(AtomicU64::new(0)),
                Arc::new(Mutex::new(HashSet::new())),
            )
            .unwrap();
        // The only notice this child causes is its end, sent after everything it posted.
        tokio::time::timeout(Duration::from_secs(10), notice_rx.recv())
            .await
            .expect("the child's end was reported");
        let mut diffs = Vec::new();
        while let Ok(ev) = ev_rx.try_recv() {
            if let RelayEvent::SystemNotice {
                subtype, detail, ..
            } = &ev.event
                && subtype == "turn_diff"
            {
                diffs.push(detail.clone().unwrap_or_default());
            }
        }
        diffs
    });
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(diffs, ["+one +two"]);
}
