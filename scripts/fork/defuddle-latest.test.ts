// FORK(browser): scripts/fork/defuddle-latest against stand-ins for curl and gh
// in a copy of the repo's layout; nothing reaches the network (#452).
import { afterEach, beforeEach, expect, test } from "bun:test";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const skip = process.platform === "win32";
const BASH = existsSync("/bin/bash") ? "/bin/bash" : "bash";
let root = "", repo = "", stubs = "", log = "";

function exe(path: string, body: string) {
  writeFileSync(path, `#!/bin/sh\n${body}\n`);
  chmodSync(path, 0o755);
}

beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "defuddle-latest-"));
  repo = join(root, "repo"); stubs = join(root, "stubs"); log = join(root, "log");
  for (const d of [join(repo, "scripts/fork"), join(repo, "src/browser/defuddle"), stubs]) mkdirSync(d, { recursive: true });
  copyFileSync(join(import.meta.dir, "defuddle-latest"), join(repo, "scripts/fork/defuddle-latest"));
  writeFileSync(join(repo, "src/browser/defuddle/SOURCE.md"), "| Package | `defuddle@0.19.13` (npm) |\n");
  writeFileSync(log, "");
  exe(join(stubs, "curl"), `[ -n "$CURL_FAIL" ] && exit 22; printf '%s' "$NPM_JSON"`);
  // gh: the issue list answers GH_OPEN (an issue number or nothing); writes are logged.
  exe(join(stubs, "gh"), [
    `echo "gh $*" >> "${log}"`,
    `case "$*" in *"issues?state=open"*) printf '%s\\n' "$GH_OPEN" ;; *"-X PATCH"*) ;; *) echo 77 ;; esac`,
  ].join("\n"));
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

function run(env: Record<string, string>, args: string[] = []) {
  const r = spawnSync(BASH, [join(repo, "scripts/fork/defuddle-latest"), ...args], {
    env: { PATH: `${stubs}:/usr/bin:/bin`, GH_REPO: "o/r", GH_OPEN: "", NPM_JSON: '{"latest":"0.19.13"}', ...env }, encoding: "utf8",
  });
  return { rc: r.status, out: `${r.stdout}${r.stderr}`, log: readFileSync(log, "utf8") };
}

test.skipIf(skip)("the pinned version is npm's latest: nothing filed", () => {
  const r = run({});
  expect(r.rc).toBe(0);
  expect(r.out).toContain("up to date: defuddle 0.19.13");
  expect(r.log).toBe("");
});

test.skipIf(skip)("a newer npm release opens one issue naming both versions", () => {
  const r = run({ NPM_JSON: '{"latest":"0.20.1"}' });
  expect(r.rc).toBe(0);
  expect(r.out).toContain("opened #77");
  expect(r.log).toContain("gh api repos/o/r/issues -f title=Vendored Defuddle is behind npm: 0.19.13 → 0.20.1");
  expect(r.log).toContain("scripts/fork/vendor-defuddle 0.20.1");
});

test.skipIf(skip)("an open issue is updated, not duplicated", () => {
  const r = run({ NPM_JSON: '{"latest":"0.20.1"}', GH_OPEN: "12" });
  expect(r.out).toContain("updated #12");
  expect(r.log).toContain("gh api -X PATCH repos/o/r/issues/12");
  expect(r.log).not.toContain("gh api repos/o/r/issues -f");
});

test.skipIf(skip)("--dry-run reports and files nothing", () => {
  const r = run({ NPM_JSON: '{"latest":"0.20.1"}' }, ["--dry-run"]);
  expect(r.rc).toBe(0);
  expect(r.out).toContain("behind: vendored 0.19.13, npm latest 0.20.1");
  expect(r.log).toBe("");
});

test.skipIf(skip)("npm not answering, or a tag that is not a version, fails and files nothing", () => {
  expect(run({ CURL_FAIL: "1" }).rc).toBe(1);
  const r = run({ NPM_JSON: '{"latest":"1.0.0; rm -rf /"}' });
  expect(r.rc).toBe(1);
  expect(r.out).toContain("not a version");
  expect(r.log).toBe("");
});
