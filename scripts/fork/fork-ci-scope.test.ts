// FORK(ci-scope): tests for fork-ci-scope.yml, the job that lets a PR skip ci.yml's platform
// tests and the UI smoke run. The filter's own script is taken from the workflow and run with a
// gh stand-in. The last tests search the sources for the files the app's tests and the smoke run
// read, so a new one in a folder the filter calls safe fails here instead of being skipped.
import { afterAll, beforeAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, posix } from "node:path";

const ROOT = join(import.meta.dir, "../..");
const read = (path: string) => readFileSync(join(ROOT, path), "utf8").replace(/\r\n/g, "\n");
const SCOPE = read(".github/workflows/fork-ci-scope.yml");
const CI = read(".github/workflows/ci.yml");
const SMOKE = read(".github/workflows/fork-ui-smoke.yml");
const skip = process.platform === "win32";
let dir = "";

beforeAll(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "fork-ci-scope-test-"));
  const lines = SCOPE.split("        run: |\n")[1].split("\n");
  const end = lines.findIndex(l => l.trim() !== "" && !l.startsWith("          "));
  writeFileSync(join(dir, "scope.sh"), lines.slice(0, end < 0 ? undefined : end).map(l => l.slice(10)).join("\n") + "\n");
  mkdirSync(join(dir, "bin"));
  writeFileSync(join(dir, "bin/gh"), `#!/bin/bash\nprintf '%s\\n' "$*" >"${dir}/gh.args"\n[ -n "$STUB_FAIL" ] && exit 1\ncat "${dir}/files.json"\n`);
  chmodSync(join(dir, "bin/gh"), 0o755);
});
afterAll(() => { if (dir) rmSync(dir, { recursive: true, force: true }); });

type Entry = string | [string, string];
function scope(entries: Entry[], opts: { event?: string; fail?: boolean; raw?: string } = {}) {
  const out = join(dir, "output");
  writeFileSync(out, "");
  // gh prints one compact JSON array a line, as `tojson` makes it.
  writeFileSync(join(dir, "files.json"), opts.raw ?? entries.map(e => JSON.stringify(typeof e === "string" ? [e, null] : e) + "\n").join(""));
  const r = spawnSync("bash", [join(dir, "scope.sh")], {
    encoding: "utf8",
    env: { PATH: `${join(dir, "bin")}:${process.env.PATH ?? "/usr/bin:/bin"}`, GITHUB_OUTPUT: out, GH_TOKEN: "t", REPO: "cameronsjo/astrolabe", PR: "7", EVENT: opts.event ?? "pull_request", STUB_FAIL: opts.fail ? "1" : "" },
  });
  expect(r.status).toBe(0);
  return Object.fromEntries(readFileSync(out, "utf8").trim().split("\n").map(l => l.split("="))) as { app: string; ui: string };
}
const RUN = { app: "true", ui: "true" }, SKIP = { app: "false", ui: "false" }, SHOTS = { app: "false", ui: "true" };

for (const [label, entries, want] of [
  ["fork docs", ["docs/fork/CHANGES.md"], SKIP],
  ["agent settings", [".claude/settings.json"], SKIP],
  ["a fork script", ["scripts/fork/stamp-version"], SKIP],
  ["the relay", ["astrolabe/crates/astrolabe-relay/src/main.rs"], SKIP],
  ["a fork workflow", [".github/workflows/fork-mods.yml"], SKIP],
  ["CLAUDE.md", ["CLAUDE.md"], SKIP],
  ["a move within fork docs", [["docs/fork/b.md", "docs/fork/a.md"]], SKIP],
  ["298 fork docs", Array.from({ length: 298 }, (_, i) => `docs/fork/${i}.md`), SKIP],
  ["the smoke script", ["scripts/fork/ui-smoke"], SHOTS],
  ["a smoke fixture", ["scripts/fork/ui-smoke-fixtures/forgectl"], SHOTS],
  ["the smoke workflow", [".github/workflows/fork-ui-smoke.yml"], SHOTS],
  ["a doc the smoke run opens", ["docs/fork/attention.md"], SHOTS],
  ["the app", ["src/main.rs"], RUN],
  ["a mod", ["defaults/mods/decisions/main.js"], RUN],
  ["Cargo.lock", ["Cargo.lock"], RUN],
  ["ci.yml", [".github/workflows/ci.yml"], RUN],
  ["release.yml", [".github/workflows/release.yml"], RUN],
  ["this filter", [".github/workflows/fork-ci-scope.yml"], RUN],
  ["an upstream script", ["scripts/ci-sources"], RUN],
  ["an upstream doc", ["docs/commands.md"], RUN],
  ["README.md", ["README.md"], RUN],
  ["CHANGELOG.md", ["CHANGELOG.md"], RUN],
  ["a relay fixture", ["astrolabe/tests/fixtures/relay-events.jsonl"], RUN],
  ["fork docs and the app", ["docs/fork/CHANGES.md", "src/main.rs"], RUN],
  ["the app moved into fork docs", [["docs/fork/old.md", "src/old.rs"]], RUN],
  ["a file nobody listed", ["new-folder/x"], RUN],
  ["no files", [], RUN],
  ["299 fork docs", Array.from({ length: 299 }, (_, i) => `docs/fork/${i}.md`), RUN],
] as [string, Entry[], typeof RUN][]) {
  test.skipIf(skip)(`scope: ${label}`, () => expect(scope(entries)).toEqual(want));
}

