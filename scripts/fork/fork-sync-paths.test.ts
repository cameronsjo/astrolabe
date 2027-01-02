// FORK(sync-guard): tests for .github/workflows/fork-sync-paths.yml. The step's
// script is taken from the workflow file as is and run against a gh stand-in
// that lists the PR's files, with the event fields the workflow passes in env.
import { test, expect, beforeAll, afterAll } from "bun:test";
import { mkdtempSync, writeFileSync, readFileSync, rmSync, chmodSync, mkdirSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const WORKFLOW = join(import.meta.dir, "../../.github/workflows/fork-sync-paths.yml");
const yml = readFileSync(WORKFLOW, "utf8").replace(/\r\n/g, "\n");
const skip = process.platform === "win32";
let dir = "";

// The n-th `run: |` block of the workflow, its 10-space indent removed; it ends
// at the first line indented less.
function runBlock(n: number) {
  const lines = yml.split("        run: |\n")[n].split("\n");
  const end = lines.findIndex((l) => l.trim() !== "" && !l.startsWith("          "));
  return lines.slice(0, end < 0 ? undefined : end).map((l) => l.slice(10)).join("\n") + "\n";
}

beforeAll(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "fork-sync-paths-test-"));
  writeFileSync(join(dir, "mark.sh"), runBlock(1));
  writeFileSync(join(dir, "step.sh"), runBlock(2));
  writeFileSync(join(dir, "report.sh"), runBlock(3));
  mkdirSync(join(dir, "bin"));
  // `pulls/7` is the PR's live state (what the rules read); anything else lists files or PRs.
  writeFileSync(join(dir, "bin/gh"), `#!/bin/bash\necho "$*" >> "${dir}/gh.log"\ncase "$*" in\n  "api repos/cameronsjo/herdr-app/pulls/7") [ -n "$STUB_PR_FAIL" ] && exit 1; printf '%s\\n' "$STUB_PR" ;;\n  *) printf '%s\\n' "$STUB_FILES" ;;\nesac\n`);
  chmodSync(join(dir, "bin/gh"), 0o755);
  // The App's key, which every report() signs with.
  const g = spawnSync("openssl", ["genrsa", "-out", join(dir, "test-key.pem"), "2048"], { encoding: "utf8" });
  expect(g.status, g.stderr).toBe(0);
  spawnSync("openssl", ["rsa", "-in", join(dir, "test-key.pem"), "-pubout", "-out", join(dir, "test-key.pub")]);
});
afterAll(() => { if (dir) rmSync(dir, { recursive: true, force: true }); });

// The PR as the API reads it now; `eventSha` is the head the run's event named (a re-run keeps an old one).
// A file is its name, or the files API's object (patch, previous_filename). A bare
// name under .github/workflows/ gets a patch with one harmless added line.
type File = string | { filename: string; patch?: string | null; previous_filename?: string; status?: string };
const fileJson = (f: File) =>
  typeof f !== "string" ? f : f.startsWith(".github/workflows/") ? { filename: f, patch: "@@ -1 +1 @@\n-  timeout-minutes: 5\n+  timeout-minutes: 9" } : { filename: f };
type Pr = { ref?: string; repo?: string | null; title?: string; auto?: boolean; files: File[]; changed?: number; eventSha?: string; rawPr?: string; prFails?: boolean };
const HEAD = "a".repeat(40);
function check(pr: Pr) {
  rmSync(join(dir, "sync-paths.txt"), { force: true });
  const r = spawnSync("bash", [join(dir, "step.sh")], {
    encoding: "utf8",
    env: {
      PATH: `${join(dir, "bin")}:${process.env.PATH}`,
      RUNNER_TEMP: dir,
      REPO: "cameronsjo/herdr-app", PR: "7", EVENT_HEAD_SHA: pr.eventSha ?? HEAD,
      STUB_PR_FAIL: pr.prFails ? "1" : "",
      STUB_PR: pr.rawPr ?? JSON.stringify({
        head: { sha: HEAD, ref: pr.ref ?? "fix/thing", repo: pr.repo === null ? null : { full_name: pr.repo ?? "cameronsjo/herdr-app" } },
        title: pr.title ?? "fix: a thing",
        auto_merge: pr.auto ? { merge_method: "merge" } : null,
        changed_files: pr.changed ?? pr.files.length,
      }),
      STUB_FILES: JSON.stringify(pr.files.map(fileJson)),
    },
  });
  const log = existsSync(join(dir, "sync-paths.txt")) ? readFileSync(join(dir, "sync-paths.txt"), "utf8") : "";
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? ""), log };
}

test.skipIf(skip)("the rules step leaves its whole output in the file the App step posts", () => {
  const r = check({ ref: "claude/x", files: ["scripts/fork/mac-sign"] });
  expect(r.code).toBe(1);
  expect(r.log).toContain("would merge without a person");
  expect(r.log).toContain("  scripts/fork/mac-sign");
  expect(r.log).toBe(r.out);
});

