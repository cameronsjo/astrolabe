// FORK(ci): tests for the path-filter jobs in fork-browser.yml and fork-mods.yml
// and the job-level concurrency groups in fork-mac-build.yml. FORK(astrolabe):
// also the sign job's relay helpers (fetched, checked, placed in
// Contents/Helpers, signed, verified) and the job gates it must keep. Each filter test
// extracts the step script directly from the workflow file and runs it against
// a gh stand-in.
import { test, expect, beforeAll, afterAll } from "bun:test";
import { mkdtempSync, writeFileSync, readFileSync, rmSync, chmodSync, mkdirSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const ROOT = join(import.meta.dir, "../..");
const MAC_BUILD_YML = readFileSync(join(ROOT, ".github/workflows/fork-mac-build.yml"), "utf8").replace(/\r\n/g, "\n");
const BROWSER_YML = readFileSync(join(ROOT, ".github/workflows/fork-browser.yml"), "utf8").replace(/\r\n/g, "\n");
const MODS_YML = readFileSync(join(ROOT, ".github/workflows/fork-mods.yml"), "utf8").replace(/\r\n/g, "\n");
const skip = process.platform === "win32";
let dir = "";

type FileEntry = string | { filename: string; previous_filename?: string | null };

// First `run: |` block indented by 8 spaces (the `changes` job's filter step).
function firstRunBlock(yml: string) {
  const parts = yml.split("        run: |\n");
  expect(parts.length).toBeGreaterThan(1);
  const lines = parts[1].split("\n");
  const end = lines.findIndex((l) => l.trim() !== "" && !l.startsWith("          "));
  return lines.slice(0, end < 0 ? undefined : end).map((l) => l.slice(10)).join("\n") + "\n";
}

beforeAll(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "fork-workflow-filters-test-"));
  writeFileSync(join(dir, "browser.sh"), firstRunBlock(BROWSER_YML));
  writeFileSync(join(dir, "mods.sh"), firstRunBlock(MODS_YML));
  mkdirSync(join(dir, "bin"));
  writeFileSync(
    join(dir, "bin/gh"),
    `#!/bin/bash\nprintf '%s\\n' "$*" > "${dir}/gh.args"\n[ -n "$STUB_FAIL" ] && exit 1\ncat "${dir}/stub-files.json"\n`,
  );
  chmodSync(join(dir, "bin/gh"), 0o755);
});

afterAll(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

function formatEntries(entries: FileEntry[]): string {
  // Match gh api --jq pretty-printed concatenated JSON objects across pages.
  return entries
    .map((entry) => {
      const obj = typeof entry === "string"
        ? { filename: entry, previous_filename: null }
        : { filename: entry.filename, previous_filename: entry.previous_filename ?? null };
      return JSON.stringify(obj, null, 2);
    })
    .join("\n");
}

function runFilter(
  scriptName: "browser.sh" | "mods.sh",
  entries: FileEntry[],
  opts?: { fail?: boolean; rawPayload?: string },
) {
  const outPath = join(dir, "github-output.txt");
  writeFileSync(outPath, "");
  writeFileSync(join(dir, "stub-files.json"), opts?.rawPayload ?? formatEntries(entries));
  const r = spawnSync("bash", [join(dir, scriptName)], {
    encoding: "utf8",
    env: {
      PATH: `${join(dir, "bin")}:${process.env.PATH ?? "/usr/bin:/bin"}`,
      GITHUB_OUTPUT: outPath,
      GH_TOKEN: "test-token",
      REPO: "cameronsjo/herdr-app",
      PR: "7",
      STUB_FAIL: opts?.fail ? "1" : "",
    },
  });
  const output = readFileSync(outPath, "utf8").trim();
  const ghArgs = readFileSync(join(dir, "gh.args"), "utf8").trim();
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? ""), output, ghArgs };
}

