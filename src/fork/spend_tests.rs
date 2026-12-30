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

    /// Opens once the lock is free: a child process another test just forked holds a dropped
    /// lock until it execs, and a scan that takes the lock late reads the ledger again,
    /// losing what a test set on it.
    fn reopen(&self) -> Ledger {
        for _ in 0..1000 {
            let ledger = self.open();
            if ledger.lock.is_some() {
                return ledger;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the ledger's lock is still held after 10 seconds");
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
    fs::remove_file(desk.home.join("ledger/cursors.jsonl")).unwrap();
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
    for bad in ["projects/a/b.jsonl", "/c/projects/../projects/a/b.jsonl", "/c/projects/a/b.json", "/etc/passwd", "/a.jsonl", "//host/projects/a/b.jsonl", ""] {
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
    assert_eq!((mode("ledger"), mode("ledger/turns.jsonl"), mode("ledger/cursors.jsonl")), (0o700, 0o600, 0o600));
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

/// `path` as a person types it in bash: on Windows `C:/app`, with no verbatim prefix.
fn bash_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) { text.trim_start_matches(r"\\?\").replace('\\', "/") } else { text.into_owned() }
}

#[test]
fn a_fresh_pi_turn_has_its_folder_s_branch_and_an_old_one_none() {
    let desk = Desk::new("pi-branch");
    let (main, tree) = (desk.home.join("app"), desk.home.join("trees/fix"));
    let gitdir = main.join(".git/worktrees/fix");
    fs::create_dir_all(&gitdir).unwrap();
    fs::create_dir_all(tree.join("src")).unwrap();
    fs::write(main.join(".git/HEAD"), "ref: refs/heads/feat/main-side\n").unwrap();
    fs::write(gitdir.join("HEAD"), "ref: refs/heads/feat/login\n").unwrap();
    fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
    let path = desk.home.join(".pi/agent/sessions/x/1_ab.jsonl");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // `timestamp` may be a number of ms as well as text.
    let said = |id: &str, at: i64| json!({"type": "message", "id": id, "timestamp": at, "message": {"role": "assistant", "model": "m", "stopReason": "stop", "usage": {"input": 1, "output": 1, "cost": {"total": 0.1}}}});
    let asked = json!({"type": "message", "id": "u", "message": {"role": "user", "content": "go"}});
    append(&path, &[json!({"type": "session", "id": "p1", "cwd": tree.join("src")}), said("a", now_ms() - 86_400_000), asked, said("b", now_ms())]);
    // Pi opens a pull request from the worktree, for the main checkout it goes to first.
    let mut call = said("c", now_ms());
    call["message"]["stopReason"] = json!("toolUse");
    call["message"]["content"] = json!([{"type": "toolCall", "id": "t", "name": "bash", "arguments": {"command": format!("cd {} && gh pr create --fill", bash_path(&main))}}]);
    let result = json!({"type": "message", "id": "r", "message": {"role": "toolResult", "toolCallId": "t", "content": [{"type": "text", "text": "https://github.com/o/app/pull/5"}]}});
    append(&path, &[call, result, said("d", now_ms())]);
    let mut l = desk.open();
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 2);
    let opened: Vec<(&str, &str)> = l.rows[1].opened.iter().map(|o| (&*o.branch, &*o.url)).collect();
    assert_eq!(opened, [("feat/main-side", "https://github.com/o/app/pull/5")]);
    let rows: Vec<(&str, Option<&str>)> = l.rows.iter().map(|r| (&*r.project, r.branch.as_deref())).collect();
    assert_eq!(rows, [("app", None), ("app", Some("feat/login"))]);
    let text = |p: &Path| p.to_string_lossy().into_owned();
    assert_eq!(head_branch(&text(&main)).as_deref(), Some("feat/main-side"));
    fs::write(main.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
    assert_eq!(head_branch(&text(&main)), None, "a detached head is no branch");
}

fn on(mut v: Value, branch: &str) -> Value {
    v["gitBranch"] = json!(branch);
    v
}

/// A Bash call and its result.
fn ran(id: &str, command: &str, output: &str) -> [Value; 2] {
    let mut call = said(id, 1, "tool_use");
    call["message"]["content"] = json!([{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}}]);
    let mut result = tool_result();
    result["message"]["content"] = json!([{"type": "tool_result", "tool_use_id": id, "content": output}]);
    [call, result]
}

/// Label and turns of each pull request or branch.
fn by_pr(l: &Ledger) -> Vec<(String, u64)> {
    let h = l.history(i64::MIN, By::Pr);
    let mut out: Vec<(String, u64)> = h["groups"].as_array().unwrap().iter().map(|g| (g["label"].as_str().unwrap().to_owned(), g["turns"].as_u64().unwrap())).collect();
    out.sort();
    out
}

#[test]
fn a_pull_request_has_the_turns_of_the_branch_it_was_opened_from() {
    let desk = Desk::new("pr");
    let [create, made] = ran("c1", "git push -u origin fix && gh pr create --title 'Fix it' --body \"$(cat <<'EOF'\nit's \"done\"\nEOF\n)\"", "https://github.com/o/app/pull/12\n");
    append(&desk.claude("s1.jsonl"), &[
        user("go"), said("m1", 1, "end_turn"),
        user("open it"), create, made, said("m3", 1, "end_turn"),
        user("fix the review"), said("m4", 1, "end_turn"),
        on(user("other work"), "main"), on(said("m5", 1, "end_turn"), "main"),
    ]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    assert_eq!(by_pr(&l), [("app #12".to_owned(), 3), ("app · main".to_owned(), 1)]);
    // What was opened is on disk too.
    let before = by_pr(&l);
    drop(l);
    assert_eq!(by_pr(&desk.open()), before);
}

/// `pr-link` lines carry the branch the session is on, not the pull request's.
#[test]
fn a_pull_request_only_seen_ties_to_no_branch() {
    let desk = Desk::new("seen");
    let link = |n: u32| json!({"type": "pr-link", "sessionId": "s1", "gitBranch": "feat-a", "prUrl": format!("https://github.com/o/app/pull/{n}")});
    let url = |n: u32| format!("https://github.com/o/app/pull/{n}");
    let mut lines = vec![on(user("look"), "feat-a"), link(7)];
    for (n, command) in ["gh pr view 7 --json url", "gh pr list", "gh pr checks 7", "echo gh pr created"].iter().enumerate() {
        lines.extend(ran(&format!("v{n}"), command, &url(7)).map(|v| on(v, "feat-a")));
    }
    // Opened from feat-a, but for feat-b, whose turns another session has.
    lines.extend(ran("c", "gh pr create -R o/app --head feat-b --fill", &url(8)).map(|v| on(v, "feat-a")));
    lines.push(on(said("m1", 1, "end_turn"), "feat-a"));
    append(&desk.claude("s1.jsonl"), &lines);
    append(&desk.claude("s2.jsonl"), &[on(user("b"), "feat-b"), on(said("m2", 1, "end_turn"), "feat-b")]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    assert_eq!(by_pr(&l), [("app #8".to_owned(), 1), ("app · feat-a".to_owned(), 1)]);
}

#[test]
fn a_failed_or_unclear_result_opens_nothing() {
    let desk = Desk::new("unclear");
    let url = "https://github.com/o/app/pull/";
    let mut lines = vec![user("go")];
    let [call, mut failed] = ran("a", "gh pr create --fill", &format!("already exists:\n{url}1"));
    failed["message"]["content"][0]["is_error"] = json!(true);
    lines.extend([call, failed]);
    lines.extend(ran("b", "gh pr create --fill", &format!("{url}1\n{url}2")));
    lines.extend(ran("c", "gh pr create -R o/other --fill", "https://github.com/o/other/pull/3"));
    lines.push(said("m", 1, "end_turn"));
    append(&desk.claude("s1.jsonl"), &lines);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    assert_eq!(by_pr(&l), [("app · fix".to_owned(), 1)]);
}

#[test]
fn a_reused_branch_keeps_its_pull_requests_apart() {
    let desk = Desk::new("reuse");
    let mut l = desk.open();
    let row = |at, session: &str, n: Option<u32>| {
        let opened = n.map(|n| Opened { root: "/work/app".into(), branch: "fix".into(), url: format!("https://github.com/o/app/pull/{n}") });
        Row { at, session: session.into(), root: "/work/app".into(), branch: Some("fix".into()), opened: opened.into_iter().collect(), ..Row::default() }
    };
    // Session a goes on with its own after opening it; b's work before the second is the second's.
    l.rows = vec![row(1, "a", None), row(2, "a", Some(1)), row(3, "a", None), row(3, "b", None), row(4, "b", Some(2)), row(5, "c", None)];
    assert_eq!(by_pr(&l), [("app #1".to_owned(), 3), ("app #2".to_owned(), 3)]);
}

#[test]
fn a_create_command_says_its_branch_or_nothing() {
    let head = |h: &str| Some(Create { head: Some(h.into()), ..Create::default() });
    assert_eq!(pr_create("gh pr create --fill"), Some(Create::default()));
    assert_eq!(pr_create("gh pr create \\\n  --draft --head feat/x --title \"a --head b\""), head("feat/x"));
    assert_eq!(pr_create("gh pr create --head='o:x' -b 'text'"), head("o:x"));
    assert_eq!(pr_create("gh -R o/r pr create -H x"), Some(Create { named: true, ..head("x").unwrap() }));
    assert_eq!(pr_create("cd /w/tree && gh pr create --repo o/r --fill; gh pr view"), Some(Create { dir: Some("/w/tree".into()), named: true, ..Create::default() }));
    assert_eq!(pr_create("git switch -c y && gh pr create"), Some(Create { switched: true, ..Create::default() }));
    for unclear in [
        "gh pr list", "echo xgh pr create", "gh issue create -t x", "gh pr create; gh pr create", "gh pr create --body \"$(cat x)\" --head y", "gh pr create --head", "",
    ] {
        assert_eq!(pr_create(unclear), None, "{unclear}");
    }
    // Where it went is unclear: only its `--head` counts then.
    for lost in ["cd $DIR", "cd ../x", "cd /a && cd /b", "cd '~/x'", "git -C /a push", "pushd /a", "cd //host/share", "cd '//host/share/app'"] {
        let c = pr_create(&format!("{lost} && gh pr create --head y")).unwrap();
        assert_eq!((c.lost, c.dir, c.head.as_deref()), (true, None, Some("y")), "{lost}");
    }
    assert_eq!(pr_create("cd ~/w/tree; gh pr create"), Some(Create { dir: Some("~/w/tree".into()), ..Create::default() }));
}

#[cfg(windows)]
#[test]
fn a_create_command_follows_a_drive_path() {
    assert_eq!(pr_create("cd 'C:/w/app/' && gh pr create"), Some(Create { dir: Some(r"C:\w\app".into()), ..Create::default() }));
}

/// A subagent in a worktree of its own writes a sibling's branch as its `gitBranch`.
#[test]
fn a_subagent_s_branch_is_its_folder_s_or_unknown() {
    let desk = Desk::new("sub-branch");
    let gitdir = desk.home.join("app/.git/worktrees/one");
    let tree = desk.home.join("app/.claude/worktrees/one");
    fs::create_dir_all(&gitdir).unwrap();
    fs::create_dir_all(&tree).unwrap();
    fs::write(gitdir.join("HEAD"), "ref: refs/heads/feat-one\n").unwrap();
    fs::write(tree.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
    let there = |mut v: Value, at: Value| {
        (v["cwd"], v["gitBranch"], v["timestamp"]) = (json!(tree), json!("feat-two"), at);
        v
    };
    let url = |n: u32| format!("https://github.com/o/app/pull/{n}");
    let mut lines: Vec<Value> = ran("old", "gh pr create --fill", &url(1)).into_iter().map(|v| there(v, json!("2025-12-11T12:00:00.000Z"))).collect();
    lines.push(there(user("again"), json!(now_ms())));
    lines.extend(ran("new", "gh pr create --fill", &url(2)).map(|v| there(v, json!(now_ms()))));
    lines.push(there(user("done"), json!(now_ms())));
    append(&desk.claude("s1/subagents/agent-a.jsonl"), &lines);
    let mut l = desk.open();
    desk.scan(&mut l, 0);
    let rows: Vec<(Option<&str>, Vec<(&str, &str)>)> = l.rows.iter().map(|r| (r.branch.as_deref(), r.opened.iter().map(|o| (&*o.branch, &*o.url)).collect())).collect();
    assert_eq!(rows, [(None, vec![]), (Some("feat-one"), vec![("feat-one", &*url(2))])]);
}

#[test]
fn a_head_ties_a_pull_request_wherever_its_command_went() {
    let desk = Desk::new("went");
    let url = |n: u32| format!("https://github.com/o/app/pull/{n}");
    let mut lines = vec![on(user("go"), "main")];
    lines.extend(ran("a", "git -C ../t push && gh pr create --head one", &url(1)));
    // It may have gone to another repository: the folder's name must be the pull request's.
    lines.extend(ran("b", "cd ../other && gh pr create --head two", "https://github.com/o/other/pull/2"));
    lines.extend(ran("c", "cd ../t && gh pr create", &url(3)));
    lines.extend(ran("d", "cd ~/src/app && gh pr create --head four", &url(4)));
    lines.push(said("m", 1, "end_turn"));
    append(&desk.claude("s1.jsonl"), &lines);
    let mut l = desk.open();
    l.home = Some("/h".into());
    desk.scan(&mut l, SETTLED_MS);
    let opened: Vec<(&str, &str)> = l.rows[0].opened.iter().map(|o| (&*o.root, &*o.branch)).collect();
    assert_eq!(opened, [("/work/app", "one"), (&*Path::new("/h").join("src/app").to_string_lossy(), "four")]);
}

#[test]
fn a_resumed_copy_opens_no_pull_request_again() {
    let desk = Desk::new("copied-pr");
    let mut lines = vec![user("go")];
    lines.extend(ran("c", "gh pr create --fill", "https://github.com/o/app/pull/1"));
    lines.push(said("m1", 1, "end_turn"));
    append(&desk.claude("a.jsonl"), &lines);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    lines.extend([user("on"), said("m2", 1, "end_turn")]);
    append(&desk.claude("b.jsonl"), &lines);
    desk.scan(&mut l, SETTLED_MS);
    assert_eq!(l.rows.iter().map(|r| r.opened.len()).collect::<Vec<_>>(), [1, 0]);
    // Both files read in one scan, the original's turn still open.
    let desk = Desk::new("copied-pr-2");
    append(&desk.claude("a.jsonl"), &lines[..4]);
    append(&desk.claude("b.jsonl"), &lines);
    let mut l = desk.open();
    desk.scan(&mut l, 0);
    append(&desk.claude("a.jsonl"), &[user("the first goes on"), said("m3", 1, "end_turn")]);
    desk.scan(&mut l, SETTLED_MS);
    assert_eq!(l.rows.len(), 3);
    assert_eq!(l.rows.iter().map(|r| r.opened.len()).sum::<usize>(), 1);
}

#[test]
fn one_grown_transcript_writes_one_cursor_and_the_file_stays_small() {
    let desk = Desk::new("places");
    for n in 0..200 {
        append(&desk.claude(&format!("s{n}.jsonl")), &[user("go"), said(&format!("m{n}"), 1, "end_turn")]);
    }
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    let len = || fs::metadata(desk.home.join("ledger/cursors.jsonl")).unwrap().len();
    let whole = len();
    append(&desk.claude("s7.jsonl"), &[user("on"), said("next", 1, "end_turn")]);
    desk.scan(&mut l, SETTLED_MS);
    assert!(len() > whole && len() - whole < whole / 50, "{whole} then {}", len());
    // What was appended last is what reads back, a deleted transcript's end included.
    fs::remove_file(desk.claude("s8.jsonl")).unwrap();
    desk.scan(&mut l, SETTLED_MS);
    let (cursors, reached) = (l.cursors.clone(), len());
    assert_eq!(cursors.len(), 199);
    drop(l);
    let mut l = desk.reopen();
    assert_eq!(l.cursors, cursors);
    // Rewritten whole once most of it is stale.
    l.places_len = 3 * COMPACT_SLACK + 3 * reached;
    append(&desk.claude("s7.jsonl"), &[user("on"), said("last", 1, "end_turn")]);
    desk.scan(&mut l, SETTLED_MS);
    assert!(len() < reached, "{} after {reached}", len());
    let cursors = l.cursors.clone();
    drop(l);
    assert_eq!(desk.open().cursors, cursors);
}

#[test]
fn a_cursor_line_cut_off_costs_only_a_re_read() {
    let desk = Desk::new("torn-place");
    append(&desk.claude("a.jsonl"), &[user("go"), said("m1", 1, "end_turn")]);
    append(&desk.claude("b.jsonl"), &[user("go"), said("m2", 1, "end_turn")]);
    let mut l = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    let cursors = l.cursors.clone();
    drop(l);
    let places = desk.home.join("ledger/cursors.jsonl");
    let text = fs::read_to_string(&places).unwrap();
    fs::write(&places, &text[..text.len() - 20]).unwrap();
    let mut l = desk.open();
    assert_eq!(l.cursors.len(), 1);
    assert_eq!(desk.scan(&mut l, SETTLED_MS).added, 0);
    drop(l);
    let at = |c: &BTreeMap<String, Cursor>| c.iter().map(|(k, c)| (k.clone(), c.offset, c.size)).collect::<Vec<_>>();
    assert_eq!(at(&desk.open().cursors), at(&cursors), "the line after a torn one reads back");
}

#[test]
fn the_history_says_how_far_the_transcripts_are_read() {
    let desk = Desk::new("reading");
    let reading = |l: &Ledger| l.history(i64::MIN, By::Day)["reading"].clone();
    let mut l = desk.open();
    assert_eq!(reading(&l), 0, "nothing read yet is not nothing spent");
    for n in 0..4 {
        append(&desk.claude(&format!("s{n}.jsonl")), &[user("go"), said(&format!("m{n}"), 1, "end_turn")]);
    }
    let one = fs::metadata(desk.claude("s0.jsonl")).unwrap().len();
    assert!(l.scan(desk.found(), now_ms(), 2 * one).unwrap().behind);
    assert_eq!(reading(&l), 50);
    desk.scan(&mut l, 0);
    assert_eq!(reading(&l), Value::Null);
}

#[test]
fn past_the_limit_the_newest_transcripts_are_read_and_the_rest_told() {
    let desk = Desk::new("limit");
    let pi = desk.home.join(".pi/agent/sessions/x/new.jsonl");
    fs::create_dir_all(pi.parent().unwrap()).unwrap();
    for n in 0..3 {
        append(&desk.claude(&format!("s{n}.jsonl")), &[user("go"), said(&format!("m{n}"), 1, "end_turn")]);
    }
    append(&pi, &[json!({"type": "session", "id": "p1", "cwd": "/work/app"}), json!({"type": "message", "id": "e", "message": {"role": "assistant", "model": "m", "stopReason": "stop", "usage": {"input": 1, "cost": {"total": 0.1}}}})]);
    for (n, path) in (0..3).map(|n| desk.claude(&format!("s{n}.jsonl"))).chain([pi]).enumerate() {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + n as u64);
        fs::OpenOptions::new().append(true).open(path).unwrap().set_modified(at).unwrap();
    }
    let mut l = desk.open();
    l.max_files = 2;
    desk.scan(&mut l, 0);
    let mut read: Vec<&str> = l.rows.iter().map(|r| &*r.harness).collect();
    read.sort_unstable();
    assert_eq!(read, ["claude", "pi"]);
    assert_eq!(l.history(i64::MIN, By::Day)["skipped"], 2);
    // One already read to its end is not left out when newer ones push it over.
    l.max_files = 1;
    desk.scan(&mut l, 0);
    assert_eq!(l.history(i64::MIN, By::Day)["skipped"], 2);
}

#[test]
fn a_restart_and_a_second_process_know_how_far_the_first_read() {
    let desk = Desk::new("progress");
    for n in 0..4 {
        append(&desk.claude(&format!("s{n}.jsonl")), &[user("go"), said(&format!("m{n}"), 1, "end_turn")]);
    }
    let one = fs::metadata(desk.claude("s0.jsonl")).unwrap().len();
    let mut writer = desk.open();
    let mut reader = desk.open();
    assert_eq!(reader.reading.percent, Some(0));
    writer.scan(desk.found(), now_ms() + SETTLED_MS, 2 * one).unwrap();
    reader.catch_up().unwrap();
    assert_eq!((reader.rows.len(), reader.reading.percent), (2, Some(50)));
    desk.scan(&mut reader, SETTLED_MS);
    assert_eq!(reader.reading.percent, Some(50), "a scan without the lock knows no more");
    drop(writer);
    drop(reader);
    let mut l = desk.open();
    assert_eq!(l.reading.percent, Some(50));
    let mut reader = desk.open();
    desk.scan(&mut l, SETTLED_MS);
    // The last scan may add no row: the progress alone changed.
    reader.read_len = l.read_len;
    reader.catch_up().unwrap();
    assert_eq!(reader.reading.percent, None);
    drop(l);
    drop(reader);
    assert_eq!(desk.open().reading.percent, None, "a ledger read to the end starts whole");
    fs::remove_file(desk.home.join("ledger/cursors.jsonl")).unwrap();
    assert_eq!(desk.open().reading.percent, Some(0));
}

#[test]
fn network_paths_are_never_looked_at() {
    for path in ["//host/share", r"\\host\share", r"/\host\share", r"\\?\UNC\host\share", r"\\.\pipe\x"] {
        assert!(!local(Path::new(path)), "{path}");
        assert_eq!(repo_root(path), path);
        assert_eq!(head_branch(path), None);
    }
    for path in ["/w/app", r"C:\w\app", "C:/w/app", r"\\?\C:\w\app", "", "/"] {
        assert!(local(Path::new(path)), "{path}");
    }
    // A repository's own `.git` file can name one too.
    let desk = Desk::new("network");
    let away = desk.home.join("away/.git/worktrees/x");
    fs::create_dir_all(&away).unwrap();
    fs::write(away.join("HEAD"), "ref: refs/heads/theirs\n").unwrap();
    let tree = desk.home.join("tree");
    fs::create_dir_all(&tree).unwrap();
    fs::write(tree.join(".git"), format!("gitdir: /{}\n", away.display())).unwrap();
    assert_eq!(head_branch(&tree.to_string_lossy()), None);
}

/// Reading `/proc/self/mem` from its start fails, for root too.
#[cfg(target_os = "linux")]
#[test]
fn a_transcript_that_can_t_be_read_is_told_and_stops_no_other() {
    let desk = Desk::new("unreadable");
    append(&desk.claude("a.jsonl"), &[user("go"), said("m1", 1, "end_turn")]);
    let mut l = desk.open();
    let mut found = desk.found();
    found.push(Source { path: "/proc/self/mem".into(), harness: Harness::Claude, sub: false });
    assert_eq!(l.scan(found, now_ms() + SETTLED_MS, SCAN_BYTES).unwrap(), Scan { added: 1, behind: false });
    assert_eq!(l.history(i64::MIN, By::Day)["unreadable"], 1);
    desk.scan(&mut l, SETTLED_MS);
    assert_eq!(l.history(i64::MIN, By::Day)["unreadable"], 0);
}

/// FORK(spend) #633: without the counts, a process that only reads shows its sums as whole.
#[cfg(target_os = "linux")]
#[test]
fn a_second_process_and_a_restart_know_which_transcripts_are_missing() {
    let desk = Desk::new("missing");
    let missing = |l: &Ledger| {
        let h = l.history(i64::MIN, By::Day);
        (h["skipped"].clone(), h["unreadable"].clone())
    };
    for n in 0..3 {
        let path = desk.claude(&format!("s{n}.jsonl"));
        append(&path, &[user("go"), said(&format!("m{n}"), 1, "end_turn")]);
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + n);
        fs::OpenOptions::new().append(true).open(path).unwrap().set_modified(at).unwrap();
    }
    let with_bad = || {
        let mut found = desk.found();
        found.push(Source { path: "/proc/self/mem".into(), harness: Harness::Claude, sub: false });
        found
    };
    let mut writer = desk.open();
    let mut reader = desk.open();
    assert!(reader.lock.is_none());
    // `/proc/self/mem` is newer than the three, so the two oldest of them are left out.
    writer.max_files = 2;
    writer.scan(with_bad(), now_ms() + SETTLED_MS, SCAN_BYTES).unwrap();
    assert_eq!(missing(&writer), (json!(2), json!(1)));
    reader.catch_up().unwrap();
    assert_eq!(missing(&reader), (json!(2), json!(1)));
    assert_eq!(reader.reading.percent, None);
    desk.scan(&mut reader, SETTLED_MS);
    assert_eq!(missing(&reader), (json!(2), json!(1)), "a scan without the lock knows no more");
    // A restart knows before its first scan.
    drop(writer);
    let mut writer = desk.open();
    assert_eq!(missing(&writer), (json!(2), json!(1)));
    // Every transcript fits now: only the unreadable one is missing.
    writer.scan(with_bad(), now_ms() + SETTLED_MS, SCAN_BYTES).unwrap();
    reader.catch_up().unwrap();
    assert_eq!(missing(&reader), (json!(0), json!(1)));
    // Only the counts change: no turn is added, and the reader still hears of it.
    let rows = writer.rows.len();
    desk.scan(&mut writer, SETTLED_MS);
    assert_eq!(writer.rows.len(), rows);
    reader.catch_up().unwrap();
    assert_eq!(missing(&reader), (json!(0), json!(0)));
}

#[test]
fn a_percent_saved_alone_still_reads() {
    assert_eq!(Reading::parse(b"50"), Some(Reading { percent: Some(50), skipped: 0, unreadable: 0 }));
    assert_eq!(Reading::parse(b"null"), Some(Reading { percent: None, skipped: 0, unreadable: 0 }));
    assert_eq!(Reading::parse(b""), None);
}

#[test]
fn bloated_open_turn_cursors_compact_across_restarts() {
    let desk = Desk::new("compact-open");
    for n in 0..80 {
        append(&desk.claude(&format!("s{n}.jsonl")), &[user("go"), said(&format!("m{n}"), 1, "end_turn")]);
    }
    let active = desk.claude("active.jsonl");
    append(&active, &[user("start"), said("a0", 1, "end_turn")]);
    let roots = SourceRoots { home: Some(desk.home.clone()), relay_state_dir: None };
    let mut l = desk.open();
    l.scan_roots(&roots, &[], now_ms() + SETTLED_MS, SCAN_BYTES).unwrap();
    let cursors_path = desk.home.join("ledger/cursors.jsonl");
    let base_len = fs::metadata(&cursors_path).unwrap().len();
    drop(l);

    // Simulate a `cursors.jsonl` on disk whose line count stays under `2 * cursors.len()`
    // (81 base lines + 70 large open-turn lines = 151 <= 162) while its byte size exceeds
    // `2 * compact_len + COMPACT_SLACK`. Previously `load_cursors` set `compact_len = places_len`
    // whenever `lines <= 2 * cursors.len()`, ratcheting bloat across restarts.
    let mut bloated = fs::read_to_string(&cursors_path).unwrap();
    let big_id = "msg_".to_owned() + &"x".repeat(20_000);
    let active_key = active.to_string_lossy().into_owned();
    let live_line = bloated.lines().find(|line| line.contains("active.jsonl")).unwrap().to_owned();
    for step in 0..69 {
        let row = json!({
            "path": active_key,
            "at": step + 1,
            "mtime": 1_700_000_000_000i64,
            "open": { "id": format!("{big_id}_{step}"), "input": 100, "output": 50, "cache_read": 0, "cache_write": 0, "ended": false }
        });
        bloated.push_str(&row.to_string());
        bloated.push('\n');
    }
    // Final live state of `active.jsonl` is small again (closed turn), matching its base record.
    bloated.push_str(&live_line);
    bloated.push('\n');
    fs::write(&cursors_path, &bloated).unwrap();

    let bloated_len = fs::metadata(&cursors_path).unwrap().len();
    assert!(bloated_len > base_len * 2 + COMPACT_SLACK, "expected bloat before restart: base={base_len}, bloated={bloated_len}");
    assert!(bloated.lines().count() <= 81 * 2, "must stay within the old lines <= 2*len blind spot");

    let mut reopened = desk.reopen();
    assert!(reopened.compact_len * 2 + COMPACT_SLACK < bloated_len, "compact_len={} should reflect serialized live cursors, not {bloated_len}", reopened.compact_len);
    // First steady-state tick compacts immediately even with zero new transcript changes.
    reopened.scan_roots(&roots, &[], now_ms() + SETTLED_MS, SCAN_BYTES).unwrap();
    let compacted_len = fs::metadata(&cursors_path).unwrap().len();
    assert_eq!(compacted_len, reopened.compact_len);
    assert!(compacted_len < bloated_len / 10, "compacted={compacted_len} vs bloated={bloated_len}");
}

#[test]
fn steady_state_scan_skips_cold_stats_and_catches_posix_appends_and_new_files() {
    let desk = Desk::new("steady-scan");
    let old_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for n in 0..100 {
        let p = desk.claude(&format!("cold-{n}.jsonl"));
        append(&p, &[user("go"), said(&format!("c{n}"), 1, "end_turn")]);
        fs::OpenOptions::new().append(true).open(&p).unwrap().set_modified(old_time).unwrap();
    }
    let recent = desk.claude("recent.jsonl");
    append(&recent, &[user("go"), said("r1", 1, "end_turn")]);
    let settled_recent = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    fs::OpenOptions::new().append(true).open(&recent).unwrap().set_modified(settled_recent).unwrap();
    let open_old = desk.claude("open-old.jsonl");
    append(&open_old, &[user("go"), said("o1", 1, "tool_use")]);
    fs::OpenOptions::new().append(true).open(&open_old).unwrap().set_modified(std::time::SystemTime::now()).unwrap();

    let roots = SourceRoots { home: Some(desk.home.clone()), relay_state_dir: None };
    let t0 = now_ms();
    let mut l = desk.open();
    assert_eq!(l.scan_roots(&roots, &[], t0, SCAN_BYTES).unwrap().added, 101);
    assert!(l.dir_cache.warmed);
    assert_eq!(l.dir_cache.last_file_stats, 102);

    // Steady-state scan with no directory changes skips the 100 >24h closed files completely!
    assert_eq!(l.scan_roots(&roots, &[], t0 + 1000, SCAN_BYTES).unwrap().added, 0);
    assert_eq!(l.dir_cache.last_file_stats, 2, "only recent (<24h) and open-turn files should be statted");

    // 1. POSIX file append to `recent` (<24h) updates file mtime without touching parent project-dir mtime:
    let proj_dir = recent.parent().unwrap().to_path_buf();
    let frozen_dir_mtime = fs::symlink_metadata(&proj_dir).unwrap().modified().unwrap();
    append(&recent, &[user("more"), said("r2", 1, "end_turn")]);
    // Pin parent dir mtime just in case, proving detection does NOT rely on dir mtime for appends.
    let _ = File::open(&proj_dir).and_then(|d| d.set_modified(frozen_dir_mtime));
    assert_eq!(l.scan_roots(&roots, &[], now_ms() + SETTLED_MS, SCAN_BYTES).unwrap().added, 1);

    // 2. Completing `open_old` (open.is_some()) is detected even if its cached mtime was >24h old:
    if let Some(cf) = l.dir_cache.files.get_mut(&open_old) {
        cf.mtime = now_ms() - 48 * 3_600_000;
    }
    append(&open_old, &[said("o2", 1, "end_turn")]);
    let _ = File::open(&proj_dir).and_then(|d| d.set_modified(frozen_dir_mtime));
    assert_eq!(l.scan_roots(&roots, &[], now_ms() + SETTLED_MS, SCAN_BYTES).unwrap().added, 1);

    // 3. Live `transcript_path` label on a >24h closed transcript detects new turns immediately:
    let cold0 = desk.claude("cold-0.jsonl");
    append(&cold0, &[user("resumed"), said("c0-next", 1, "end_turn")]);
    let _ = File::open(&proj_dir).and_then(|d| d.set_modified(frozen_dir_mtime));
    let labels = vec![cold0.to_string_lossy().into_owned()];
    assert_eq!(l.scan_roots(&roots, &labels, now_ms() + SETTLED_MS, SCAN_BYTES).unwrap().added, 1);

    // 4. Creating a brand-new transcript updates project-dir mtime and discovers the new file:
    std::thread::sleep(std::time::Duration::from_millis(5));
    let brand_new = desk.claude("brand-new.jsonl");
    append(&brand_new, &[user("fresh"), said("bn1", 1, "end_turn")]);
    assert_eq!(l.scan_roots(&roots, &[], now_ms() + SETTLED_MS, SCAN_BYTES).unwrap().added, 1);
}
