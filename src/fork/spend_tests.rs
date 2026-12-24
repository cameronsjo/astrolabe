//! FORK(spend): the spend ledger over transcripts on disk.

use super::*;

const T0: i64 = 1_765_454_400_000; // 2025-12-11T12:00:00Z

struct Desk {
    home: PathBuf,
}

impl Desk {
    fn new(name: &str) -> Self {
        let home = crate::test_tmp().join(format!("herdr-spend-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        Self { home: home.canonicalize().unwrap() }
    }

    fn claude(&self, rel: &str) -> PathBuf {
        let path = self.home.join(".claude/projects/-work-app").join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        path
    }

    fn open(&self) -> Ledger {
        Ledger::open(self.home.join("ledger")).unwrap()
    }

    fn found(&self) -> Vec<Source> {
        sources(&SourceRoots { home: Some(self.home.clone()), relay_state_dir: None }, &[])
            .into_iter()
            .filter(|s| s.path.starts_with(&self.home))
            .collect()
    }

    /// Scans as if every file had been quiet for `quiet` ms.
    fn scan(&self, ledger: &mut Ledger, quiet: i64) -> Scan {
        ledger.scan(self.found(), now_ms() + quiet, SCAN_BYTES).unwrap()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn append(path: &Path, lines: &[Value]) {
    let mut file = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
}

fn user(text: &str) -> Value {
    json!({"type": "user", "sessionId": "s1", "cwd": "/work/app", "gitBranch": "fix", "timestamp": "2025-12-11T12:00:00.000Z", "message": {"role": "user", "content": text}})
}

fn tool_result() -> Value {
    json!({"type": "user", "sessionId": "s1", "cwd": "/work/app", "gitBranch": "fix", "timestamp": "2025-12-11T12:00:00.000Z", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "x", "content": "ok"}]}})
}

fn said(id: &str, output: u64, stop: &str) -> Value {
    json!({"type": "assistant", "sessionId": "s1", "cwd": "/work/app", "gitBranch": "fix", "timestamp": "2025-12-11T12:00:00.000Z",
        "message": {"id": id, "model": "claude-opus-5-6", "stop_reason": stop,
            "usage": {"input_tokens": 1000, "output_tokens": output, "cache_read_input_tokens": 100_000, "cache_creation_input_tokens": 2000,
                "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 2000}}}})
}

/// Dollars of one `said` message on Opus 5.6: $4 in, $8 hour write, $0.20 read, $20 out.
fn price(output: u64) -> f64 {
    (1000.0 * 4.0 + 2000.0 * 8.0 + 100_000.0 * 0.2 + output as f64 * 20.0) / 1e6
}

fn near(a: Option<f64>, b: f64) {
    assert!(a.is_some_and(|a| (a - b).abs() < 1e-9), "{a:?} is not {b}");
}

#[test]
fn a_turn_is_one_row_with_each_message_counted_once() {
    let desk = Desk::new("turn");
    let path = desk.claude("s1.jsonl");
    // One message is written as a line per block, each with the usage so far.
    append(&path, &[user("go"), said("m1", 1, "tool_use"), said("m1", 500, "tool_use"), tool_result(), said("m2", 100, "end_turn")]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, 0), Scan { added: 0, behind: false }, "a turn just written may still grow");
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
    let r = &l.rows[0];
    assert_eq!((r.at, &*r.session, &*r.project, r.branch.as_deref(), &*r.model, r.sub), (T0, "s1", "app", Some("fix"), "claude-opus-5-6", false));
    assert_eq!(r.tokens, Tokens { input: 2000, output: 600, cache_read: 200_000, cache_write: 4000 });
    near(r.cost, price(500) + price(100));
    assert_eq!(r.from, PRICES_VERSION);
    // Nothing new: nothing more.
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 0);
    // The next prompt ends a turn that was cut off, at once.
    append(&path, &[user("more"), said("m3", 1, "tool_use"), user("stop, do this")]);
    assert_eq!(desk.scan(&mut l, 0).added, 1);
}

#[test]
fn a_killed_turn_is_recorded_once_abandoned_or_deleted() {
    let desk = Desk::new("killed");
    let (a, b) = (desk.claude("a.jsonl"), desk.claude("b.jsonl"));
    append(&a, &[user("go"), said("m1", 1, "tool_use")]);
    append(&b, &[user("go"), said("m2", 1, "tool_use")]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 0);
    fs::remove_file(&b).unwrap();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
    assert_eq!(desk.scan(&mut l, ABANDONED_MS).added, 1);
}

#[test]
fn restarts_lost_cursors_and_torn_writes_count_nothing_twice() {
    let desk = Desk::new("restart");
    let path = desk.claude("s1.jsonl");
    append(&path, &[user("go"), said("m1", 1, "end_turn"), user("again"), said("m2", 1, "tool_use")]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, 0).added, 1);
    drop(l);
    // The open turn survives a restart.
    append(&path, &[said("m3", 1, "end_turn")]);
    let mut l = desk.open();
    assert_eq!(l.rows.len(), 1);
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
    assert_eq!(l.rows[1].tokens.output, 2);
    drop(l);
    // Cursors gone, the last row cut off: only that row is made again.
    fs::remove_file(desk.home.join("ledger/cursors.json")).unwrap();
    let turns = desk.home.join("ledger/turns.jsonl");
    let text = fs::read_to_string(&turns).unwrap();
    fs::write(&turns, &text[..text.len() - 20]).unwrap();
    let mut l = desk.open();
    assert_eq!(l.rows.len(), 1);
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
    let rows = l.rows.clone();
    drop(l);
    assert_eq!(desk.open().rows, rows, "the row after a torn line reads back");
    // An append tried twice reads as one.
    let text = fs::read_to_string(&turns).unwrap();
    fs::write(&turns, format!("{text}{text}")).unwrap();
    assert_eq!(desk.open().rows, rows);
}

#[test]
fn a_resumed_copy_and_a_deleted_transcript_change_no_sum() {
    let desk = Desk::new("copy");
    let (a, b) = (desk.claude("a.jsonl"), desk.claude("b.jsonl"));
    append(&a, &[user("go"), said("m1", 1, "end_turn")]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    // A resumed session's new file starts with the old one's lines.
    append(&b, &[user("go"), said("m1", 1, "end_turn"), user("on"), said("m2", 1, "end_turn")]);
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
    near(l.history(i64::MIN, By::Project)["total"]["cost"].as_f64(), 2.0 * price(1));
    fs::remove_file(&a).unwrap();
    fs::remove_file(&b).unwrap();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 0);
    drop(l);
    assert_eq!(desk.open().rows.len(), 2, "history outlives the transcripts");
}

#[test]
fn a_long_backlog_takes_several_scans_and_a_line_being_written_waits() {
    let desk = Desk::new("backlog");
    let path = desk.claude("s1.jsonl");
    append(&path, &[user("go"), said("m1", 1, "end_turn"), user("on"), said("m2", 1, "end_turn")]);
    let half = said("m3", 1, "end_turn").to_string();
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    write!(file, "{}\n{}", user("last"), &half[..50]).unwrap();
    let mut l = desk.open();
    assert!(l.scan(desk.found(), now_ms(), 10).unwrap().behind);
    while l.scan(desk.found(), now_ms(), 10).unwrap().behind {}
    assert_eq!(l.rows.len(), 2);
    writeln!(file, "{}", &half[50..]).unwrap();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
}

#[test]
fn a_replaced_transcript_is_read_from_its_start() {
    let desk = Desk::new("replaced");
    let path = desk.claude("s1.jsonl");
    append(&path, &[user("go"), said("m1", 1, "end_turn")]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    fs::remove_file(&path).unwrap();
    append(&path, &[user("other"), said("m9", 1, "end_turn"), user("longer than it was before")]);
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
}

#[test]
fn a_second_process_reads_and_never_writes() {
    let desk = Desk::new("lock");
    append(&desk.claude("s1.jsonl"), &[user("go"), said("m1", 1, "end_turn")]);
    let mut first = desk.open();
    let mut second = desk.open();
    assert!(second.lock.is_none());
    assert_eq!(desk.scan(&mut second, SETTLED_MS), Scan::default());
    assert_eq!(desk.scan(&mut first, SETTLED_MS).added, 1);
    drop(first);
    // The writer quit: the other takes over from what it left.
    assert_eq!(desk.scan(&mut second, SETTLED_MS).added, 0);
    assert_eq!(second.rows.len(), 1);
}

#[test]
fn subagents_spend_for_their_session_but_are_not_its_turns() {
    let desk = Desk::new("sub");
    append(&desk.claude("s1.jsonl"), &[user("go"), said("m1", 1, "end_turn")]);
    append(&desk.claude("s1/subagents/agent-a.jsonl"), &[user("look"), said("m2", 1, "end_turn")]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 2);
    let h = l.history(i64::MIN, By::Session);
    assert_eq!(h["groups"].as_array().unwrap().len(), 1);
    assert_eq!(h["groups"][0]["turns"], 1);
    near(h["groups"][0]["cost"].as_f64(), 2.0 * price(1));
}

#[test]
fn pi_keeps_its_own_figure() {
    let desk = Desk::new("pi");
    let path = desk.home.join(".pi/agent/sessions/--work-app--/2025_ab.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let usage = json!({"input": 10, "output": 20, "cacheRead": 30, "cacheWrite": 40, "cost": {"total": 0.25}});
    append(&path, &[
        json!({"type": "session", "id": "p1", "cwd": "/work/app", "timestamp": "2025-12-11T12:00:00.000Z"}),
        json!({"type": "message", "id": "e1", "timestamp": "2025-12-11T12:00:00.000Z", "message": {"role": "user", "content": "go"}}),
        json!({"type": "message", "id": "e2", "timestamp": "2025-12-11T12:00:00.000Z", "message": {"role": "assistant", "model": "any-model", "stopReason": "stop", "usage": usage}}),
    ]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
    let r = &l.rows[0];
    assert_eq!((&*r.harness, &*r.session, r.cost, &*r.from), ("pi", "p1", Some(0.25), "agent"));
    assert_eq!(r.tokens, Tokens { input: 10, output: 20, cache_read: 30, cache_write: 40 });
    assert_eq!(l.history(i64::MIN, By::Model)["total"]["estimated"], false);
}

#[test]
fn an_unknown_model_has_tokens_and_no_cost() {
    let desk = Desk::new("unknown");
    let mut line = said("m1", 5, "end_turn");
    line["message"]["model"] = json!("claude-later-9");
    append(&desk.claude("s1.jsonl"), &[user("go"), line]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    let h = l.history(i64::MIN, By::Model);
    assert_eq!((&h["groups"][0]["cost"], &h["groups"][0]["unpriced"], &h["groups"][0]["output"]), (&Value::Null, &json!(1), &json!(5)));
}

#[test]
fn prices_follow_the_table() {
    let m = |model: &str, input, read| Message { model: model.into(), tokens: Tokens { input, cache_read: read, ..Tokens::default() }, ..Message::default() };
    near(m("claude-opus-5-6[1m]", 1_000_000, 0).estimate(), 4.0);
    near(m("claude-haiku-4-5-20251001", 1_000_000, 0).estimate(), 1.0);
    // A cache read is far cheaper than new input.
    near(m("claude-opus-5-6", 0, 1_000_000).estimate(), 0.2);
    near(m("claude-haiku-5-5", 100_000, 0).estimate(), 0.01);
    near(m("claude-haiku-5-5", 50_000, 50_001).estimate(), (50_000.0 * 0.1 + 50_001.0 * 0.01) * 5.0 / 1e6);
    near(Message { fast: true, us: true, searches: 2, ..m("claude-opus-5-5", 1_000_000, 0) }.estimate(), 8.8 + 0.02);
    assert_eq!(Message { fast: true, ..m("claude-sonnet-5-6", 1, 0) }.estimate(), None);
    assert_eq!(m("gpt-5", 1, 0).estimate(), None);
}

#[test]
fn a_pull_request_has_its_branch_s_earlier_turns_and_no_shared_branch() {
    let desk = Desk::new("pr");
    let link = json!({"type": "pr-link", "sessionId": "s1", "prUrl": "https://github.com/o/app/pull/12"});
    let on = |mut v: Value, branch: &str| {
        v["gitBranch"] = json!(branch);
        v
    };
    append(&desk.claude("s1.jsonl"), &[
        user("go"), said("m1", 1, "end_turn"),
        user("open it"), said("m2", 1, "tool_use"), link.clone(), said("m3", 1, "end_turn"),
        on(user("other work"), "main"), on(said("m4", 1, "tool_use"), "main"), link, on(said("m5", 1, "end_turn"), "main"),
    ]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 3);
    // The turn that ended when `main`'s prompt came keeps its own branch.
    assert_eq!(l.rows[1].branch.as_deref(), Some("fix"));
    let h = l.history(i64::MIN, By::Pr);
    let labels: Vec<(&str, u64)> = h["groups"].as_array().unwrap().iter().map(|g| (g["label"].as_str().unwrap(), g["turns"].as_u64().unwrap())).collect();
    assert_eq!(labels, [("app #12", 2), ("app · main", 1)]);
}

#[test]
fn ranges_and_days() {
    let desk = Desk::new("range");
    let mut l = desk.open();
    let row = |at, cost| Row { at, model: "m".into(), cost: Some(cost), from: "agent".into(), ..Row::default() };
    l.rows = vec![row(T0, 1.0), row(T0 + 86_400_000, 2.0)];
    near(l.history(T0 + 1, By::Model)["total"]["cost"].as_f64(), 2.0);
    let h = l.history(i64::MIN, By::Day);
    let days: Vec<&str> = h["groups"].as_array().unwrap().iter().map(|g| g["label"].as_str().unwrap()).collect();
    assert_eq!(days, [local_day(T0 + 86_400_000), local_day(T0)], "newest day first");
    assert_eq!(utc_day(T0), "2025-12-11");
    assert_eq!(utc_day(-1), "1969-12-31");
    assert_eq!(utc_day(1_709_164_800_000), "2024-02-29");
}

#[test]
fn a_worktree_counts_for_its_main_checkout() {
    let desk = Desk::new("root");
    let (main, tree) = (desk.home.join("app"), desk.home.join("trees/fix"));
    fs::create_dir_all(main.join(".git/worktrees/fix")).unwrap();
    fs::create_dir_all(tree.join("src")).unwrap();
    fs::write(tree.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/fix").display())).unwrap();
    let text = |p: &Path| p.to_string_lossy().into_owned();
    assert_eq!(repo_root(&text(&tree.join("src"))), text(&main));
    assert_eq!(repo_root(&text(&main)), text(&main));
    assert_eq!(repo_root("/gone/app/.claude/worktrees/x/src"), "/gone/app");
}

#[cfg(unix)]
#[test]
fn labels_must_name_a_claude_transcript() {
    assert!(labeled("/c/projects/-work/abc.jsonl").is_some());
    for bad in ["projects/a/b.jsonl", "/c/projects/../projects/a/b.jsonl", "/c/projects/a/b.json", "/etc/passwd", "/a.jsonl", ""] {
        assert_eq!(labeled(bad), None, "{bad}");
    }
}

#[cfg(unix)]
#[test]
fn the_ledger_is_private_and_links_are_not_followed() {
    use std::os::unix::fs::PermissionsExt;
    let desk = Desk::new("private");
    let real = desk.home.join("elsewhere.jsonl");
    append(&real, &[user("go"), said("m1", 1, "end_turn")]);
    std::os::unix::fs::symlink(&real, desk.claude("s1.jsonl")).unwrap();
    append(&desk.claude("s2.jsonl"), &[user("go"), said("m2", 1, "end_turn")]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 1);
    let mode = |p: &str| fs::metadata(desk.home.join(p)).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode("ledger"), mode("ledger/turns.jsonl"), mode("ledger/cursors.json")), (0o700, 0o600, 0o600));
}

#[test]
fn a_labeled_transcript_is_read_on_after_its_terminal_closed() {
    let desk = Desk::new("labeled");
    let path = desk.home.join("work-config/projects/-work-app/s1.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    append(&path, &[user("go"), said("m1", 1, "tool_use")]);
    let mut l = desk.open();
    l.scan(vec![Source { path: path.clone(), harness: Harness::Claude, sub: false }], now_ms(), SCAN_BYTES).unwrap();
    append(&path, &[said("m2", 1, "end_turn")]);
    assert_eq!(l.scan(Vec::new(), now_ms() + SETTLED_MS, SCAN_BYTES).unwrap().added, 1);
    assert_eq!(l.rows[0].tokens.output, 2);
}

#[test]
fn a_turn_that_goes_on_after_a_quiet_spell_is_still_one_turn() {
    let desk = Desk::new("quiet");
    let path = desk.claude("s1.jsonl");
    append(&path, &[user("go"), said("m1", 1, "tool_use")]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, ABANDONED_MS).added, 1);
    append(&path, &[tool_result(), said("m2", 1, "end_turn"), user("next"), said("m3", 1, "end_turn")]);
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 2);
    let total = &l.history(i64::MIN, By::Day)["total"];
    assert_eq!(total["turns"], 2);
    near(total["cost"].as_f64(), 3.0 * price(1));
}

#[test]
fn a_row_without_a_price_gets_one_once_the_table_knows_the_model() {
    let desk = Desk::new("late");
    let mut line = said("m1", 5, "end_turn");
    line["message"]["model"] = json!("claude-later-9");
    append(&desk.claude("s1.jsonl"), &[user("go"), line]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    drop(l);
    // The same ledger, read by a build whose table has the model.
    let turns = desk.home.join("ledger/turns.jsonl");
    let text = fs::read_to_string(&turns).unwrap();
    assert!(text.contains("claude-later-9"));
    fs::write(&turns, text.replace("claude-later-9", "claude-opus-5-6")).unwrap();
    let l = desk.open();
    near(l.rows[0].cost, price(5));
    assert_eq!(l.rows[0].from, PRICES_VERSION);
}

#[test]
fn a_reused_branch_and_another_repository_s_link_keep_pull_requests_apart() {
    let desk = Desk::new("reuse");
    let mut l = desk.open();
    let row = |at, pr: Option<&str>| Row { at, root: "/work/app".into(), branch: Some("fix".into()), pr: pr.map(str::to_owned), ..Row::default() };
    let url = |n: u32| format!("https://github.com/o/app/pull/{n}");
    l.rows = vec![row(1, None), row(2, Some(&url(1))), row(3, None), row(4, Some(&url(2))), row(5, None)];
    let h = l.history(i64::MIN, By::Pr);
    let mut turns: Vec<(String, u64)> = h["groups"].as_array().unwrap().iter().map(|g| (g["label"].as_str().unwrap().to_owned(), g["turns"].as_u64().unwrap())).collect();
    turns.sort();
    assert_eq!(turns, [("app #1".to_owned(), 2), ("app #2".to_owned(), 3)]);

    let link = |repo: &str| json!({"type": "pr-link", "prUrl": format!("https://github.com/o/{repo}/pull/7")});
    append(&desk.claude("s1.jsonl"), &[user("go"), link("app"), link("other"), said("m1", 1, "end_turn")]);
    desk.scan(&mut l, SETTLED_MS);
    assert_eq!(l.rows.last().unwrap().pr.as_deref(), Some("https://github.com/o/app/pull/7"));
}

/// Claude Code writes a session's old links again after a branch switch, with no `gitBranch`.
#[test]
fn a_link_written_again_on_another_branch_stays_with_its_first() {
    let desk = Desk::new("relink");
    let link = json!({"type": "pr-link", "sessionId": "s1", "prUrl": "https://github.com/o/app/pull/12"});
    let on = |mut v: Value, branch: &str| {
        v["gitBranch"] = json!(branch);
        v
    };
    let path = desk.claude("s1.jsonl");
    append(&path, &[on(user("a"), "feat-a"), on(said("m1", 1, "tool_use"), "feat-a"), link.clone(), on(said("m2", 1, "end_turn"), "feat-a")]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    drop(l);
    // The first link is remembered across a restart.
    append(&path, &[on(user("b"), "feat-b"), link.clone(), on(said("m3", 1, "end_turn"), "feat-b")]);
    // A link first written on a shared branch is not some later branch's either.
    let main = desk.claude("s2.jsonl");
    let other = json!({"type": "pr-link", "sessionId": "s2", "prUrl": "https://github.com/o/app/pull/13"});
    append(&main, &[on(user("c"), "main"), on(said("m4", 1, "tool_use"), "main"), other.clone(), on(user("d"), "feat-c"), other, on(said("m5", 1, "end_turn"), "feat-c")]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    let mut rows: Vec<(&str, Option<&str>)> = l.rows.iter().map(|r| (r.branch.as_deref().unwrap(), r.pr.as_deref())).collect();
    rows.sort_unstable();
    assert_eq!(rows, [("feat-a", Some("https://github.com/o/app/pull/12")), ("feat-b", None), ("feat-c", None), ("main", None)]);
}

#[test]
fn a_fresh_pi_turn_has_its_folder_s_branch_and_an_old_one_none() {
    let desk = Desk::new("pi-branch");
    let (main, tree) = (desk.home.join("app"), desk.home.join("trees/fix"));
    let gitdir = main.join(".git/worktrees/fix");
    fs::create_dir_all(&gitdir).unwrap();
    fs::create_dir_all(tree.join("src")).unwrap();
    fs::write(main.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::write(gitdir.join("HEAD"), "ref: refs/heads/feat/login\n").unwrap();
    fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
    let path = desk.home.join(".pi/agent/sessions/x/1_ab.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // `timestamp` may be a number of ms as well as text.
    let said = |id: &str, at: i64| json!({"type": "message", "id": id, "timestamp": at, "message": {"role": "assistant", "model": "m", "stopReason": "stop", "usage": {"input": 1, "output": 1, "cost": {"total": 0.1}}}});
    let asked = json!({"type": "message", "id": "u", "message": {"role": "user", "content": "go"}});
    append(&path, &[json!({"type": "session", "id": "p1", "cwd": tree.join("src")}), said("a", now_ms() - 86_400_000), asked, said("b", now_ms())]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 2);
    let rows: Vec<(&str, Option<&str>)> = l.rows.iter().map(|r| (&*r.project, r.branch.as_deref())).collect();
    assert_eq!(rows, [("app", None), ("app", Some("feat/login"))]);
    let text = |p: &Path| p.to_string_lossy().into_owned();
    assert_eq!(head_branch(&text(&main)).as_deref(), Some("main"));
    fs::write(main.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
    assert_eq!(head_branch(&text(&main)), None, "a detached head is no branch");
}