test("fork-mac-build.yml: per-commit build, relay and sign groups; publish one at a time", () => {
  const beforeJobs = MAC_BUILD_YML.split("\njobs:\n")[0];
  expect(beforeJobs).not.toContain("concurrency:");
  expect(MAC_BUILD_YML).toContain("group: fork-mac-build-compile-${{ github.sha }}\n      cancel-in-progress: false");
  expect(MAC_BUILD_YML).toContain("group: fork-mac-build-sign-${{ github.sha }}\n      cancel-in-progress: false");
  expect(MAC_BUILD_YML).toContain("group: fork-mac-build-publish-${{ github.ref }}\n      cancel-in-progress: false");
  expect(MAC_BUILD_YML).toContain("group: fork-mac-build-relay-${{ github.sha }}\n      cancel-in-progress: false");
});

test("fork-mac-build.yml publish runs on sign passing, and releases no relay tarball and no updater script", () => {
  expect(MAC_BUILD_YML).toContain("  publish:\n    needs: [build, sign, relay]\n    # Runs when sign passed (sign needs relay, so relay passed too).\n    if: ${{ !cancelled() && needs.sign.result == 'success' }}\n");
  const publish = MAC_BUILD_YML.split("\n  publish:\n")[1];
  // The relay reaches a Mac only inside the signed app.
  expect(publish).not.toContain("astrolabe-macos-aarch64");
  expect(MAC_BUILD_YML).not.toContain("daily-update");
  expect(publish).toContain("          subject-path: |\n            dist/herdr-browser-webkit.zip\n            dist/herdr-browser-webkit.tar.gz\n      - name: Publish\n");
});

test("fork-mac-build.yml: the relay's license notices go into the app before it is signed", () => {
  const names = signStepNames();
  const check = names.indexOf("Check the relay artifact");
  const notices = names.indexOf("Add the relay's license notices");
  expect(check).toBeGreaterThanOrEqual(0); // indexOf gives -1 for a missing step
  expect(notices).toBeGreaterThan(check);
  expect(names.indexOf("Sign")).toBeGreaterThan(notices);
  expect(signStep("Add the relay's license notices")).toContain(
    'install -m 0644 "$RUNNER_TEMP/relay-x/astrolabe/THIRD-PARTY-NOTICES" "$APP/Contents/Resources/astrolabe-THIRD-PARTY-NOTICES"',
  );
});

test("fork-mac-build.yml ships the relay built with the toolchain fork-astrolabe.yml tests", () => {
  const tested = readFileSync(join(ROOT, ".github/workflows/fork-astrolabe.yml"), "utf8").match(/\n  RUST_TOOLCHAIN: (\S+)\n/)?.[1];
  expect(tested).toBeTruthy();
  expect(MAC_BUILD_YML).toContain(`\n  RELAY_TOOLCHAIN: ${tested}\n`);
});

const CI_YML = readFileSync(join(ROOT, ".github/workflows/ci.yml"), "utf8").replace(/\r\n/g, "\n");

