// FORK(ci): tests for the path-filter jobs in fork-browser.yml and fork-mods.yml
// and the job-level concurrency groups in fork-mac-build.yml. Each filter test
// extracts the step script directly from the workflow file and runs it against
// a gh stand-in.
import { test, expect, beforeAll, afterAll } from "bun:test";
import { mkdtempSync, writeFileSync, readFileSync, rmSync, chmodSync, mkdirSync } from "node:fs";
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

test("fork-mac-build.yml releases the app when only the relay build fails", () => {
  expect(MAC_BUILD_YML).toContain("  publish:\n    needs: [build, sign, relay]\n    # Runs when sign passed, whatever relay did (see relay).\n    if: ${{ !cancelled() && needs.sign.result == 'success' }}\n");
  // Every relay step in publish is skipped when relay did not pass.
  const publish = MAC_BUILD_YML.split("\n  publish:\n")[1];
  expect(publish.match(/name: astrolabe-macos-aarch64\n/g)?.length).toBe(1);
  expect(publish).toContain("      - name: Add the relay\n        if: needs.relay.result == 'success'\n        continue-on-error: true\n");
  expect(publish).toContain("        if: needs.relay.result == 'success'\n        continue-on-error: true\n        with:\n          name: astrolabe-macos-aarch64\n");
  expect(publish).toContain("      - name: Attest where the relay was built\n        id: relay-attest\n        if: env.RELAY_TARBALL == '1'\n        continue-on-error: true\n");
  expect(publish).toContain('if [ -n "${RELAY_TARBALL:-}" ] && [ "$RELAY_ATTESTED" = success ]; then');
});

test("fork-mac-build.yml ships the relay built with the toolchain fork-astrolabe.yml tests", () => {
  const tested = readFileSync(join(ROOT, ".github/workflows/fork-astrolabe.yml"), "utf8").match(/\n  RUST_TOOLCHAIN: (\S+)\n/)?.[1];
  expect(tested).toBeTruthy();
  expect(MAC_BUILD_YML).toContain(`\n  RELAY_TOOLCHAIN: ${tested}\n`);
});

test("fork-browser.yml wires changes output to browser-webkit without renaming the check", () => {
  expect(BROWSER_YML).toContain("  changes:\n");
  expect(BROWSER_YML).toContain("  browser-webkit:\n    needs: [changes]\n    if: ${{ !cancelled() && (github.event_name == 'push' || needs.changes.outputs.run != 'false') }}\n");
});

test("fork-mods.yml wires changes output to the full fork-mods matrix", () => {
  expect(MODS_YML).toContain("  changes:\n");
  // Skipped per step, never per job: the ruleset requires each matrix leg by
  // name, and a job-level skip reports one "fork-mods" check, which blocks the PR.
  expect(MODS_YML).toContain("  fork-mods:\n    needs: [changes]\n");
  expect(MODS_YML).toContain("    if: ${{ !cancelled() }}\n");
  expect(MODS_YML).toContain("      RUN: ${{ github.event_name == 'push' || needs.changes.outputs.run != 'false' }}\n");
  const steps = MODS_YML.split("  fork-mods:\n")[1].split("\n    steps:\n")[1].split(/\n  \S/)[0]
    .split(/^      - /m).slice(1);
  expect(steps.length).toBe(6); // FORK(browser): the scripts/fork test-dependency install
  for (const step of steps) expect(step).toMatch(/^(if: env\.RUN [!=]= 'true'|.*\n\s+if: env\.RUN == 'true'\n)/s);
  expect(MODS_YML).toContain("os: [ubuntu-latest, windows-latest, macos-latest]");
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
  ["scripts/fork/daily-update", ["scripts/fork/daily-update"]],
  ["README.md", ["README.md"]],
  ["AGENTS.md", ["AGENTS.md"]],
  ["CLAUDE.md", ["CLAUDE.md"]],
  ["astrolabe/crates/astrolabe-relay/src/main.rs", ["astrolabe/crates/astrolabe-relay/src/main.rs"]],
  ["all skip-safe kinds", ["docs/README.md", ".claude/settings.json", "scripts/fork/daily-update", "README.md"]],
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
  ["scripts/fork/daily-update", ["scripts/fork/daily-update"], undefined],
  ["scripts/fork-mods.test.ts", ["scripts/fork-mods.test.ts"], undefined],
  ["scripts/agents.test.ts", ["scripts/agents.test.ts"], undefined],
  [".github/workflows/fork-mods.yml", [".github/workflows/fork-mods.yml"], undefined],
  [".github/workflows/fork-sync-paths.yml", [".github/workflows/fork-sync-paths.yml"], undefined],
  [".github/workflows/fork-mac-build.yml", [".github/workflows/fork-mac-build.yml"], undefined],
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