test("it runs again when auto-merge is turned on or off, and on every push", () => {
  const types = yml.match(/types: \[([^\]]*)\]/)![1].split(",").map((s) => s.trim());
  for (const t of ["opened", "synchronize", "reopened", "edited", "auto_merge_enabled", "auto_merge_disabled"]) expect(types).toContain(t);
  expect(yml).toContain("pull_request_target:");
  // PRs to master alone: the ruleset requires the check there, and the environment deploys there alone.
  expect(yml).toContain("    branches: [master]\n");
  // What it judges comes from the PR's live state, not the event (a re-run replays an old event).
  expect(yml).toContain("EVENT_HEAD_SHA: ${{ github.event.pull_request.head.sha }}");
  expect(yml).not.toContain("github.event.pull_request.auto_merge");
  expect(yml).not.toContain("github.event.pull_request.title");
});

test.skipIf(skip)("the rules read the PR's live state from the API", () => {
  rmSync(join(dir, "gh.log"), { force: true });
  expect(check({ auto: true, files: ["scripts/fork/mac-sign"] }).code).toBe(1);
  expect(readFileSync(join(dir, "gh.log"), "utf8")).toContain("api repos/cameronsjo/herdr-app/pulls/7\n");
});

test.skipIf(skip)("a run whose event names an old head fails: its result would describe another commit", () => {
  const r = check({ eventSha: "b".repeat(40), files: ["src/a.rs"] });
  expect(r.code).toBe(1);
  expect(r.out).toContain(`the PR's head is now ${HEAD}`);
});

test.skipIf(skip)("a live read that fails or comes back empty fails closed", () => {
  expect(check({ prFails: true, files: ["src/a.rs"] }).code).toBe(1);
  expect(check({ rawPr: "{}", files: ["src/a.rs"] }).code).toBe(1);
  expect(check({ rawPr: JSON.stringify({ head: { sha: null } }), files: ["src/a.rs"] }).code).toBe(1);
});

test.skipIf(skip)("a head whose repository is gone counts as a foreign head", () => {
  expect(check({ repo: null, files: [".mcp.json"] }).code).toBe(1);
});

test.skipIf(skip)("auto-merge on a person's branch touching a protected path fails", () => {
  const r = check({ auto: true, files: ["scripts/fork/mac-sign"] });
  expect(r.code).toBe(1);
  expect(r.out).toContain("auto-merge is on");
});

test.skipIf(skip)("auto-merge with no protected path passes", () => {
  expect(check({ auto: true, files: ["src/main.rs", "docs/fork/CHANGES.md"] }).code).toBe(0);
});

test.skipIf(skip)("a person's branch without auto-merge passes, protected paths or not", () => {
  expect(check({ files: ["scripts/fork/mac-sign", ".github/workflows/fork-sync-paths.yml"] }).code).toBe(0);
});

for (const path of [".github/workflows/fork-sync-paths.yml", ".github/actions/x/action.yml", ".github/CODEOWNERS", ".claude/settings.json", ".claude/agents/a.md", ".mcp.json", "docs/fork/weekly-sync.md", "docs/fork/auto-merge.md", "docs/fork/runbooks/install-the-relay.md", "docs/browser-dev.md", "CLAUDE.md"]) {
  test.skipIf(skip)(`a claude/* branch touching ${path} fails`, () => {
    expect(check({ ref: "claude/project-thread-x", files: ["src/a.rs", path] }).code).toBe(1);
  });
}

// scripts/fork/: only the scripts handed a signing or tracker key stay protected.
for (const path of ["scripts/fork/mac-sign", "scripts/fork/mac-notarize", "scripts/fork/queue-linear", "scripts/fork/macos-entitlements.plist", "scripts/fork/verify-helpers", "scripts/fork/app-latest", "scripts/fork/app-install", "scripts/fork/app-install.test.ts", "scripts/browser-daily"]) {
  test.skipIf(skip)(`a claude/* branch touching ${path} fails`, () => {
    const r = check({ ref: "claude/project-thread-x", files: ["defaults/mods/a/index.js", path] });
    expect(r.code).toBe(1);
    expect(r.log).toContain(`  ${path}`);
  });
}

