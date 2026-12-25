// FORK(browser): tests for scripts/fork/sync-upstream's remote detection and
// self-healing (cameronsjo/herdr-app#127), against local bare repos standing in
// for github.com/herdrdev/herdr-app and github.com/cameronsjo/astrolabe through
// insteadOf rewrites in a throwaway global git config. Nothing here touches the
// network. Runs under /bin/bash on macOS (3.2), the oldest bash that runs it.
import { test, expect, beforeEach, afterEach } from "bun:test";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, rmSync, chmodSync, readdirSync, realpathSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync, spawnSync } from "node:child_process";

const SCRIPT = join(import.meta.dir, "sync-upstream");
const BASH = existsSync("/bin/bash") ? "/bin/bash" : "bash";
const skip = process.platform === "win32";
const UP_URL = "https://github.com/herdrdev/herdr-app.git";
const FORK_URL = "git@github.com:cameronsjo/astrolabe.git";
// The fork's name until 2026-12-25: a clone from then still has it.
const FORK_URL_WAS = "git@github.com:cameronsjo/herdr-app.git";
// Mixed-case spellings, rewritten to mixed-case paths so `git remote get-url`
// still returns a mixed-case URL (GitHub slugs are case-insensitive).
const UP_URL_MIXED = "https://github.com/HerdrDev/herdr-app.git";
const FORK_URL_MIXED = "git@github.com:CameronSjo/Astrolabe.git";

let dir = "", up = "", fork = "", root = "", wts = "", env: Record<string, string> = {};

// No background maintenance or auto-gc racing the temp-directory cleanup.
const GIT_QUIET = ["-c", "maintenance.auto=false", "-c", "gc.auto=0"];

function git(cwd: string, ...args: string[]) {
  return execFileSync("git", [...GIT_QUIET, ...args], { cwd, encoding: "utf8", env }).trim();
}

function commit(cwd: string, file: string, body: string, msg: string) {
  writeFileSync(join(cwd, file), body);
  git(cwd, "add", file);
  git(cwd, "commit", "-qm", msg);
}

