//! FORK(astrolabe-cost): the Cost pane (`defaults/mods/astrolabe-cost`, Linear CAM-2386): spend
//! today against the daily line, the rate-limit pace with its reset time, the fullest context,
//! and one row per session, drawn from the labels a harness's status line sets and the ledger the
//! background copy keeps. What no harness reports reads as a dash, never a zero.

use super::fork_needs_you::draw_with;
use super::*;

/// The lines of the subtree that opens with element id `id`, up to the next sibling at its depth.
fn subtree<'a>(tree: &'a str, id: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = tree.lines().collect();
    let at = lines.iter().position(|l| l.contains(&format!("\"{id}\""))).unwrap_or_else(|| panic!("no element {id}: {tree}"));
    let indent = |l: &str| l.len() - l.trim_start().len();
    let depth = indent(lines[at]);
    let mut out = vec![lines[at]];
    out.extend(lines[at + 1..].iter().take_while(|l| indent(l) > depth));
    out
}

fn in_an_hour() -> String {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() + 3600).to_string()
}

#[gpui::test]
fn the_cost_pane_shows_spend_pace_context_and_a_row_per_session(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let setup = r#"const _d = new Date(); const _day = `${_d.getFullYear()}-${String(_d.getMonth() + 1).padStart(2, "0")}-${String(_d.getDate()).padStart(2, "0")}`; setShared("astrolabe.cost.ledger", {v:1, day:_day, closed:0, yesterday:9.5, seen:{t1:{base:0, last:3.1}}}); setShared("astrolabe.cost.dailyLine", 40);"#;
    let reset = in_an_hour();
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-cost", json!({"view":"pane"}), 268, setup, |values| {
        let terminals = values.get_mut("terminals").unwrap();
        terminals[0]["labels"] = json!({"context_pct":"42", "cost_usd":"3.10", "limit_pct":"72", "limit_reset": reset});
        terminals[1]["labels"] = json!({"context_pct":"86"});
    });
    for want in [
        "\"Spend today\"", "\"$3.10\"", "\"Yesterday $9.50.\"", "\"Daily line $\"",
        "\"Rate-limit pace · Pi\"", "\"72%\"", "Of this window. Resets ",
        "\"Fullest context\"", "\"86%\"", "\"Remote task · Pi\"",
        "\"Session\"", "\"Harness\"", "\"Context used\"", "\"Today\"", "\"Helpers\"",
        "cost-row-t1", "cost-row-t2", "\"Build\"", "\"42%\"",
    ] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    // t2 reports context but no spend: its Today is a dash.
    let row = |id: &str| subtree(&tree, id).join("\n");
    assert!(row("cost-row-t2").contains("\"–\""), "{}", row("cost-row-t2"));
    assert!(!row("cost-row-t2").contains("$0.00"), "{}", row("cost-row-t2"));
    assert!(!tree.contains("Factory"), "no Factory row until the Factory pane exists: {tree}");
}

#[gpui::test]
fn the_cost_pane_shows_dashes_when_no_harness_reports(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-cost", json!({"view":"pane"}), 268, "", |_| {});
    for want in ["\"No harness reports a rate limit.\"", "\"No harness reports context.\"", "\"Usage\"", "\"No spend reported\"", "report no usage\"", "\"Show them\""] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    for gone in ["cost-row-t1", "\"0%\"", "\"$0.00\"", "Yesterday"] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
}

/// FORK(spend): what the stub `spendHistory` answers (src/mods/render_tests.rs).
pub(super) fn history() -> HostValue {
    let sum = |key: &str, label: &str, cost: Value, unpriced: u64| {
        json!({"key": key, "label": label, "turns": 12, "input": 1200, "output": 950, "cacheRead": 4_500_000, "cacheWrite": 120_000, "cost": cost, "estimated": true, "unpriced": unpriced})
    };
    crate::mods::to_host(&json!({
        "groups": [sum("a1", "herdr-app", json!(7.5), 0), sum("b2", "dotfiles", Value::Null, 12)],
        "total": sum("", "", json!(7.5), 12), "more": 0, "prices": "2026-12-24", "reading": 42, "skipped": 0, "unreadable": 0,
    }))
}

/// FORK(spend): the history under the sessions (#443), with nothing reported by a label.
#[gpui::test]
fn the_cost_pane_shows_the_history_without_any_label(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    // One description is drawn here: ask for the sums before it, as the first render does.
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-cost", json!({"view":"pane"}), 268, "this.load(cx);", |_| {});
    for want in [
        "\"History\"", "\"24 hours\"", "\"All time\"", "\"PR\"", "\"Model\"", "\"New in\"", "\"Cached\"", "\"To cache\"",
        "cost-history-a1", "\"herdr-app\"", "\"1.2K\"", "\"4.5M\"", "\"~$7.50\"", "cost-history-total", "\"~$7.50+\"", "\"Total so far\"", "42% done. Sums are partial until then.",
    ] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    let row = subtree(&tree, "cost-history-b2").join("\n");
    assert!(row.contains("\"–\"") && !row.contains('$'), "no price is a dash: {row}");
}

/// FORK(spend) #633: with no row to show, what is missing is still told.
#[gpui::test]
fn the_history_tells_of_missing_transcripts_with_no_rows(cx: &mut TestAppContext) {
    cx.update(herdr_shell::init);
    let setup = r#"this.load = () => {}; this.shown = {range: this.range, by: this.by};
        this.history = {groups: [], total: {turns: 0, cost: null}, more: 0, prices: "", reading: null, skipped: 12, unreadable: 3};"#;
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-cost", json!({"view":"pane"}), 268, setup, |_| {});
    for want in ["No turns recorded in this range.", "3 transcripts can't be read, so what they cost is missing.", "12 older transcripts are not read"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("cost-history-table"), "{tree}");
}