// Fork scripts and tests, and workflow edits that leave secrets, tokens,
// permissions and triggers alone, merge on the session's review (2026-12-12).
for (const path of [
  "scripts/fork/sync-upstream", "scripts/fork/sync-upstream.test.ts", "scripts/fork/seams",
  "scripts/fork/fork-sync-paths.test.ts", "scripts/fork/fork-workflow-filters.test.ts", "scripts/fork/fork-mac-build-spctl.test.ts",
  "scripts/fork/browser-daily-signing.test.ts",
  "scripts/fork/app-update.test.ts", "scripts/fork/stamp-version",
  "scripts/fork/toolchain.sh", "scripts/fork/bootstrap", "scripts/fork/bootstrap.test.ts",
  "scripts/fork/astrolabe-asks.test.ts", "scripts/fork/decisions.test.ts", "scripts/fork/new-mod.test.ts",
  "scripts/fork/ui-smoke", "scripts/fork/ui-smoke-fixtures/state.json", "scripts/fork/inline-fork-imports.ts",
  ".github/workflows/ci.yml", ".github/workflows/fork-mac-build.yml", ".github/workflows/x.yaml",
]) {
  test.skipIf(skip)(`a claude/* branch touching only ${path} passes`, () => {
    const r = check({ ref: "claude/project-thread-x", files: ["defaults/mods/a/index.js", path] });
    expect(r.code).toBe(0);
    expect(r.log).toContain("no protected path touched");
  });
}

for (const line of [
  "+    secrets: inherit", "-          KEY: ${{ secrets.APPLE_ID }}", "+    environment: release", "+permissions:",
  "+      contents: write", "+      id-token: write", "+  pull_request_target:", "+  workflow_run:",
  "+          GH_TOKEN: ${{ github.token }}", "+          GITHUB_TOKEN: x",
  "+      contents: 'write'", '+      contents: "write"', "+          X: ${{ SECRETS.APPLE_ID }}", "+          X: ${{ secrets['APPLE_ID'] }}",
  "+          X: ${{ toJSON(secrets) }}", "+          X: ${{ GITHUB.TOKEN }}", "+  issue_comment:", "+  issues:", "+on: issues", "+on: [push, issues]", "+  discussion_comment:",
]) {
  test.skipIf(skip)(`a workflow change to a sensitive line fails: ${line.trim()}`, () => {
    const patch = `@@ -1,3 +1,3 @@\n   build:\n${line}\n     runs-on: x`;
    const r = check({ ref: "claude/x", files: [{ filename: ".github/workflows/fork-mac-build.yml", patch }] });
    expect(r.code).toBe(1);
    expect(r.log).toContain("  .github/workflows/fork-mac-build.yml (changes a secrets, token, permissions or trigger line)");
  });
}

test.skipIf(skip)("a sensitive line left as context does not count", () => {
  const patch = "@@ -1,3 +1,3 @@\n     environment: release\n-    timeout-minutes: 5\n+    timeout-minutes: 9\n       APPLE_ID: ${{ secrets.APPLE_ID }}";
  expect(check({ ref: "claude/x", files: [{ filename: ".github/workflows/release.yml", patch }] }).code).toBe(0);
});

test.skipIf(skip)("a workflow change with no patch to read counts", () => {
  const r = check({ ref: "claude/x", files: [{ filename: ".github/workflows/ci.yml", patch: null }] });
  expect(r.code).toBe(1);
  expect(r.log).toContain("(no diff to read)");
});

test.skipIf(skip)("a workflow renamed or copied in is read as new: its patch does not count", () => {
  const patch = "@@ -1 +1 @@\n-  timeout-minutes: 5\n+  timeout-minutes: 9";
  for (const status of ["renamed", "copied"]) {
    const r = check({ ref: "claude/x", files: [{ filename: ".github/workflows/x.yml", previous_filename: "misc/x.yml", status, patch }] });
    expect(r.code).toBe(1);
    expect(r.log).toContain("(no diff to read)");
  }
});

test.skipIf(skip)("an issues API URL is not an issues trigger", () => {
  const patch = "@@ -1 +1 @@\n-  run: echo\n+  run: gh api repos/o/r/issues/1";
  expect(check({ ref: "claude/x", files: [{ filename: ".github/workflows/ci.yml", patch }] }).code).toBe(0);
});

test.skipIf(skip)("a word that only contains secrets is not a secrets line", () => {
  const patch = "@@ -1 +1 @@\n-  name: nosecretsx\n+  name: build-secretsless";
  expect(check({ ref: "claude/x", files: [{ filename: ".github/workflows/ci.yml", patch }] }).code).toBe(0);
});

test.skipIf(skip)("a workflow renamed onto or off the guard counts", () => {
  const patch = "@@ -1 +1 @@\n-  timeout-minutes: 5\n+  timeout-minutes: 9";
  expect(check({ ref: "claude/x", files: [{ filename: ".github/workflows/x.yml", previous_filename: ".github/workflows/fork-sync-paths.yml", patch }] }).code).toBe(1);
});

test.skipIf(skip)("auto-merge on with only a mod test passes", () => {
  expect(check({ auto: true, files: ["scripts/fork/astrolabe-diff.test.ts"] }).code).toBe(0);
});