// Reviewed by default: upstream as it is now. undefined leaves the variable unset.
function run(extra: Record<string, string | undefined> = {}) {
  extra = { REVIEWED_UPSTREAM: git(up, "rev-parse", "master"), ...extra };
  const r = spawnSync(BASH, [join(root, "scripts/fork/sync-upstream")], { cwd: root, encoding: "utf8", env: { ...env, ...extra } });
  return { rc: r.status, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

function syncWorktrees() {
  return existsSync(wts) ? readdirSync(wts).filter((d) => d.startsWith("sync-upstream-")).sort() : [];
}

function syncBranches() {
  return git(root, "for-each-ref", "--format=%(refname:short)", "refs/heads/sync/upstream-*").split("\n").filter(Boolean).sort();
}

beforeEach(() => {
  if (skip) return;
  dir = realpathSync(mkdtempSync(join(tmpdir(), "sync-upstream-test-")));
  up = join(dir, "herdrdev/herdr-app.git");
  fork = join(dir, "cameronsjo/astrolabe.git");
  root = join(dir, "herdr-app");
  wts = join(dir, "herdr-app-worktrees");
  const gitconfig = join(dir, "gitconfig");
  writeFileSync(gitconfig, [
    "[user]", "\tname = t", "\temail = t@t",
    "[init]", "\tdefaultBranch = master",
    // The script's own git calls too.
    "[maintenance]", "\tauto = false",
    "[gc]", "\tauto = 0",
    `[url "${up}"]`, `\tinsteadOf = ${UP_URL}`,
    `[url "${fork}"]`, `\tinsteadOf = ${FORK_URL}`,
    `[url "${join(dir, "was/cameronsjo/herdr-app.git")}"]`, `\tinsteadOf = ${FORK_URL_WAS}`,
    `[url "${join(dir, "mixed/HerdrDev/herdr-app.git")}"]`, `\tinsteadOf = ${UP_URL_MIXED}`,
    `[url "${join(dir, "mixed/CameronSjo/Astrolabe.git")}"]`, `\tinsteadOf = ${FORK_URL_MIXED}`,
  ].join("\n") + "\n");
  env = { ...process.env, GIT_CONFIG_GLOBAL: gitconfig, GIT_CONFIG_NOSYSTEM: "1" } as Record<string, string>;
  // Upstream: one commit. The fork: upstream's commit, the script, a fork commit.
  const seed = join(dir, "seed");
  git(dir, "init", "-q", seed);
  commit(seed, "shared.txt", "base\n", "upstream base");
  git(dir, "init", "-q", "--bare", up);
  git(seed, "push", "-q", up, "master");
  mkdirSync(join(seed, "scripts/fork"), { recursive: true });
  writeFileSync(join(seed, "scripts/fork/sync-upstream"), readFileSync(SCRIPT, "utf8"));
  chmodSync(join(seed, "scripts/fork/sync-upstream"), 0o755);
  git(seed, "add", ".");
  git(seed, "commit", "-qm", "fork: the script");
  commit(seed, "fork.txt", "fork\n", "fork commit");
  git(dir, "init", "-q", "--bare", fork);
  git(seed, "push", "-q", fork, "master");
  // Under their own parent: on a case-insensitive filesystem, mixed/CameronSjo
  // beside cameronsjo would be the same directory.
  for (const at of [["mixed/HerdrDev", "herdr-app.git", up], ["mixed/CameronSjo", "Astrolabe.git", fork], ["was/cameronsjo", "herdr-app.git", fork]]) {
    mkdirSync(join(dir, at[0]!), { recursive: true });
    symlinkSync(at[2]!, join(dir, at[0]!, at[1]!));
  }
  // The local layout: one remote, origin = the fork.
  git(dir, "clone", "-q", FORK_URL, root);
});

afterEach(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

test.skipIf(skip)("already current: adds a fetch-only upstream remote and creates nothing", () => {
  const r = run();
  expect(r.out).toContain("added remote upstream");
  expect(r.out).toContain("upstream is remote upstream, the fork is remote origin");
  expect(r.out).toContain("already current");
  expect(r.rc).toBe(0);
  expect(git(root, "remote", "get-url", "--push", "upstream")).toBe("DISABLED");
  expect(syncWorktrees()).toEqual([]);
  expect(syncBranches()).toEqual([]);
});

test.skipIf(skip)("cloud layout: finds origin = upstream and fork = the fork by URL, adds nothing", () => {
  git(root, "remote", "rename", "origin", "fork");
  git(root, "remote", "add", "origin", UP_URL);
  const r = run();
  expect(r.out).toContain("upstream is remote origin, the fork is remote fork");
  expect(r.out).not.toContain("added remote");
  expect(r.rc).toBe(0);
  expect(git(root, "remote").split("\n").sort()).toEqual(["fork", "origin"]);
});

test.skipIf(skip)("no remote for the fork: exit 2, names the remotes", () => {
  git(root, "remote", "set-url", "origin", "https://example.com/other.git");
  const r = run();
  expect(r.rc).toBe(2);
  expect(r.out).toContain("no remote points at cameronsjo/astrolabe");
});

test.skipIf(skip)("a clone made under the fork's old name still syncs", () => {
  git(root, "remote", "set-url", "origin", FORK_URL_WAS);
  const r = run();
  expect(r.out).toContain("upstream is remote upstream, the fork is remote origin");
  expect(r.out).toContain("already current");
  expect(r.rc).toBe(0);
});

test.skipIf(skip)("mixed-case remote URLs are found and accepted, and upstream's pushes disabled", () => {
  git(root, "remote", "set-url", "origin", FORK_URL_MIXED);
  git(root, "remote", "add", "upstream", UP_URL_MIXED);
  // The checks see the URL as configured, through a mixed-case path.
  expect(git(root, "remote", "get-url", "origin")).toContain("CameronSjo/Astrolabe");
  const r = run();
  expect(r.out).toContain("upstream is remote upstream, the fork is remote origin");
  expect(r.out).not.toContain("error");
  expect(r.out).toContain("already current");
  expect(r.rc).toBe(0);
  expect(git(root, "remote", "get-url", "--push", "upstream")).toBe("DISABLED");
});

test.skipIf(skip)("sweeps merged sync worktrees and branches, keeps unmerged ones", () => {
  git(root, "worktree", "add", "-q", join(wts, "sync-upstream-20200101"), "-b", "sync/upstream-20200101", "origin/master");
  git(root, "branch", "sync/upstream-20200102", "origin/master~1");
  const keep = join(wts, "sync-upstream-20200103");
  git(root, "worktree", "add", "-q", keep, "-b", "sync/upstream-20200103", "origin/master");
  commit(keep, "unmerged.txt", "x\n", "not on the fork yet");
  git(root, "branch", "sync/upstream-20200106", "sync/upstream-20200103");
  const dirty = join(wts, "sync-upstream-20200104");
  git(root, "worktree", "add", "-q", dirty, "-b", "sync/upstream-20200104", "origin/master");
  writeFileSync(join(dirty, "wip.txt"), "uncommitted\n");
  const r = run();
  expect(r.rc).toBe(0);
  expect(r.out).toContain("removed merged sync worktree");
  expect(r.out).toContain("deleted merged sync branch sync/upstream-20200102");
  expect(syncWorktrees()).toEqual(["sync-upstream-20200103", "sync-upstream-20200104"]);
  // 20200106: unmerged and checked out nowhere, so only the ancestry check keeps it.
  expect(syncBranches()).toEqual(["sync/upstream-20200103", "sync/upstream-20200104", "sync/upstream-20200106"]);
});

test.skipIf(skip)("a locked merged worktree is left in place, and the run still succeeds", () => {
  const locked = join(wts, "sync-upstream-20200105");
  git(root, "worktree", "add", "-q", locked, "-b", "sync/upstream-20200105", "origin/master");
  git(root, "worktree", "lock", locked);
  const r = run();
  expect(r.out).toContain("left merged sync worktree");
  expect(r.out).toContain("already current");
  expect(r.rc).toBe(0);
  expect(syncWorktrees()).toEqual(["sync-upstream-20200105"]);
});

test.skipIf(skip)("a clean merge gets past the conflict check to regeneration", () => {
  // Upstream adds a new file: nothing conflicts. Regeneration then stops on the
  // fixture's missing Cargo.toml (or bun), which is past what this test pins.
  const u = join(dir, "u");
  git(dir, "clone", "-q", UP_URL, u);
  commit(u, "new-upstream.txt", "new\n", "upstream adds a file");
  git(u, "push", "-q", "origin", "master");
  const r = run();
  expect(r.out).not.toContain("Conflicts remain");
  expect(r.out).toMatch(/regenerating|bun not found/);
});

test.skipIf(skip)("REVIEWED_UPSTREAM stops the run when upstream is at another commit, before anything is made", () => {
  const u = join(dir, "u");
  git(dir, "clone", "-q", UP_URL, u);
  commit(u, "fork.txt", "upstream\n", "the reviewed commit");
  const reviewed = git(u, "rev-parse", "HEAD");
  commit(u, "later.txt", "later\n", "pushed after the review");
  git(u, "push", "-q", "origin", "master");
  const r = run({ REVIEWED_UPSTREAM: reviewed });
  expect(r.rc).toBe(2);
  expect(r.out).toContain("not the reviewed " + reviewed);
  expect(syncWorktrees()).toEqual([]);
  // The commit it is at now is let through, and so is resuming that merge.
  const now = git(u, "rev-parse", "HEAD");
  for (const out of [run({ REVIEWED_UPSTREAM: now }), run({ REVIEWED_UPSTREAM: now })]) {
    expect(out.rc).toBe(1);
    expect(out.out).toContain("Conflicts remain");
  }
  const other = run({ REVIEWED_UPSTREAM: reviewed });
  expect(other.rc).toBe(2);
  expect(other.out).toContain("an unfinished sync in " + join(wts, syncWorktrees()[0]!) + " is merging " + now);
});

for (const bad of [undefined, "", "HEAD", "abc123"])
  test.skipIf(skip)("REVIEWED_UPSTREAM that is not a full commit stops the run: " + (bad === undefined ? "unset" : JSON.stringify(bad)), () => {
    const u = join(dir, "u");
    git(dir, "clone", "-q", UP_URL, u);
    commit(u, "new-upstream.txt", "new\n", "upstream adds a file");
    git(u, "push", "-q", "origin", "master");
    const r = run({ REVIEWED_UPSTREAM: bad });
    expect(r.rc).toBe(2);
    expect(r.out).toContain("set REVIEWED_UPSTREAM to the full 40-character upstream commit");
    expect(syncWorktrees()).toEqual([]);
  });

test.skipIf(skip)("a merge in progress from an earlier day is resumed, not swept or duplicated", () => {
  const u = join(dir, "u");
  git(dir, "clone", "-q", UP_URL, u);
  commit(u, "fork.txt", "upstream\n", "upstream touches fork.txt");
  git(u, "push", "-q", "origin", "master");
  const old = join(wts, "sync-upstream-20200101");
  git(root, "remote", "add", "upstream", UP_URL);
  git(root, "fetch", "-q", "upstream");
  git(root, "worktree", "add", "-q", old, "-b", "sync/upstream-20200101", "origin/master");
  spawnSync("git", [...GIT_QUIET, "merge", "--no-commit", "--no-ff", "upstream/master"], { cwd: old, env });
  expect(existsSync(join(root, ".git/worktrees/sync-upstream-20200101/MERGE_HEAD"))).toBe(true);
  const r = run();
  expect(r.out).toContain("resuming the earlier sync on sync/upstream-20200101");
  expect(r.out).toContain("Conflicts remain");
  expect(r.rc).toBe(1);
  expect(syncWorktrees()).toEqual(["sync-upstream-20200101"]);
});

test.skipIf(skip)("a merge in progress is resumed, not swept or skipped", () => {
  // Upstream changes the file the fork also changed: the merge conflicts.
  const u = join(dir, "u");
  git(dir, "clone", "-q", UP_URL, u);
  commit(u, "fork.txt", "upstream\n", "upstream touches fork.txt");
  git(u, "push", "-q", "origin", "master");
  const first = run();
  if (first.rc !== 1) console.log(first.out);
  expect(first.rc).toBe(1);
  expect(first.out).toContain("Conflicts remain");
  const made = syncWorktrees();
  expect(made.length).toBe(1);
  // A merged stale worktree beside it still goes; the conflicted one stays.
  git(root, "worktree", "add", "-q", join(wts, "sync-upstream-20200101"), "-b", "sync/upstream-20200101", "origin/master");
  const again = run();
  expect(again.rc).toBe(1);
  expect(again.out).toContain("Conflicts remain");
  expect(syncWorktrees()).toEqual(made);
});

test.skipIf(skip)("a deleted sync worktree is pruned, so its merged branch is swept", () => {
  const gone = join(wts, "sync-upstream-20200107");
  git(root, "worktree", "add", "-q", gone, "-b", "sync/upstream-20200107", "origin/master");
  rmSync(gone, { recursive: true, force: true });
  const r = run();
  expect(r.out).not.toContain("error:");
  expect(r.out).toContain("deleted merged sync branch sync/upstream-20200107");
  expect(r.rc).toBe(0);
  expect(git(root, "worktree", "list", "--porcelain")).not.toContain("sync-upstream-20200107");
  expect(syncBranches()).toEqual([]);
});

test.skipIf(skip)("a sync worktree whose status fails reads as dirty and is kept, quietly", () => {
  const broken = join(wts, "sync-upstream-20200108");
  git(root, "worktree", "add", "-q", broken, "-b", "sync/upstream-20200108", "origin/master");
  // A corrupt index: rev-parse still finds the git dir, `git status` fails.
  writeFileSync(join(root, ".git/worktrees/sync-upstream-20200108/index"), "not an index\n");
  expect(spawnSync("git", [...GIT_QUIET, "status", "--porcelain"], { cwd: broken, env }).status).not.toBe(0);
  const r = run();
  // The inherited ERR trap must not fire inside the failed substitution (bash 3.2).
  expect(r.out).not.toContain("error: line");
  expect(r.out).not.toContain("removed merged sync worktree");
  expect(r.out).toContain("already current");
  expect(r.rc).toBe(0);
  expect(syncWorktrees()).toEqual(["sync-upstream-20200108"]);
  expect(syncBranches()).toEqual(["sync/upstream-20200108"]);
});