// The body of one job: from its `  <id>:` line to the next top-level job.
function jobBody(yml: string, id: string) {
  const parts = yml.split(`\n  ${id}:\n`);
  expect(parts.length).toBe(2);
  return parts[1].split(/\n  (?:#|[a-z][\w-]*:\n)/)[0];
}

test("fork-browser.yml: the required browser-webkit check reports from Linux and waits on no macOS machine", () => {
  expect(BROWSER_YML).toContain("  changes:\n");
  const gate = jobBody(BROWSER_YML, "browser-webkit");
  expect(gate.startsWith("    needs: [changes]\n    if: ${{ !cancelled() }}\n    runs-on: ubuntu-latest\n")).toBe(true);
  expect(gate).not.toContain("macos");
});

// FORK(ci-macos): one macOS job per PR runs ci.yml's macOS leg and the
// browser-webkit tests, and blocks nothing.
test("fork-browser.yml: the macos job runs on every PR and on master, and gates the browser steps on the filter", () => {
  const job = jobBody(BROWSER_YML, "macos");
  expect(job).toContain("    name: macOS tests\n    needs: [changes]\n    if: ${{ !cancelled() }}\n    runs-on: macos-15\n");
  expect(job).toContain("      PR: ${{ github.event_name == 'pull_request' }}\n");
  expect(job).toContain("      BROWSER: ${{ github.event_name == 'push' || needs.changes.outputs.run != 'false' }}\n");
  const steps = job.split("\n    steps:\n")[1].split(/^      - /m).slice(1);
  const named = (n: string) => {
    const hit = steps.filter((st) => st.includes(`name: ${n}\n`));
    expect(hit.length).toBe(1);
    return hit[0];
  };
  for (const n of ["Restore ci.yml's macOS build cache", "Keep unchanged sources fresh for ci.yml's build", "ci.yml's macOS tests", "ci.yml's screenshot pixels"]) {
    expect(named(n)).toContain("if: env.PR == 'true'\n");
  }
  expect(named("Set ci.yml's build aside")).toContain("if: env.PR == 'true' && env.BROWSER == 'true'\n");
  for (const n of ["Restore build cache", "Keep unchanged sources fresh", "Build tests", "Note the sources the cache was built from", "Save build cache", "Tests", "Native view spike", "Upload the spike's screen capture"]) {
    expect(named(n)).toMatch(/if: (always\(\) && )?env\.BROWSER == 'true'/);
  }
  // A PR saves no cache: SAVE_CACHES is true on master pushes alone.
  expect(BROWSER_YML).toContain("  SAVE_CACHES: ${{ github.event_name == 'push' && github.ref == 'refs/heads/master' }}\n");
});

test("fork-browser.yml: the macos job's copy of ci.yml's macOS leg matches ci.yml", () => {
  const job = jobBody(BROWSER_YML, "macos");
  const ciKey = CI_YML.match(/\n          key: ci-v2-\$\{\{ matrix\.platform \}\}(-.*)\n/)?.[1];
  const ciRestore = CI_YML.match(/\n          restore-keys: ci-v2-\$\{\{ matrix\.platform \}\}(-.*)\n/)?.[1];
  expect(ciKey).toBeTruthy();
  expect(job).toContain(`          key: ci-v2-macos-aarch64${ciKey}\n`);
  expect(job).toContain(`          restore-keys: ci-v2-macos-aarch64${ciRestore}\n`);
  for (const flag of [`--config 'profile.dev.package."*".opt-level=0'`, `--config 'profile.dev.package.herdr-shell.opt-level=0'`, "HERDR_SHOT_NATIVE_TEST", "--test shot_pixels", '[ "$name" = shot_pixels ] || only+=(--test "$name")']) {
    expect(CI_YML).toContain(flag);
    expect(job).toContain(flag);
  }
  for (const yml of [CI_YML, BROWSER_YML]) {
    expect(yml).toContain("\n  RUST_TOOLCHAIN: 1.95.0\n");
    expect(yml.match(/\n  ZIG_VERSION: (\S+)\n/)?.[1]).toBe(CI_YML.match(/\n  ZIG_VERSION: (\S+)\n/)?.[1]);
  }
});

test("fork-mods.yml: on a PR, macos-pr runs the macOS leg's steps on the same image and blocks nothing", () => {
  const job = jobBody(MODS_YML, "macos-pr");
  expect(job).toContain("    name: fork-mods macOS (doesn't block the PR)\n    needs: [changes]\n");
  expect(job).toContain("    if: ${{ !cancelled() && github.event_name == 'pull_request' && needs.changes.outputs.run != 'false' }}\n    runs-on: macos-latest\n");
  // The leg's steps, without the idle note and the Windows-only step, ungated.
  const leg = MODS_YML.split("  fork-mods:\n")[1].split("\n    steps:\n")[1].split(/\n  \S/)[0]
    .split(/^      - /m).slice(1)
    .filter((st) => !st.startsWith("if: env.RUN != 'true'") && !st.includes("runner.os == 'Windows'"))
    .map((st) => st.replace(/^if: env\.RUN == 'true'\n\s+/, "").replace(/\n\s+if: env\.RUN == 'true'\n/, "\n"));
  const pr = job.split("\n    steps:\n")[1].split(/^      - /m).slice(1);
  expect(leg.length).toBe(4);
  expect(pr).toEqual(leg);
});

test("ci.yml: a PR leaves the macOS leg out, master runs all three platforms", () => {
  const m = CI_YML.match(/\n        include: \$\{\{ fromJSON\(github\.event_name == 'pull_request' && '(\[.*?\])' \|\| '(\[.*?\])'\) \}\}\n/);
  expect(m).toBeTruthy();
  const pr = JSON.parse(m![1]);
  const push = JSON.parse(m![2]);
  expect(push).toEqual([
    { platform: "linux-x86_64", runner: "ubuntu-22.04" },
    { platform: "macos-aarch64", runner: "macos-15" },
    { platform: "windows-x86_64", runner: "windows-2022" },
  ]);
  expect(pr).toEqual(push.filter((p: { platform: string }) => p.platform !== "macos-aarch64"));
  // The required check keeps its name and still needs every platform that ran.
  // FORK(ci-scope): and `scope`, whose answer is the only thing that lets it pass without them.
  expect(CI_YML).toContain("  test:\n    needs: [scope, platform-tests, dependencies]\n");
});

test("fork-mods.yml wires changes output to the full fork-mods matrix", () => {
  expect(MODS_YML).toContain("  changes:\n");
  // Skipped per step, never per job: the ruleset requires each matrix leg by
  // name, and a job-level skip reports one "fork-mods" check, which blocks the PR.
  expect(MODS_YML).toContain("  fork-mods:\n    needs: [changes]\n");
  expect(MODS_YML).toContain("    if: ${{ !cancelled() }}\n");
  const steps = MODS_YML.split("  fork-mods:\n")[1].split("\n    steps:\n")[1].split(/\n  \S/)[0]
    .split(/^      - /m).slice(1);
  expect(steps.length).toBe(6); // FORK(browser): the scripts/fork test-dependency install
  for (const step of steps) expect(step).toMatch(/^(if: env\.RUN [!=]= 'true'|.*\n\s+if: env\.RUN == 'true'\n)/s);
  expect(MODS_YML).toContain("os: [ubuntu-latest, windows-latest, macos-latest]");
  // A leg moves to Linux only on the same condition that makes RUN false, so a
  // leg that tests anything always runs on its own system. FORK(ci-macos): on a
  // PR the macOS leg never tests (macos-pr does).
  const run = "github.event_name == 'push' || (needs.changes.outputs.run != 'false' && matrix.os != 'macos-latest')";
  expect(MODS_YML).toContain(`    runs-on: \${{ (${run}) && matrix.os || 'ubuntu-latest' }}\n`);
  expect(MODS_YML).toContain(`      RUN: \${{ ${run} }}\n`);
});

test.skipIf(skip)("fork-browser changes queries PR files with pagination and previous_filename", () => {
  const r = runFilter("browser.sh", ["docs/README.md"]);
  expect(r.code).toBe(0);
  expect(r.ghArgs).toBe("api repos/cameronsjo/herdr-app/pulls/7/files?per_page=100 --paginate --jq .[] | {filename, previous_filename}");
});

for (const [label, entries] of [
  ["docs/README.md", ["docs/README.md"]],
  ["docs/fork/CHANGES.md", ["docs/fork/CHANGES.md"]],
  [".claude/settings.json", [".claude/settings.json"]],
  [".claude/skills/note/SKILL.md", [".claude/skills/note/SKILL.md"]],
  ["scripts/fork/stamp-version", ["scripts/fork/stamp-version"]],
  ["README.md", ["README.md"]],
  ["AGENTS.md", ["AGENTS.md"]],
  ["CLAUDE.md", ["CLAUDE.md"]],
  ["astrolabe/crates/astrolabe-relay/src/main.rs", ["astrolabe/crates/astrolabe-relay/src/main.rs"]],
  ["all skip-safe kinds", ["docs/README.md", ".claude/settings.json", "scripts/fork/stamp-version", "README.md"]],
  ["rename within docs", [{ filename: "docs/b.md", previous_filename: "docs/a.md" }]],
  ["298 renamed docs files", Array.from({ length: 298 }, (_, i) => ({ filename: `docs/b-${i}.md`, previous_filename: `docs/a-${i}.md` }))],
] as [string, FileEntry[]][]) {
  test.skipIf(skip)(`fork-browser skips for ${label}`, () => {
    const r = runFilter("browser.sh", entries);
    expect(r.code).toBe(0);
    expect(r.output).toBe("run=false");
  });
}

for (const [label, entries, opts] of [
  ["src/main.rs", ["src/main.rs"], undefined],
  ["src/SKILL.md", ["src/SKILL.md"], undefined],
  ["CHANGELOG.md", ["CHANGELOG.md"], undefined],
  ["build.rs", ["build.rs"], undefined],
  ["tests/fork_native_view.rs", ["tests/fork_native_view.rs"], undefined],
  ["defaults/mods/decisions/main.js", ["defaults/mods/decisions/main.js"], undefined],
  ["defaults/AGENTS.md", ["defaults/AGENTS.md"], undefined],
  ["assets/icon.png", ["assets/icon.png"], undefined],
  ["vendor/crate/lib.rs", ["vendor/crate/lib.rs"], undefined],
  ["crates/x/src/lib.rs", ["crates/x/src/lib.rs"], undefined],
  ["Cargo.toml", ["Cargo.toml"], undefined],
  ["Cargo.lock", ["Cargo.lock"], undefined],
  ["rust-toolchain.toml", ["rust-toolchain.toml"], undefined],
  [".cargo/config.toml", [".cargo/config.toml"], undefined],
  [".gitmodules", [".gitmodules"], undefined],
  ["THIRD-PARTY-NOTICES", ["THIRD-PARTY-NOTICES"], undefined],
  ["licenses/MIT", ["licenses/MIT"], undefined],
  ["scripts/fixtures/a", ["scripts/fixtures/a"], undefined],
  ["scripts/ci-sources", ["scripts/ci-sources"], undefined],
  [".github/workflows/fork-browser.yml", [".github/workflows/fork-browser.yml"], undefined],
  ["rename src/browser/foo.rs -> docs/foo.md", [{ filename: "docs/foo.md", previous_filename: "src/browser/foo.rs" }], undefined],
  ["rename CHANGELOG.md -> docs/old.md", [{ filename: "docs/old.md", previous_filename: "CHANGELOG.md" }], undefined],
  ["mixed docs + src/main.rs", ["docs/README.md", "src/main.rs"], undefined],
  ["mixed docs + CHANGELOG.md", ["docs/README.md", "CHANGELOG.md"], undefined],
  ["mixed astrolabe + src/main.rs", ["astrolabe/README.md", "src/main.rs"], undefined],
  ["empty file list", [], undefined],
  ["299 docs files", Array.from({ length: 299 }, (_, i) => `docs/file-${i}.md`), undefined],
  ["gh api failure", ["docs/README.md"], { fail: true }],
  ["malformed json payload", [], { rawPayload: "not-json" }],
] as [string, FileEntry[], { fail?: boolean; rawPayload?: string } | undefined][]) {
  test.skipIf(skip)(`fork-browser runs for ${label}`, () => {
    const r = runFilter("browser.sh", entries, opts);
    expect(r.code).toBe(0);
    expect(r.output).toBe("run=true");
  });
}

for (const [label, entries] of [
  ["docs/README.md", ["docs/README.md"]],
  ["src/main.rs", ["src/main.rs"]],
  ["CHANGELOG.md", ["CHANGELOG.md"]],
  ["README.md", ["README.md"]],
  [".claude/settings.json", [".claude/settings.json"]],
  [".github/workflows/ci.yml", [".github/workflows/ci.yml"]],
  ["astrolabe/crates/astrolabe-relay/src/main.rs", ["astrolabe/crates/astrolabe-relay/src/main.rs"]],
  ["rename docs/a.md -> docs/b.md", [{ filename: "docs/b.md", previous_filename: "docs/a.md" }]],
  ["298 renamed src files", Array.from({ length: 298 }, (_, i) => ({ filename: `src/b-${i}.rs`, previous_filename: `src/a-${i}.rs` }))],
] as [string, FileEntry[]][]) {
  test.skipIf(skip)(`fork-mods skips for ${label}`, () => {
    const r = runFilter("mods.sh", entries);
    expect(r.code).toBe(0);
    expect(r.output).toBe("run=false");
  });
}

for (const [label, entries, opts] of [
  ["defaults/mods/decisions/main.js", ["defaults/mods/decisions/main.js"], undefined],
  ["defaults/AGENTS.md", ["defaults/AGENTS.md"], undefined],
  ["scripts/fork/stamp-version", ["scripts/fork/stamp-version"], undefined],
  ["scripts/fork-mods.test.ts", ["scripts/fork-mods.test.ts"], undefined],
  ["scripts/agents.test.ts", ["scripts/agents.test.ts"], undefined],
  [".github/workflows/fork-mods.yml", [".github/workflows/fork-mods.yml"], undefined],
  [".github/workflows/fork-sync-paths.yml", [".github/workflows/fork-sync-paths.yml"], undefined],
  [".github/workflows/fork-mac-build.yml", [".github/workflows/fork-mac-build.yml"], undefined],
  [".github/workflows/fork-mac-queue.yml", [".github/workflows/fork-mac-queue.yml"], undefined],
  [".github/workflows/fork-browser.yml", [".github/workflows/fork-browser.yml"], undefined],
  ["astrolabe/tests/fixtures/state-sessions.json", ["astrolabe/tests/fixtures/state-sessions.json"], undefined],
  ["rename defaults/mods/decisions/main.js -> docs/foo.md", [{ filename: "docs/foo.md", previous_filename: "defaults/mods/decisions/main.js" }], undefined],
  ["rename scripts/fork/old.ts -> docs/old.md", [{ filename: "docs/old.md", previous_filename: "scripts/fork/old.ts" }], undefined],
  ["mixed src + defaults", ["src/main.rs", "defaults/mods/decisions/main.js"], undefined],
  ["empty file list", [], undefined],
  ["299 src files", Array.from({ length: 299 }, (_, i) => `src/file-${i}.rs`), undefined],
  ["gh api failure", ["docs/README.md"], { fail: true }],
  ["malformed json payload", [], { rawPayload: "not-json" }],
] as [string, FileEntry[], { fail?: boolean; rawPayload?: string } | undefined][]) {
  test.skipIf(skip)(`fork-mods runs for ${label}`, () => {
    const r = runFilter("mods.sh", entries, opts);
    expect(r.code).toBe(0);
    expect(r.output).toBe("run=true");
  });
}

// ---- the relay helpers inside Astrolabe.app (sign job) ----

const SIGN_JOB = MAC_BUILD_YML.split("\n  sign:\n")[1].split("\n  publish:\n")[0];
// Each step of the sign job, by its name.
function signStep(name: string): string {
  const parts = SIGN_JOB.split(/\n      - /);
  const step = parts.find((p) => p.startsWith(`name: ${name}\n`));
  expect(step).toBeTruthy();
  return step!;
}
const signStepNames = () => [...SIGN_JOB.matchAll(/\n      - name: (.+)\n/g)].map((m) => m[1]);

test("fork-mac-build.yml: every job gate and the one environment line are unchanged", () => {
  const gates = MAC_BUILD_YML.split("\n").filter((l) => /^\s*(if|environment):/.test(l)).map((l) => l.trim());
  expect(gates).toEqual([
    "if: github.ref == 'refs/heads/master'",
    // Step gates of the build and relay jobs' toolchain install retries.
    "if: steps.rust.outcome != 'success'",
    "if: steps.rust.outcome != 'success'",
    "if: steps.rust.outcome != 'success' && steps.rust-retry.outcome != 'success'",
    "if: steps.rust.outcome != 'success' && steps.rust-retry.outcome != 'success'",
    "if: github.ref == 'refs/heads/master'",
    "if: steps.relay-rust.outcome != 'success'",
    "if: steps.relay-rust.outcome != 'success'",
    "if: steps.relay-rust.outcome != 'success' && steps.relay-rust-retry.outcome != 'success'",
    "if: steps.relay-rust.outcome != 'success' && steps.relay-rust-retry.outcome != 'success'",
    "if: github.ref == 'refs/heads/master'",
    "environment: apple-signing",
    "if: env.HAS_CERT == 'true'",
    "if: ${{ !cancelled() && needs.sign.result == 'success' }}",
  ]);
  // The environment sits on the sign job, the one that can read the Apple secrets.
  expect(SIGN_JOB).toContain("\n    if: github.ref == 'refs/heads/master'\n");
  expect(SIGN_JOB).toContain("\n    environment: apple-signing\n");
});

test("fork-mac-build.yml: sign needs relay and requires Developer ID", () => {
  expect(SIGN_JOB.startsWith("    needs: [build, relay]\n")).toBe(true);
  expect(SIGN_JOB).toContain("\n      FORK_REQUIRE_DEVID: true\n");
  expect(SIGN_JOB).not.toContain("vars.FORK_REQUIRE_DEVID");
  expect(signStep("Sign")).toContain("if [[ $FORK_REQUIRE_DEVID == true ]]; then");
  expect(SIGN_JOB).toContain("            scripts/fork/verify-helpers\n");
});

test("fork-mac-build.yml: the relay artifact is checked and placed before signing, and each helper verified after", () => {
  const names = signStepNames();
  const unpack = names.indexOf("Unpack and check");
  const check = names.indexOf("Check the relay artifact");
  const sign = names.indexOf("Sign");
  const verify = names.indexOf("Check the helpers");
  const notarize = names.indexOf("Notarize and staple");
  expect(unpack).toBeGreaterThanOrEqual(0); // indexOf gives -1 for a missing step
  expect(check).toBeGreaterThan(unpack);
  expect(sign).toBeGreaterThan(check);
  expect(verify).toBeGreaterThan(sign);
  expect(notarize).toBeGreaterThan(verify);
  const c = signStep("Check the relay artifact");
  expect(c).toContain("WANT: ${{ needs.relay.outputs.sha256 }}");
  expect(c).toContain('"$APP/Contents/Helpers"');
  // The helper check runs on every build: no if:, no continue-on-error.
  const v = signStep("Check the helpers");
  expect(v).not.toMatch(/\n\s+(if|continue-on-error):/);
  expect(v).toContain('"$GITHUB_WORKSPACE/scripts/fork/verify-helpers" "$APP/Contents/Helpers"');
  expect(c).not.toMatch(/\n\s+(if|continue-on-error):/);
  // The download of the relay artifact is not optional either.
  expect(SIGN_JOB).toContain("        with:\n          name: astrolabe-macos-aarch64\n          path: ${{ runner.temp }}/relay\n");
  expect(SIGN_JOB).not.toContain("continue-on-error");
});

// Runs the "Check the relay artifact" step's script against fixture tarballs
// (copies of /usr/bin/true as the three programs). macOS only (file, ditto).
const macOnly = process.platform !== "darwin";
function checkScript(): string {
  const step = signStep("Check the relay artifact");
  const lines = step.split("        run: |\n")[1].split("\n");
  const end = lines.findIndex((l) => l.trim() !== "" && !l.startsWith("          "));
  return lines.slice(0, end < 0 ? undefined : end).map((l) => l.slice(10)).join("\n");
}
function runCheck(build: (root: string) => void, opts: { want?: string; extra?: (relay: string) => void } = {}) {
  const t = mkdtempSync(join(tmpdir(), "relay-artifact-"));
  try {
    const pack = join(t, "pack/astrolabe");
    mkdirSync(pack, { recursive: true });
    build(pack);
    const relay = join(t, "relay");
    mkdirSync(relay);
    const tar = spawnSync("tar", ["--no-mac-metadata", "-C", join(t, "pack"), "-czf", join(relay, "astrolabe-macos-aarch64.tar.gz"), "astrolabe"], { env: { ...process.env, COPYFILE_DISABLE: "1" } });
    expect(tar.status).toBe(0);
    const sha = spawnSync("shasum", ["-a", "256", "astrolabe-macos-aarch64.tar.gz"], { cwd: relay, encoding: "utf8" }).stdout;
    writeFileSync(join(relay, "astrolabe-macos-aarch64.tar.gz.sha256"), sha);
    opts.extra?.(relay);
    const app = join(t, "app/Herdr Dev.app");
    mkdirSync(join(app, "Contents/MacOS"), { recursive: true });
    const r = spawnSync("bash", ["-c", `set -euo pipefail\n${checkScript()}`], {
      encoding: "utf8",
      env: { PATH: process.env.PATH ?? "/usr/bin:/bin", RUNNER_TEMP: t, APP: app, WANT: opts.want ?? sha.split(" ")[0] },
    });
    const placed = spawnSync("bash", ["-c", 'cd "$1" 2>/dev/null && ls -1 | tr "\\n" " "', "_", join(app, "Contents/Helpers")], { encoding: "utf8" }).stdout;
    return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? ""), placed };
  } finally {
    rmSync(t, { recursive: true, force: true });
  }
}
const goodTrio = (p: string) => {
  for (const b of ["astrolabe-relay", "astrolabe-ctl", "astrolabe-hook"]) {
    writeFileSync(join(p, b), readFileSync("/usr/bin/true"));
    chmodSync(join(p, b), 0o755);
  }
  writeFileSync(join(p, "THIRD-PARTY-NOTICES"), "notices\n");
};