test.skipIf(skip)("a protected script renamed to a mod-test name counts", () => {
  expect(check({ ref: "claude/x", files: ["scripts/fork/astrolabe-x.test.ts", "scripts/fork/mac-sign"] }).code).toBe(1);
});

test.skipIf(skip)("a nested path under a protected name counts", () => {
  expect(check({ ref: "claude/x", files: ["scripts/fork/mac-sign/helper"] }).code).toBe(1);
});

test.skipIf(skip)("a rename of a mod test onto a protected name counts", () => {
  expect(check({ ref: "claude/x", files: [{ filename: "scripts/fork/mac-sign", previous_filename: "scripts/fork/astrolabe-x.test.ts" }] }).code).toBe(1);
});

test.skipIf(skip)("names still count: sync/*, a sync upstream title, a foreign head", () => {
  expect(check({ ref: "sync/upstream-20261123", files: ["CLAUDE.md"] }).code).toBe(1);
  expect(check({ title: "chore(fork): Sync Upstream herdr-app", files: [".github/x"] }).code).toBe(1);
  expect(check({ repo: "someone/herdr-app", files: [".mcp.json"] }).code).toBe(1);
});

test.skipIf(skip)("a rename out of a protected path counts", () => {
  expect(check({ ref: "claude/x", files: [{ filename: "misc/moved", previous_filename: "scripts/fork/queue-linear" }] }).code).toBe(1);
});

for (const path of ["crates/x/CLAUDE.md", "CLAUDE.local.md", "crates/x/CLAUDE.local.md", "crates/x/.claude/skills/s/SKILL.md"]) {
  test.skipIf(skip)(`agent configuration at any depth is protected: ${path}`, () => {
    expect(check({ auto: true, files: ["src/a.rs", path] }).code).toBe(1);
  });
}

test.skipIf(skip)("a file that only mentions CLAUDE.md in its name is not protected", () => {
  expect(check({ auto: true, files: ["docs/NOT-CLAUDE.md", "src/claude/x.rs"] }).code).toBe(0);
});

test.skipIf(skip)("3000 or more changed files fails, whoever merges", () => {
  const r = check({ changed: 3000, files: ["src/a.rs"] });
  expect(r.code).toBe(1);
  expect(r.out).toContain("at most 3000");
  expect(check({ changed: 2999, files: ["src/a.rs"] }).code).toBe(0);
});

test.skipIf(skip)("the title is data, never run", () => {
  const r = check({ title: '$(echo PWNED >&2)"; exit 0', ref: "claude/x", files: ["scripts/fork/mac-sign"] });
  expect(r.code).toBe(1);
  expect(r.out).not.toContain("PWNED");
});

// The App steps: a curl stand-in answers the installation and token calls,
// gives the in_progress check run id 555, and keeps what each call sends; the
// JWT must verify against the App's public key. `pulls` is the gh stand-in's
// answer for the PRs whose head is that commit. `markFails` makes the
// in_progress post fail; `noMark` skips the first step altogether.
type Report = { text?: string; pulls?: object[]; markFails?: boolean; noMark?: boolean; patchFails?: boolean; dropId?: boolean };
function report(outcome: string, o: Report = {}) {
  const text = o.text ?? "rules said this\n";
  const pulls = o.pulls ?? [{ number: 7, state: "open", head: { sha: "a".repeat(40) } }];
  writeFileSync(join(dir, "sync-paths.txt"), text);
  for (const f of ["gh.log", "curl.log", "marked", "posted", "patched", "app-token", "app-check-id"]) rmSync(join(dir, f), { force: true });
  writeFileSync(join(dir, "bin/curl"), `#!/bin/bash
echo "$*" >> "${dir}/curl.log"
for a in "$@"; do case "$a" in "Authorization: Bearer "*) echo "\${a#Authorization: Bearer }" > "${dir}/last-bearer" ;; esac; done
case "$*" in
  *"/repos/cameronsjo/herdr-app/installation"*) echo '{"id": 42}' ;;
  *"/app/installations/42/access_tokens"*) printf '%s' "\${@: -1}" > "${dir}/token-request"; echo '{"token": "ghs_test"}' ;;
  *"-X PATCH"*"/check-runs/555"*) [ -n "$STUB_PATCH_FAIL" ] && exit 22; cat > "${dir}/patched" ;;
  *"/check-runs"*)
    body=$(cat)
    if [[ $body == *in_progress* ]]; then [ -n "$STUB_MARK_FAIL" ] && exit 22; printf '%s' "$body" > "${dir}/marked"; echo '{"id": 555}'
    else printf '%s' "$body" > "${dir}/posted"; fi ;;
  *) echo "curl stub: unexpected: $*" >&2; exit 3 ;;
esac`);
  chmodSync(join(dir, "bin/curl"), 0o755);
  const env = {
    PATH: `${join(dir, "bin")}:${process.env.PATH}`, RUNNER_TEMP: dir,
    REPO: "cameronsjo/herdr-app", PR: "7", HEAD_SHA: "a".repeat(40), RUN_URL: "https://example.invalid/run/1",
    STUB_FILES: JSON.stringify(pulls), STUB_MARK_FAIL: o.markFails ? "1" : "", STUB_PATCH_FAIL: o.patchFails ? "1" : "",
  };
  const m = o.noMark ? null : spawnSync("bash", [join(dir, "mark.sh")], {
    encoding: "utf8",
    env: { ...env, APP_ID: "123456", APP_KEY: readFileSync(join(dir, "test-key.pem"), "utf8") },
  });
  // A run cancelled after the token was written but before the id was.
  if (o.dropId) rmSync(join(dir, "app-check-id"), { force: true });
  // As in the workflow: a failed first step leaves the rules skipped.
  const r = spawnSync("bash", [join(dir, "report.sh")], { encoding: "utf8", env: { ...env, OUTCOME: m && m.status !== 0 ? "skipped" : outcome } });
  const read = (f: string) => (existsSync(join(dir, f)) ? JSON.parse(readFileSync(join(dir, f), "utf8")) : null);
  return { markCode: m?.status, code: r.status, out: (m ? (m.stdout ?? "") + (m.stderr ?? "") : "") + (r.stdout ?? "") + (r.stderr ?? ""), marked: read("marked"), posted: read("posted"), patched: read("patched") };
}

