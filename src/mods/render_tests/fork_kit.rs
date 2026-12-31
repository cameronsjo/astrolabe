//! FORK(mod-kit): `import { … } from "astrolabe"` in the app's own runtime: the starter pane, drawn
//! from the kit, as shipped and as someone's own copy of it.

use super::fork_needs_you::draw_with;
use super::*;

const BRANCHES: &str = "const hour = 3600000, now = Date.now(); this.reads.at = now; this.reads.value = [\
{ name: 'main', at: now - 2 * hour, here: true, subject: 'Fix the clock' },\
{ name: 'add-search', at: now - 50 * hour, here: false, subject: 'Search in every pane' }];";

fn starter(cx: &mut TestAppContext, setup: &str) -> String {
    cx.update(herdr_shell::init);
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-starter", json!({}), 268, setup, |values| {
        values.insert("checking".into(), json!(true));
    });
    tree
}

#[gpui::test]
fn the_starter_is_drawn_from_the_kit(cx: &mut TestAppContext) {
    let tree = starter(cx, BRANCHES);
    for want in ["\"Branches\"", "\"project\"", "starter-newest", "starter-name", "\"Fetch\"", "starter-main", "\"checked out\"", "\"2h ago\"", "starter-add-search", "\"2d ago\""] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("Fix the clock"), "a row opens when it is picked: {tree}");
    let open = starter(cx, &format!("{BRANCHES} this.items('main').find((x) => x?.key === 'open').run();"));
    assert!(open.contains("Fix the clock"), "{open}");
    let filtered = starter(cx, &format!("{BRANCHES} this.filter.keep(this.folder); this.filter.words = 'zzz';"));
    assert!(filtered.contains("filter-none") && !filtered.contains("starter-main"), "{filtered}");
}

#[gpui::test]
fn the_starter_says_when_a_folder_has_no_branches_or_they_cannot_be_read(cx: &mut TestAppContext) {
    let empty = starter(cx, "this.reads.at = Date.now(); this.reads.value = [];");
    assert!(empty.contains("No branches yet"), "{empty}");
    let failed = starter(cx, "this.reads.report(new Error('not a git repository'));");
    for want in ["The branches couldn't be read.", "\"Try again\"", "\"Details\""] {
        assert!(failed.contains(want), "missing {want}: {failed}");
    }
    // A fetch that fails says so there too: its button stays at the top.
    for rows in ["this.reads.at = Date.now(); this.reads.value = [];", "this.reads.report(new Error('no'));"] {
        let fetch = starter(cx, &format!("{rows} this.fetches.report(new Error('no remote'));"));
        assert!(fetch.contains("The fetch didn't work."), "{fetch}");
    }
}

/// `mod.clone` gives a copy that is a mod of its own and still finds the kit.
#[test]
fn a_clone_of_the_starter_names_itself() {
    let staged = Staged::new();
    let mods = staged.0.join("mods");
    clone_mod_at(&mods, "astrolabe-starter", "my-pane").unwrap();
    let main = std::fs::read_to_string(mods.join("my-pane/main.js")).unwrap();
    assert!(main.contains("mod: \"my-pane\"") && main.contains("from \"astrolabe\";"), "{main}");
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(mods.join("my-pane/mod.json")).unwrap()).unwrap();
    assert_eq!(meta["palette"][0]["args"]["mod"], "my-pane");
}