test.skipIf(skip)("scope: a push, an API error or an unreadable answer runs everything", () => {
  expect(scope(["docs/fork/CHANGES.md"], { event: "push" })).toEqual(RUN);
  expect(scope(["docs/fork/CHANGES.md"], { fail: true })).toEqual(RUN);
  expect(scope([], { raw: "not json\n" })).toEqual(RUN);
  expect(scope([], { raw: '["docs/fork/CHANGES.md"]\n' })).toEqual(RUN);
  expect(scope([], { raw: '[null,null]\n' })).toEqual(RUN);
});

test("ci.yml: no answer runs the tests, and `test` passes without them only when scope said so", () => {
  expect(CI).toContain("  platform-tests:\n    # FORK(ci-scope): no answer runs the tests; `test` below checks why they were skipped.\n    needs: [scope]\n    if: ${{ !cancelled() && needs.scope.outputs.app != 'false' }}\n");
  expect(SMOKE).toContain("    needs: [scope]\n    if: ${{ !cancelled() && needs.scope.outputs.ui != 'false' }}\n");
  expect(CI).toContain("  test:\n    needs: [scope, platform-tests, dependencies]\n    if: always()\n");
});

// Runs `test`'s own script for each set of results.
test.skipIf(skip)("ci.yml: the required `test` check", () => {
  const lines = CI.split("\n  test:\n")[1].split("      - run: |\n")[1].split("\n").filter(l => l.startsWith("          ")).map(l => l.slice(10));
  const gate = (tests: string, dependencies: string, scopeResult: string, app: string) => {
    const script = lines.join("\n")
      .replaceAll("${{ needs.platform-tests.result }}", tests).replaceAll("${{ needs.dependencies.result }}", dependencies)
      .replaceAll("${{ needs.scope.result }}", scopeResult).replaceAll("${{ needs.scope.outputs.app }}", app);
    expect(script).not.toContain("${{");
    return spawnSync("bash", ["-e", "-c", script]).status === 0; // as GitHub runs a step with no shell named
  };
  expect(gate("success", "success", "success", "true")).toBe(true);
  expect(gate("skipped", "success", "success", "false")).toBe(true);
  for (const tests of ["failure", "cancelled", "skipped"]) expect(gate(tests, "success", "success", "true")).toBe(false);
  for (const tests of ["failure", "cancelled"]) expect(gate(tests, "success", "success", "false")).toBe(false);
  for (const result of ["failure", "cancelled", "skipped"]) {
    expect(gate("success", result, "success", "true")).toBe(false);
    expect(gate("skipped", result, "success", "false")).toBe(false);
    expect(gate("skipped", "success", result, "")).toBe(false);
  }
});

// Every path-like word in the file that names a file of this repo.
function named(file: string): string[] {
  const from = posix.dirname(file);
  const found = new Set<string>();
  for (const [word] of read(file).matchAll(/[\w.$][\w.$/-]*/g)) {
    if (!word.includes("/") && !word.endsWith(".md")) continue;
    const bare = word.replace(/^\$\w+\//, "").replace(/[.,]$/, "");
    for (const path of [posix.normalize(bare.replace(/^(\.\.?\/)+/, "")), posix.normalize(posix.join(from, bare))]) {
      if (!path.startsWith(".." ) && path !== "." && existsSync(join(ROOT, path)) && statSync(join(ROOT, path)).isFile()) found.add(path);
    }
  }
  return [...found];
}
const tracked = () => spawnSync("git", ["ls-files"], { cwd: ROOT, encoding: "utf8" }).stdout.trim().split("\n");
const string = /include_(?:str|bytes)!\(\s*(?:concat!\(\s*env!\("CARGO_MANIFEST_DIR"\),\s*)?"([^"]+)"/g;

test.skipIf(skip)("every file the app's Rust code includes runs the tests", () => {
  const included = new Set<string>();
  for (const file of tracked().filter(f => /^(src|tests|crates)\/.*\.rs$/.test(f) || f === "build.rs")) {
    for (const [, path] of read(file).matchAll(string)) {
      const at = path.startsWith("/") ? path.slice(1) : posix.normalize(posix.join(posix.dirname(file), path));
      if (existsSync(join(ROOT, at))) included.add(at);
    }
  }
  // The three found by hand on 2026-12-25: were the search broken, they would be missing.
  for (const known of ["scripts/fork/app-latest", ".github/workflows/fork-mac-build.yml", "astrolabe/tests/fixtures/relay-events.jsonl"]) expect([...included]).toContain(known);
  for (const path of included) if (/^(docs|scripts|astrolabe|\.claude|\.github)\/|^[^/]+\.md$/.test(path)) expect([path, scope([path]).app]).toEqual([path, "true"]);
}, 60000);

test.skipIf(skip)("every repo file the smoke run names takes shots", () => {
  const names = named("scripts/fork/ui-smoke");
  for (const known of ["docs/fork/attention.md", "astrolabe/tests/fixtures/state-sessions.json"]) expect(names).toContain(known);
  // Named in a comment only: how the script is explained, not what it reads.
  const prose = ["docs/fork/review-items.md"];
  for (const path of names.filter(p => !prose.includes(p))) expect([path, scope([path]).ui]).toEqual([path, "true"]);
}, 60000);