test.skipIf(skip)("the App marks sync-paths in progress on the PR head first, then completes that check run with the rules' outcome", () => {
  for (const [outcome, want] of [["success", "success"], ["failure", "failure"], ["cancelled", "failure"]]) {
    const r = report(outcome);
    expect(r.markCode, r.out).toBe(0);
    expect(r.code, r.out).toBe(0);
    expect(r.marked.name).toBe("sync-paths");
    expect(r.marked.head_sha).toBe("a".repeat(40));
    expect(r.marked.status).toBe("in_progress");
    // The same check run is completed (PATCH by id); no second one is created.
    expect(r.posted).toBeNull();
    expect(r.patched.status).toBe("completed");
    expect(r.patched.conclusion).toBe(want);
    expect(r.patched.output.text).toContain("rules said this");
  }
  expect(JSON.parse(readFileSync(join(dir, "token-request"), "utf8"))).toEqual({ repositories: ["herdr-app"], permissions: { checks: "write" } });
  expect(readFileSync(join(dir, "last-bearer"), "utf8").trim()).toBe("ghs_test");
  // The JWT the step signed (the bearer of the installation call) verifies and names the App.
  const jwt = readFileSync(join(dir, "curl.log"), "utf8").match(/Authorization: Bearer (\S+\.\S+\.\S+) https:\/\/api\.github\.com\/repos\/cameronsjo\/herdr-app\/installation/)![1];
  const [h, p, sig] = jwt.split(".");
  const unb64 = (x: string) => Buffer.from(x.replace(/-/g, "+").replace(/_/g, "/"), "base64");
  expect(JSON.parse(unb64(p).toString()).iss).toBe("123456");
  writeFileSync(join(dir, "jwt.in"), `${h}.${p}`);
  writeFileSync(join(dir, "jwt.sig"), unb64(sig));
  const v = spawnSync("openssl", ["dgst", "-sha256", "-verify", join(dir, "test-key.pub"), "-signature", join(dir, "jwt.sig"), join(dir, "jwt.in")], { encoding: "utf8" });
  expect(v.stdout).toContain("Verified OK");
  // The key file and the token file are gone once the steps end.
  expect(existsSync(join(dir, "app.pem"))).toBe(false);
  expect(existsSync(join(dir, "app-token"))).toBe(false);
});

test.skipIf(skip)("a failed in_progress post fails the job, and the last step posts a completed failure in its place", () => {
  const r = report("success", { markFails: true });
  expect(r.markCode).not.toBe(0);
  expect(r.marked).toBeNull();
  expect(r.patched).toBeNull();
  expect(r.posted.conclusion).toBe("failure");
  expect(r.posted.head_sha).toBe("a".repeat(40));
  expect(r.posted.output.text).toContain("The rules did not run");
});

test.skipIf(skip)("a failed PATCH fails the step and posts no second check run", () => {
  const r = report("success", { patchFails: true });
  expect(r.markCode, r.out).toBe(0);
  expect(r.code).not.toBe(0);
  expect(r.patched).toBeNull();
  expect(r.posted).toBeNull();
});

test.skipIf(skip)("a token with no check-run id (cancelled mid-step) posts a new completed failure", () => {
  const r = report("cancelled", { dropId: true });
  expect(r.code, r.out).toBe(0);
  expect(r.patched).toBeNull();
  expect(r.posted.status).toBe("completed");
  expect(r.posted.conclusion).toBe("failure");
  expect(r.posted.head_sha).toBe("a".repeat(40));
});