test.skipIf(macOnly)("Check the relay artifact: a good tarball puts exactly the three programs in Contents/Helpers", () => {
  const r = runCheck(goodTrio);
  expect(r.code).toBe(0);
  expect(r.placed).toBe("astrolabe-ctl astrolabe-hook astrolabe-relay ");
});

for (const [why, build, opts] of [
  ["a sha256 other than relay's output", goodTrio, { want: "0".repeat(64) }],
  ["an empty relay sha256 output", goodTrio, { want: "" }],
  ["an extra file in the tarball", (p: string) => { goodTrio(p); writeFileSync(join(p, "extra"), "x"); }, {}],
  ["a missing program", (p: string) => { goodTrio(p); rmSync(join(p, "astrolabe-hook")); }, {}],
  ["a symlink for a program", (p: string) => { goodTrio(p); rmSync(join(p, "astrolabe-ctl")); symlinkSync("/usr/bin/true", join(p, "astrolabe-ctl")); }, {}],
  ["a program that is not Mach-O", (p: string) => { goodTrio(p); writeFileSync(join(p, "astrolabe-hook"), "#!/bin/sh\n"); }, {}],
  ["an extra file in the artifact", goodTrio, { extra: (relay: string) => writeFileSync(join(relay, "other"), "x") }],
] as [string, (p: string) => void, { want?: string; extra?: (relay: string) => void }][]) {
  test.skipIf(macOnly)(`Check the relay artifact refuses ${why}`, () => {
    const r = runCheck(build, opts);
    expect(r.code).toBe(1);
    expect(r.out).toContain("::error::");
    expect(r.placed).toBe("");
  });
}
