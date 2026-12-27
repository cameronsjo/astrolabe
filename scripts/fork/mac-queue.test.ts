// FORK(mac-queue): scripts/fork/drop-waiting-builds against a gh stand-in, and
// the workflow that runs it.
import { test, expect, beforeEach, afterEach } from "bun:test";
import { mkdtempSync, writeFileSync, readFileSync, rmSync, chmodSync, mkdirSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const ROOT = join(import.meta.dir, "../..");
const SCRIPT = join(ROOT, "scripts/fork/drop-waiting-builds");
const skip = process.platform === "win32" || spawnSync("jq", ["--version"]).status !== 0;
const REPO = "o/r";
const WFS = ["ci.yml", "fork-browser.yml", "fork-mac-build.yml"];
let dir = "";

// Answers GETs from $FIX/<path, / as _>.json; logs each cancel to $FIX/cancelled.
const GH = `#!/bin/bash
printf '%s\\n' "$*" >> "$FIX/calls"
if [ "$2" = -X ]; then
  [[ $3 = POST && $4 =~ /actions/runs/([0-9]+)/cancel$ ]] || exit 3
  echo "\${BASH_REMATCH[1]}" >> "$FIX/cancelled"
  [ "\${BASH_REMATCH[1]}" != "$ENDED" ]; exit
fi
path=\${2%%\\?*}; f="$FIX/\${path//\\//_}.json"
[ -f "$f" ] || { echo "HTTP 502" >&2; exit 1; }
jq -rc "$4" "$f"
`;

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "mac-queue-"));
  mkdirSync(join(dir, "bin"));
  writeFileSync(join(dir, "bin/gh"), GH);
  chmodSync(join(dir, "bin/gh"), 0o755);
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

// How one workflow run of a commit stands.
// built: a macOS job finished, the next one is in line again (sign after build).
// broken: a job failed while another macOS job still waits.
type State = "waiting" | "started" | "built" | "broken" | "passed" | "failed" | "cancelled" | "linux";
type Commit = { states: [State, State, State]; attempt?: number };
const all = (s: State): Commit => ({ states: [s, s, s] });
// Shas in no order: only run ids tell which commit is newer.
const sha = (n: number) => String([0, 3, 1, 4, 2, 5][n]).repeat(40);
// The run ids of commit n (1 is the oldest): n1, n2, n3 in WFS order.
const ids = (n: number) => WFS.map((_, i) => n * 10 + i + 1);

const save = (path: string, body: unknown) => writeFileSync(join(dir, path.replaceAll("/", "_") + ".json"), JSON.stringify(body));

// commits: oldest first.
function queue(commits: Commit[]) {
  WFS.forEach((wf, i) => {
    const runs = commits.map((c, n) => {
      const s = c.states[i], done = { passed: "success", failed: "failure", cancelled: "cancelled" }[s as string];
      return { id: ids(n + 1)[i], head_sha: sha(n + 1), status: done ? "completed" : "queued", conclusion: done ?? null, run_attempt: c.attempt ?? 1 };
    });
    save(`repos/${REPO}/actions/workflows/${wf}/runs`, { workflow_runs: runs.reverse() });
    commits.forEach((c, n) => save(`repos/${REPO}/actions/runs/${ids(n + 1)[i]}/jobs`, {
      jobs: [
        { labels: ["ubuntu-latest"], status: c.states[i] === "waiting" ? "queued" : "in_progress", conclusion: null },
        { labels: ["macos-26"], ...({ started: { status: "in_progress", conclusion: null }, built: { status: "completed", conclusion: "success" } }[c.states[i] as string] ?? { status: "queued", conclusion: null }) },
        { labels: ["macos-15"], ...(c.states[i] === "broken" ? { status: "completed", conclusion: "failure" } : { status: "queued", conclusion: null }) },
        // A job its own `if` skipped never had a machine.
        { labels: ["macos-26"], status: "completed", conclusion: "skipped" },
      ],
    }));
  });
}
function run(args: string[] = [], env: Record<string, string> = {}) {
  const r = spawnSync("bash", [SCRIPT, ...args], { encoding: "utf8", env: { ...process.env, PATH: `${join(dir, "bin")}:${process.env.PATH}`, FIX: dir, REPO, ...env } });
  const f = join(dir, "cancelled");
  return { code: r.status, out: r.stdout + r.stderr, cancelled: existsSync(f) ? readFileSync(f, "utf8").trim().split("\n").map(Number).sort((a, b) => a - b) : [] };
}

test.skipIf(skip)("with a commit under way, everything waiting between it and the newest goes", () => {
  queue([all("started"), all("waiting"), all("waiting"), all("waiting")]);
  const r = run();
  expect(r.code).toBe(0);
  expect(r.cancelled).toEqual([...ids(2), ...ids(3)]);
});

test.skipIf(skip)("with nothing under way, the oldest one waiting stays, so a run of merges can't starve every build", () => {
  queue([all("passed"), all("waiting"), all("waiting"), all("waiting")]);
  expect(run().cancelled).toEqual(ids(3));
});