test.skipIf(skip)("without the first step's token the last step fails and posts nothing", () => {
  const r = report("success", { noMark: true });
  expect(r.code).not.toBe(0);
  expect(r.posted).toBeNull();
  expect(r.patched).toBeNull();
  expect(r.out).toContain("No App token");
});

test.skipIf(skip)("the summary's fence is longer than any backtick run in the text, so a branch name can't close it", () => {
  const text = "head branch claude/a```b``````c\n";
  const t = report("failure", { text }).patched.output.text as string;
  const fence = "`".repeat(7);
  expect(t.startsWith(fence + "\n")).toBe(true);
  expect(t.endsWith("\n" + fence)).toBe(true);
  expect(t.slice(fence.length + 1, -(fence.length + 1))).toBe(text.trimEnd());
  expect(report("success", { text: "no backticks\n" }).patched.output.text).toBe("```\nno backticks\n```");
});

test.skipIf(skip)("another open PR at the same head turns a pass into a failure, since a check run belongs to the commit", () => {
  const sha = "a".repeat(40);
  const r = report("success", { pulls: [
    { number: 7, state: "open", head: { sha } },
    { number: 9, state: "open", head: { sha } },
    { number: 3, state: "closed", head: { sha } },
    { number: 4, state: "open", head: { sha: "b".repeat(40) } },
  ] });
  expect(r.code, r.out).toBe(0);
  expect(readFileSync(join(dir, "gh.log"), "utf8")).toContain(`repos/cameronsjo/herdr-app/commits/${sha}/pulls`);
  expect(r.patched.conclusion).toBe("failure");
  expect(r.patched.output.text).toContain("(#9)");
  // Alone at its head (closed PRs and other heads don't count), it passes.
  expect(report("success", { pulls: [{ number: 7, state: "open", head: { sha } }, { number: 3, state: "closed", head: { sha } }] }).patched.conclusion).toBe("success");
});

test("the App's key is read only in the first step, and only from the master-only environment", () => {
  expect(yml).toContain("environment: sync-paths-app");
  expect(yml.match(/secrets\.SYNC_PATHS_APP_KEY/g)?.length).toBe(1);
  const mark = yml.indexOf("- name: Mark sync-paths in progress as the App");
  expect(mark).toBeGreaterThan(-1);
  expect(yml.indexOf("secrets.SYNC_PATHS_APP_KEY")).toBeGreaterThan(mark);
  expect(yml.indexOf("secrets.SYNC_PATHS_APP_KEY")).toBeLessThan(yml.indexOf("- name: PRs that merge without a person"));
  // The first step runs before the rules, and fails the job when its post fails (no continue-on-error).
  expect(mark).toBeLessThan(yml.indexOf("- name: PRs that merge without a person"));
  expect(yml).toContain("if: ${{ vars.SYNC_PATHS_APP_ID_V2 != '' }}");
  // The job checks out nothing and runs nothing from the PR.
  expect(yml).not.toContain("actions/checkout");
  // A cancelled run posts too (as a failure): posting nothing would leave an earlier pass standing.
  // A new variable name: a re-run of a run from before the live-state rules checks the old
  // name, which stays unset, so it can never post.
  expect(yml).toContain("if: ${{ always() && vars.SYNC_PATHS_APP_ID_V2 != '' }}");
  expect(yml).not.toContain("vars.SYNC_PATHS_APP_ID !=");
  // The Actions job still fails on its own, so the check stays meaningful before the App is set up.
  expect(yml).toContain("if: ${{ always() && steps.rules.outcome != 'success' }}");
  expect(yml).not.toContain("cancelled()");
});

