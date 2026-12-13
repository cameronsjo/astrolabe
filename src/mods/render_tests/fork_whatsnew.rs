//! FORK(app-update): What's new names a fork build "Astrolabe build N"
//! (`defaults/frame/whatsnew/fork.js`), drawn by the shipped frame in the real
//! runtime. The label rules are pinned in scripts/fork/release-notes.test.ts.

use super::*;

#[gpui::test]
fn whats_new_names_fork_builds_by_number(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let staged = Staged::new();
    let notes = json!([
        {"version":"0.1.21-fork-000412","date":"2026-12-13","items":[{"headline":"","detail":"Release notes in What's new (#421)","fixed":false,"media":[]}],"spotlight":false},
        {"version":"0.1.20","date":"2026-12-03","items":[{"headline":"","detail":"Upstream item","fixed":false,"media":[]}],"spotlight":false}
    ]);
    let mut update = updates("current", "current");
    update["notes"] = notes.clone();
    let mut p = props();
    p["notes"] = notes;
    let tree = describe(cx, &staged, "frame/whatsnew", true, p, update, None).unwrap();
    assert!(tree.contains("What's new in Astrolabe"), "{tree}");
    assert!(tree.contains("Astrolabe build 412") && tree.contains("Dec 13 · on Herdr 0.1.21"), "{tree}");
    // Not upstream's header (the raw version stays in an element id).
    assert!(!tree.contains("Herdr 0.1.21-fork"), "{tree}");
    assert!(tree.contains("Herdr 0.1.20"), "upstream's versions keep their name: {tree}");
}
