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
  // gh: only the exact issue lookup (this workflow's own open issues, filtered
  // to the title prefix) answers GH_OPEN; any other read answers nothing, so a
  // loosened filter files a duplicate and the dedupe test fails. Writes are logged.
  exe(join(stubs, "gh"), [
    `echo "gh $*" >> "${log}"`,
    `case "$*" in`,
    `  "api --paginate repos/o/r/issues?state=open&creator=app%2Fgithub-actions&per_page=100 --jq "*'startswith("Vendored Defuddle is behind npm")'*) printf '%s\\n' "$GH_OPEN" ;;`,
    `  *"issues?"*) ;;`,
    `  *"-X PATCH"*) ;;`,
    `  *) echo 77 ;;`,
    `esac`,
  ].join("\n"));
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

function run(env: Record<string, string>, args: string[] = []) {
  const r = spawnSync(BASH, [join(repo, "scripts/fork/defuddle-latest"), ...args], {
    env: { PATH: `${stubs}:${process.env.PATH ?? "/usr/bin:/bin"}`, GH_REPO: "o/r", GH_OPEN: "", NPM_JSON: '{"latest":"0.19.13"}', ...env }, encoding: "utf8",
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
  expect(r.log).toContain("Closes #<this issue>");
});

test.skipIf(skip)("an open issue is updated, not duplicated", () => {
  const r = run({ NPM_JSON: '{"latest":"0.20.1"}', GH_OPEN: "12" });
  expect(r.out).toContain("updated #12");
  expect(r.log).toContain("gh api -X PATCH repos/o/r/issues/12");
  expect(r.log).not.toContain("gh api repos/o/r/issues -f");
});

test.skipIf(skip)("a pin newer than npm's latest files nothing", () => {
  const r = run({ NPM_JSON: '{"latest":"0.19.2"}' });
  expect(r.rc).toBe(0);
  expect(r.out).toContain("ahead: vendored 0.19.13, npm latest 0.19.2");
  expect(r.log).toBe("");
});

test.skipIf(skip)("prereleases follow SemVer: a release outranks its own prerelease", () => {
  // npm's latest is a prerelease of the pinned release: the pin is ahead.
  let r = run({ NPM_JSON: '{"latest":"0.19.13-rc.1"}' });
  expect(r.out).toContain("ahead: vendored 0.19.13, npm latest 0.19.13-rc.1");
  expect(r.log).toBe("");
  // A pinned prerelease once its release ships: behind.
  writeFileSync(join(repo, "src/browser/defuddle/SOURCE.md"), "| Package | `defuddle@0.19.13-rc.1` (npm) |\n");
  r = run({ NPM_JSON: '{"latest":"0.19.13"}' });
  expect(r.out).toContain("behind: vendored 0.19.13-rc.1, npm latest 0.19.13");
  expect(r.log).toContain("0.19.13-rc.1 → 0.19.13");
  // Identifiers compare by SemVer, not sort -V: alpha10 < alpha2 (ASCII), rc.2 < rc.10 (numeric), alpha.1 < alpha.beta (numeric below alphanumeric), Beta < alpha (ASCII, not locale).
  for (const [pin, latest] of [["0.20.0-alpha10", "0.20.0-alpha2"], ["0.20.0-rc.2", "0.20.0-rc.10"], ["0.20.0-rc", "0.20.0-rc.1"], ["0.20.0-alpha.1", "0.20.0-alpha.beta"], ["0.20.0-Beta", "0.20.0-alpha"]]) {
    writeFileSync(join(repo, "src/browser/defuddle/SOURCE.md"), `| Package | \`defuddle@${pin}\` (npm) |\n`);
    // A dictionary locale (where installed, as on CI) would sort Beta after alpha.
    const loc = { LANG: "en_US.UTF-8", LC_ALL: "en_US.UTF-8" };
    expect(run({ NPM_JSON: `{"latest":"${latest}"}`, ...loc }, ["--dry-run"]).out).toContain(`behind: vendored ${pin}`);
    writeFileSync(join(repo, "src/browser/defuddle/SOURCE.md"), `| Package | \`defuddle@${latest}\` (npm) |\n`);
    expect(run({ NPM_JSON: `{"latest":"${pin}"}`, ...loc }, ["--dry-run"]).out).toContain(`ahead: vendored ${latest}`);
  }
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
  // A newline in the tag stays escaped, so it cannot open a `::` workflow command line.
  const nl = run({ NPM_JSON: '{"latest":"1.0.0\\n::error::forged"}' });
  expect(nl.rc).toBe(1);
  expect(nl.out).not.toMatch(/^::/m);
  // Nor the older ##[command] form, which the runner reads anywhere in a line.
  const hash = run({ NPM_JSON: '{"latest":"##[error]forged\\nmore"}' });
  expect(hash.rc).toBe(1);
  expect(hash.out).not.toContain("##[");
  expect(hash.out).not.toContain("::");
  // An over-long version is refused.
  expect(run({ NPM_JSON: `{"latest":"1.0.0-${"a".repeat(80)}"}` }).rc).toBe(1);
});

test.skipIf(skip)("only SemVer 2.0.0 passes: no fourth part, trailing - or +, or leading zero", () => {
  for (const v of ["1.0.0.4", "1.0.0-", "1.0.0+", "01.0.0", "1.0.0-rc..1", "1.0.0-01", "1.0.0-rc.01"]) {
    const r = run({ NPM_JSON: `{"latest":"${v}"}` }, ["--dry-run"]);
    expect(r.rc).toBe(1);
    expect(r.out).toContain("not a version");
  }
  for (const v of ["1.0.0-rc.1+build.5", "1.0.0-0", "1.0.0-01a", "1.0.0-rc.0-1", "1.0.0+001"]) {
    expect(run({ NPM_JSON: `{"latest":"${v}"}` }, ["--dry-run"]).rc).toBe(0);
  }
});

test.skipIf(skip)("numeric parts past the signed 64-bit range still compare", () => {
  // 2^63 - 1 and 2^63: signed 64-bit arithmetic wraps the second below the first.
  const big = "0.20.0-rc.9223372036854775807", bigger = "0.20.0-rc.9223372036854775808";
  writeFileSync(join(repo, "src/browser/defuddle/SOURCE.md"), `| Package | \`defuddle@${big}\` (npm) |\n`);
  expect(run({ NPM_JSON: `{"latest":"${bigger}"}` }, ["--dry-run"]).out).toContain(`behind: vendored ${big}`);
  writeFileSync(join(repo, "src/browser/defuddle/SOURCE.md"), `| Package | \`defuddle@${bigger}\` (npm) |\n`);
  expect(run({ NPM_JSON: `{"latest":"${big}"}` }, ["--dry-run"]).out).toContain(`ahead: vendored ${bigger}`);
});

test.skipIf(skip)("an unknown argument exits 2 and files nothing", () => {
  for (const args of [["--dryrun"], ["--dry-run", "x"]]) {
    const r = run({ NPM_JSON: '{"latest":"0.20.1"}' }, args);
    expect(r.rc).toBe(2);
    expect(r.log).toBe("");
  }
});