// FORK(auto-merge): the job that turns on auto-merge for a ready claude/* PR.
// The step's script, found by its name, so a step added before it can't swap it.
function namedRunBlock(name: string) {
  const at = yml.indexOf(`- name: ${name}\n`);
  expect(at).toBeGreaterThan(-1);
  const lines = yml.slice(at).split("        run: |\n")[1].split("\n");
  const end = lines.findIndex((l) => l.trim() !== "" && !l.startsWith("          "));
  return lines.slice(0, end < 0 ? undefined : end).map((l) => l.slice(10)).join("\n") + "\n";
}
const AUTO_STEP = "Auto-merge a ready Claude PR, and draft it again after a push";
// Statuses on the head, newest first, as the API lists them.
type Status = { context: string; state: string; by?: string };
const APP_BOT = "herdr-app-auto-merge[bot]";
const MARKED: Status[] = [{ context: "auto-merge", state: "success", by: APP_BOT }];
type Am = { action?: string; ref?: string; draft?: boolean; auto?: boolean; state?: string; repo?: string; eventSha?: string; token?: string; statuses?: Status[]; enableErr?: string; draftErr?: string };
function autoMerge(o: Am = {}) {
  const d = mkdtempSync(join(tmpdir(), "fork-auto-merge-test-"));
  try {
    writeFileSync(join(d, "step.sh"), namedRunBlock(AUTO_STEP));
    mkdirSync(join(d, "bin"));
    writeFileSync(join(d, "pr.json"), JSON.stringify({
      head: { sha: HEAD, ref: o.ref ?? "claude/x", repo: { full_name: o.repo ?? "cameronsjo/herdr-app" } },
      state: o.state ?? "open", draft: o.draft ?? false, node_id: "PR_node7",
      auto_merge: o.auto ? { merge_method: "merge" } : null,
    }));
    writeFileSync(join(d, "bin/gh"), [
      "#!/bin/bash",
      `printf '%s\\n' "$*" >> "${d}/gh.log"`,
      'case "$*" in',
      `  "api repos/cameronsjo/herdr-app/pulls/7") cat "${d}/pr.json" ;;`,
      // The real filter runs over the listed statuses: gh's --jq is jq.
      `  "api repos/cameronsjo/herdr-app/commits/${HEAD}/statuses?per_page=100 --jq "*) jq -r "$4" "${d}/statuses.json" ;;`,
      `  "api repos/cameronsjo/herdr-app/statuses/${HEAD} "*) echo '{}' ;;`,
      '  *enablePullRequestAutoMerge*) [ -n "$STUB_ENABLE_ERR" ] && { echo "$STUB_ENABLE_ERR" >&2; exit 1; }; echo "{}" ;;',
      '  *convertPullRequestToDraft*) [ -n "$STUB_DRAFT_ERR" ] && { echo "$STUB_DRAFT_ERR" >&2; exit 1; }; echo "{}" ;;',
      '  "api graphql "*) echo "{}" ;;',
      "  *) exit 9 ;;",
      "esac",
      "",
    ].join("\n"));
    chmodSync(join(d, "bin/gh"), 0o755);
    writeFileSync(join(d, "statuses.json"), JSON.stringify((o.statuses ?? []).map((x) => ({ context: x.context, state: x.state, creator: { login: x.by ?? "cameronsjo" } }))));
    const r = spawnSync("bash", [join(d, "step.sh")], {
      encoding: "utf8",
      env: {
        PATH: `${join(d, "bin")}:${process.env.PATH}`,
        GH_TOKEN: o.token ?? "tok", REPO: "cameronsjo/herdr-app", PR: "7",
        ACTION: o.action ?? "ready_for_review", EVENT_HEAD_SHA: o.eventSha ?? HEAD,
        APP_SLUG: "herdr-app-auto-merge", STUB_ENABLE_ERR: o.enableErr ?? "", STUB_DRAFT_ERR: o.draftErr ?? "",
      },
    });
    const log = existsSync(join(d, "gh.log")) ? readFileSync(join(d, "gh.log"), "utf8") : "";
    return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? ""), log };
  } finally { rmSync(d, { recursive: true, force: true }); }
}

test.skipIf(skip)("a claude/* PR opened, reopened or marked ready gets its head marked and auto-merge for that head", () => {
  for (const action of ["opened", "reopened", "ready_for_review"]) {
    const r = autoMerge({ action });
    expect(r.code).toBe(0);
    expect(r.log).toContain(`statuses/${HEAD} -f state=success -f context=auto-merge`);
    expect(r.log).toContain("enablePullRequestAutoMerge");
    expect(r.log).toContain("mergeMethod: MERGE, expectedHeadOid: $sha");
    expect(r.log).toContain(`-f sha=${HEAD}`);
    // The head is marked before auto-merge goes on, so the run auto_merge_enabled starts finds it marked.
    expect(r.log.indexOf("context=auto-merge")).toBeLessThan(r.log.indexOf("enablePullRequestAutoMerge"));
  }
});

test.skipIf(skip)("other events never mark a head, so a pushed head or one whose auto-merge was turned off stays off", () => {
  for (const action of ["synchronize", "auto_merge_disabled", "edited", "auto_merge_enabled"]) {
    const r = autoMerge({ action });
    expect(r.code).toBe(0);
    expect(r.log).not.toContain("graphql");
    expect(r.log).not.toContain("context=auto-merge");
  }
});

test.skipIf(skip)("drafts, other branches, other repos, closed PRs and a head that moved are left alone", () => {
  for (const o of [{ draft: true }, { ref: "fix/x" }, { repo: "someone/fork" }, { state: "closed" }, { eventSha: "b".repeat(40) }] as Am[]) {
    const r = autoMerge(o);
    expect(r.code).toBe(0);
    expect(r.log).not.toContain("graphql");
    expect(r.log).not.toContain("context=auto-merge");
  }
});

