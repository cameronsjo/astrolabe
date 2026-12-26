//! FORK(astrolabe-queue): the Work queue pane (`defaults/mods/astrolabe-queue`, Linear CAM-2388,
//! screen 10): the tracker line, a count chip per state, Ready rows with a button per harness,
//! "Write the spec first" on a task that needs one, an in-progress row linked to its agent and an
//! in-review row linked to its PR.

use super::fork_needs_you::{astrolabe_layout, draw_with};
use super::*;

const TASKS: &str = "[\
{id:'CAM-41', title:'Group asks by repo', state:'ready', needsSpec:false, pr:null},\
{id:'CAM-30', title:'Follow links between notes', state:'ready', needsSpec:true, pr:null},\
{id:'CAM-29', title:'Fix the token refresh race', state:'in_progress', needsSpec:false, pr:null},\
{id:'CAM-21', title:'Tidy the mod docs', state:'in_review', needsSpec:false, pr:{number:210, url:'https://github.com/o/r/pull/210'}}]";

/// A queue pane on project herdr-app. Agent `t1` (blocked) works CAM-29 and `t2` (done) CAM-21.
fn queue(cx: &mut TestAppContext, setup: &str) -> String {
    cx.update(herdr_shell::init);
    let setup = format!("this.project = 'herdr-app'; this.folder = '/fixture/herdr-app'; {setup}");
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-queue", json!({}), 268, &setup, |values| {
        astrolabe_layout(values);
        // No tracker command runs in the test: the setup fills the pane.
        values.insert("checking".into(), json!(true));
        for item in values.get_mut("agents").unwrap().as_array_mut().unwrap() {
            if item["address"] == "t1" {
                item["tab_name"] = json!("CAM-29 auth-fix");
                item["app"] = json!("claude-code");
            } else if item["address"] == "t2" {
                item["tab_name"] = json!("CAM-21 docs-pass");
                item["app"] = json!("codex");
            }
        }
    });
    tree
}

const FILLED: &str = "this.config = {tracker:'Linear', list:['q'], start:null, factory:null}; this.tasks = ";

#[gpui::test]
fn the_queue_shows_the_tracker_chips_and_a_row_per_task(cx: &mut TestAppContext) {
    let tree = queue(cx, &format!("{FILLED}{TASKS};"));
    for want in [
        "\"Queue\"", "4 open · herdr-app, from Linear", "queue-next", "\"Start next\"", "\"Ready 2\"", "\"In progress 1\"", "\"In review 1\"",
        "\"Task\"", "\"Title\"", "\"State\"", "\"Hand to\"",
        "\"CAM-41\"", "\"Group asks by repo\"", "queue-row-CAM-41-claude", "queue-row-CAM-41-pi", "queue-row-CAM-41-codex",
        "\"Ready · needs a spec\"", "queue-row-CAM-30-spec", "\"Write the spec first\"",
        "\"In progress · needs you\"", "queue-row-CAM-29-agent", "\"auth-fix · Claude Code\"",
        "\"In review\"", "queue-row-CAM-21-pr", "\"PR 210 · docs-pass · Codex\"",
    ] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    // Factory has no pane yet (CAM-2364): no button unless queue.json names a command for it.
    for gone in ["factory", "Factory", "queue-row-CAM-30-claude", "queue-row-CAM-29-claude", "Close"] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
}

#[gpui::test]
fn a_chip_filters_the_rows_and_factory_shows_when_configured(cx: &mut TestAppContext) {
    let tree = queue(cx, &format!("{FILLED}{TASKS}; this.only = 'in_review'; this.config.factory = ['f', '{{id}}'];"));
    assert!(tree.contains("queue-row-CAM-21"), "{tree}");
    assert!(!tree.contains("queue-row-CAM-41"), "{tree}");
    let all = queue(cx, &format!("{FILLED}{TASKS}; this.config.factory = ['f', '{{id}}'];"));
    assert!(all.contains("queue-row-CAM-41-factory"), "{all}");
    assert!(!all.contains("queue-row-CAM-30-factory"), "a task that needs a spec gets only the spec button: {all}");
}

#[gpui::test]
fn the_queue_says_how_to_set_up_a_tracker_and_shows_a_failed_read(cx: &mut TestAppContext) {
    // What a read that finds no queue.json leaves (this copy reads nothing).
    let bare = queue(cx, "this.missing = true;");
    for want in ["queue-setup", "No tracker on this Mac yet.", "/fixture/app/astrolabe/queue.json"] {
        assert!(bare.contains(want), "missing {want}: {bare}");
    }
    let failed = queue(cx, "this.config = {tracker:'Linear', list:['q']}; this.error = 'The tracker command failed: no key';");
    assert!(failed.contains("The tracker command failed: no key"), "{failed}");
}