test.skipIf(skip)("a commit with one workflow on a macOS machine keeps all three", () => {
  queue([{ states: ["waiting", "waiting", "started"] }, { states: ["passed", "waiting", "waiting"] }, all("waiting")]);
  expect(run().cancelled).toEqual([]);
});

test.skipIf(skip)("a commit whose Linux jobs alone started still counts as waiting", () => {
  queue([all("started"), all("linux"), all("waiting")]);
  expect(run().cancelled).toEqual(ids(2));
});

test.skipIf(skip)("a commit that failed or was half cancelled doesn't count as under way, and loses only what waits", () => {
  queue([{ states: ["failed", "waiting", "started"] }, { states: ["cancelled", "waiting", "waiting"] }, all("waiting"), all("waiting"), all("waiting")]);
  // Commit 3 is the oldest that can still ship, so it stays.
  expect(run().cancelled).toEqual([ids(1)[1], ids(2)[1], ids(2)[2], ...ids(4)]);
});

test.skipIf(skip)("a commit re-run by hand stays", () => {
  queue([all("started"), { ...all("waiting"), attempt: 2 }, all("waiting"), all("waiting")]);
  expect(run().cancelled).toEqual(ids(3));
});

test.skipIf(skip)("a push that lands between the reads is never taken for an old commit", () => {
  queue([all("started"), all("waiting"), all("waiting")]);
  // Commit 3 is in the last list alone.
  for (const wf of WFS.slice(0, 2)) {
    const path = `repos/${REPO}/actions/workflows/${wf}/runs`, f = join(dir, path.replaceAll("/", "_") + ".json");
    save(path, { workflow_runs: JSON.parse(readFileSync(f, "utf8")).workflow_runs.filter((r: { head_sha: string }) => r.head_sha !== sha(3)) });
  }
  expect(run().cancelled).toEqual(ids(2));
  // Nothing reads master on its own: that answer can be older than the lists.
  expect(readFileSync(join(dir, "calls"), "utf8")).not.toContain("/commits");
});

test.skipIf(skip)("a commit whose app is built and waits to be signed is under way", () => {
  queue([{ states: ["passed", "passed", "built"] }, all("waiting"), all("waiting")]);
  expect(run().cancelled).toEqual(ids(2));
});

test.skipIf(skip)("a commit with a failed job isn't under way while the rest of its run waits", () => {
  queue([{ states: ["passed", "passed", "broken"] }, all("waiting"), all("waiting"), all("waiting")]);
  // Commit 2 is the oldest that can still ship.
  expect(run().cancelled).toEqual(ids(3));
});

test.skipIf(skip)("the oldest one waiting stays even behind a commit re-run by hand", () => {
  queue([{ ...all("waiting"), attempt: 2 }, all("waiting"), all("waiting"), all("waiting")]);
  expect(run().cancelled).toEqual(ids(3));
});

test.skipIf(skip)("it reads pushes to master alone, so a build started by hand is never seen", () => {
  queue([all("waiting")]);
  run();
  for (const wf of WFS) expect(readFileSync(join(dir, "calls"), "utf8")).toContain(`/${wf}/runs?event=push&branch=master&per_page=100 `);
});

test.skipIf(skip)("--dry-run cancels nothing and says what it would", () => {
  queue([all("started"), all("waiting"), all("waiting")]);
  const r = run(["--dry-run"]);
  expect(r.code).toBe(0);
  expect(r.cancelled).toEqual([]);
  expect(r.out).toContain("cancel fork-mac-build.yml (run 23)");
});

test.skipIf(skip)("a read that fails cancels nothing", () => {
  for (const gone of [`repos/${REPO}/actions/workflows/fork-mac-build.yml/runs`, `repos/${REPO}/actions/runs/22/jobs`]) {
    queue([all("started"), all("waiting"), all("waiting")]);
    rmSync(join(dir, gone.replaceAll("/", "_") + ".json"));
    const r = run();
    expect(r.code).toBe(1);
    expect(r.out).toContain("nothing cancelled");
    expect(r.cancelled).toEqual([]);
  }
});

test.skipIf(skip)("a run that ended meanwhile is a warning, and the rest still go", () => {
  queue([all("started"), all("waiting"), all("waiting")]);
  const r = run([], { ENDED: "21" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("::warning::could not cancel run 21");
  expect(r.cancelled).toEqual(ids(2));
});

test("the workflows: only the script's job can cancel runs, and it never touches the relay's tests", () => {
  const yml = readFileSync(join(ROOT, ".github/workflows/fork-mac-queue.yml"), "utf8").replace(/\r\n/g, "\n");
  expect(yml).toContain("\npermissions:\n  contents: read\n\njobs:\n");
  expect(yml).toContain("    permissions:\n      contents: read\n      actions: write\n");
  expect(yml).toContain("  push:\n    branches: [master]\n");
  const script = readFileSync(SCRIPT, "utf8");
  expect(script).toContain(`workflows=(${WFS.join(" ")})`);
  const latest = readFileSync(join(ROOT, "scripts/fork/app-latest"), "utf8");
  for (const wf of WFS) expect(latest).toContain(`.github/workflows/${wf}`);
});