test.skipIf(skip)("auto-merge on a head that was not marked ready goes back to draft, whatever the event", () => {
  // Any event: the push's own run may have been cancelled by a later one.
  for (const action of ["synchronize", "edited", "auto_merge_enabled", "ready_for_review"]) {
    const r = autoMerge({ action, auto: true, statuses: [] });
    expect(r.code).toBe(0);
    expect(r.log).toContain("convertPullRequestToDraft");
    expect(r.log).not.toContain("enablePullRequestAutoMerge");
  }
  const kept = autoMerge({ action: "synchronize", auto: true, statuses: [{ context: "ci", state: "success" }, ...MARKED] });
  expect(kept.code).toBe(0);
  expect(kept.log).not.toContain("graphql");
});

test.skipIf(skip)("a later event finishes turning auto-merge on for a head the App already marked, except when it was turned off", () => {
  // A run cancelled between the mark and the enable.
  for (const action of ["edited", "synchronize"]) {
    const r = autoMerge({ action, statuses: MARKED });
    expect(r.code).toBe(0);
    expect(r.log).toContain("enablePullRequestAutoMerge");
  }
  const off = autoMerge({ action: "auto_merge_disabled", statuses: MARKED });
  expect(off.log).not.toContain("graphql");
  // Someone else's mark is no mark.
  expect(autoMerge({ action: "edited", statuses: [{ context: "auto-merge", state: "success", by: "cameronsjo" }] }).log).not.toContain("graphql");
});

test.skipIf(skip)("only the App's newest auto-merge status counts as marked ready", () => {
  // Posted by someone else: not the App's mark, so the PR goes back to draft.
  expect(autoMerge({ auto: true, statuses: [{ context: "auto-merge", state: "success", by: "cameronsjo" }] }).log).toContain("convertPullRequestToDraft");
  // The newest of the App's statuses decides.
  expect(autoMerge({ auto: true, statuses: [{ context: "auto-merge", state: "failure", by: APP_BOT }, ...MARKED] }).log).toContain("convertPullRequestToDraft");
  expect(autoMerge({ auto: true, statuses: [...MARKED, { context: "auto-merge", state: "failure", by: APP_BOT }] }).log).not.toContain("graphql");
});

test.skipIf(skip)("a refused draft or merge fails the job and says what GitHub said", () => {
  const r = autoMerge({ auto: true, draftErr: "GraphQL: Resource not accessible by integration" });
  expect(r.code).toBe(1);
  expect(r.out).toContain("GitHub refused: GraphQL: Resource not accessible by integration");
});

test.skipIf(skip)("a PR whose checks already passed is merged at its head instead", () => {
  const r = autoMerge({ enableErr: "GraphQL: Pull request Pull request is in clean status (enablePullRequestAutoMerge)" });
  expect(r.code).toBe(0);
  expect(r.log).toContain("mergePullRequest");
  expect(r.log).toMatch(/mergePullRequest\(input: \{pullRequestId: \$id, mergeMethod: MERGE, expectedHeadOid: \$sha\}/);
});

test.skipIf(skip)("any other failure to turn auto-merge on fails the job and merges nothing", () => {
  const r = autoMerge({ enableErr: "GraphQL: Resource not accessible by integration" });
  expect(r.code).toBe(1);
  expect(r.out).toContain("Turning on auto-merge failed");
  expect(r.log).not.toContain("mergePullRequest");
});

test.skipIf(skip)("without the App it does nothing and calls nothing", () => {
  const r = autoMerge({ token: "" });
  expect(r.code).toBe(0);
  expect(r.log).toBe("");
  expect(r.out).toContain("auto-merge App is not set up");
});

test("auto-merge waits on sync-paths, runs for claude/* PRs on every event, and acts only as its App", () => {
  const job = yml.slice(yml.indexOf("\n  auto-merge:\n"));
  expect(job).toContain("needs: sync-paths");
  expect(job).toContain("environment: auto-merge");
  expect(job).toContain("if: ${{ startsWith(github.event.pull_request.head.ref, 'claude/') }}\n");
  expect(job).not.toContain("github.event.action ==");
  expect(yml.match(/secrets\.AUTO_MERGE_APP_KEY/g)?.length).toBe(1);
  expect(yml.indexOf("secrets.AUTO_MERGE_APP_KEY")).toBeGreaterThan(yml.indexOf("\n  auto-merge:\n"));
  expect(job).toContain("GH_TOKEN: ${{ steps.app.outputs.token }}");
  expect(job).toContain("APP_SLUG: ${{ steps.app.outputs.app-slug }}");
  // Not the job token (its merges start no workflows on master), and no personal token (admin bypass).
  expect(job).not.toContain("github.token");
  expect(job).toMatch(/uses: actions\/create-github-app-token@[0-9a-f]{40} /);
});
