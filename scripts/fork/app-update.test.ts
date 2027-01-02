// FORK(app-update): scripts/fork/stamp-version and scripts/fork/app-latest,
// the CI half of fork builds going through the app's built-in updater.
// app-latest runs against a gh stand-in that serves fixture API answers and
// release files from a temp folder.
import { test, expect, beforeEach, afterEach } from "bun:test";
import { mkdtempSync, writeFileSync, readFileSync, rmSync, chmodSync, mkdirSync, existsSync, copyFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const ROOT = join(import.meta.dir, "../..");
const skip = process.platform === "win32" || spawnSync("jq", ["--version"]).status !== 0;
const REPO = "o/r";
const SHA = "a".repeat(40);
let dir = "";

// ---- stamp-version ----

function stampIn(toml: string, lock: string, n: string) {
  const d = mkdtempSync(join(tmpdir(), "stamp-version-"));
  mkdirSync(join(d, "scripts/fork"), { recursive: true });
  copyFileSync(join(ROOT, "scripts/fork/stamp-version"), join(d, "scripts/fork/stamp-version"));
  chmodSync(join(d, "scripts/fork/stamp-version"), 0o755);
  writeFileSync(join(d, "Cargo.toml"), toml);
  writeFileSync(join(d, "Cargo.lock"), lock);
  const r = spawnSync("bash", [join(d, "scripts/fork/stamp-version"), n], { encoding: "utf8" });
  const out = { code: r.status, stdout: r.stdout.trim(), stderr: r.stderr, toml: readFileSync(join(d, "Cargo.toml"), "utf8"), lock: readFileSync(join(d, "Cargo.lock"), "utf8") };
  rmSync(d, { recursive: true, force: true });
  return out;
}
const TOML = '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "9.9.9"\n\n[package]\nname = "herdr-app"\nversion = "0.1.21"\n\n[dependencies]\nx = { version = "0.1.21" }\n';
const LOCK = '[[package]]\nname = "herdr-app"\nversion = "0.1.21"\n\n[[package]]\nname = "herdr-helper"\nversion = "0.1.21"\n';

test.skipIf(skip)("stamp-version pads the build number and edits [package] and the lock's herdr-app only", () => {
  const r = stampIn(TOML, LOCK, "412");
  expect(r.code).toBe(0);
  expect(r.stdout).toBe("0.1.21-fork-000412");
  expect(r.toml).toContain('[package]\nname = "herdr-app"\nversion = "0.1.21-fork-000412"');
  expect(r.toml).toContain('[workspace.package]\nversion = "9.9.9"');
  expect(r.toml).toContain('x = { version = "0.1.21" }');
  expect(r.lock).toContain('name = "herdr-app"\nversion = "0.1.21-fork-000412"');
  expect(r.lock).toContain('name = "herdr-helper"\nversion = "0.1.21"');
});

// Cargo parses the version as semver, which refuses a numeric identifier
// with leading zeros (fork.000249 broke the first master build).
test.skipIf(skip)("the stamped version is valid semver for Cargo", () => {
  const v = stampIn(TOML, LOCK, "249").stdout;
  const m = v.match(/^\d+\.\d+\.\d+-(.+)$/);
  expect(m).not.toBeNull();
  for (const id of m![1].split(".")) {
    expect(id).toMatch(/^[0-9A-Za-z-]+$/);
    if (/^\d+$/.test(id)) expect(id === "0" || !id.startsWith("0")).toBe(true);
  }
});

test.skipIf(skip)("stamp-version refuses a bad number or a file it does not know", () => {
  for (const n of ["", "x", "1234567", "-1"]) expect(stampIn(TOML, LOCK, n).code).toBe(2);
  expect(stampIn(TOML.replace('"0.1.21"\n\n[dep', '"0.1.21-rc.1"\n\n[dep'), LOCK, "1").code).toBe(2);
  const noLock = stampIn(TOML, '[[package]]\nname = "other"\nversion = "0.1.21"\n', "1");
  expect(noLock.code).toBe(2);
});

test.skipIf(skip)("the real Cargo.toml and Cargo.lock stamp cleanly", () => {
  const r = stampIn(readFileSync(join(ROOT, "Cargo.toml"), "utf8"), readFileSync(join(ROOT, "Cargo.lock"), "utf8"), "7");
  expect(r.code).toBe(0);
  expect(r.stdout).toMatch(/^\d+\.\d+\.\d+-fork-000007$/);
});

// ---- app-latest ----

const GH = `#!/bin/bash
# A stand-in for gh: api answers from $FIX/api/<path, / as _>[_<head_sha>].json,
# release files from $FIX/rel/<tag>/. Logs every call to $FIX/calls.
printf '%s\\n' "$*" >> "$FIX/calls"
if [ "$1" = api ]; then
  path=\${2%%\\?*}; key=\${path//\\//_}
  case $2 in *head_sha=*) h=\${2#*head_sha=}; key="\${key}_\${h%%&*}" ;; esac
  f="$FIX/api/$key.json"
  [ -f "$f" ] || { [ -n "$API_DOWN" ] && echo "HTTP 502" >&2 || echo "HTTP 404: Not Found" >&2; exit 1; }
  if [ "$3" = --jq ]; then jq -r "$4" "$f"; else cat "$f"; fi
  exit
fi
if [ "$1" = attestation ]; then [ -z "$ATTEST_FAIL" ]; exit; fi
[ "$1" = release ] || exit 3
case $2 in
  download) tag=$3; shift 3; pat='' out=''
    while [ $# -gt 0 ]; do case $1 in -p) pat=$2; shift 2 ;; -D) out=$2; shift 2 ;; *) shift ;; esac; done
    [ -f "$FIX/rel/$tag/$pat" ] || exit 1
    mkdir -p "$out" && cp "$FIX/rel/$tag/$pat" "$out/" ;;
  create) mkdir -p "$FIX/rel/$3" "$FIX/api"
    printf '{"id": 1, "draft": false, "assets": [{"name": "latest.json"}]}' > "$FIX/api/repos_${REPO.replace("/", "_")}_releases_tags_$3.json" ;;
  upload) if [ "$(grep -c '^release upload' "$FIX/calls")" -le "\${UPLOAD_FAILS:-0}" ]; then
      rm -f "$FIX/rel/$3/latest.json"; echo "HTTP 500" >&2; exit 1 # as --clobber: the old file goes first
    fi
    mkdir -p "$FIX/rel/$3" && cp "$4" "$FIX/rel/$3/" ;;
  *) exit 3 ;;
esac
`;

const TARBALL = "a stand-in tarball\n";
const TAR_SHA = new Bun.CryptoHasher("sha256").update(TARBALL).digest("hex");
const B = "b".repeat(40), C = "c".repeat(40);

const api = (path: string, body: unknown) => writeFileSync(join(dir, "api", path.replaceAll("/", "_") + ".json"), JSON.stringify(body));
const rel = (tag: string, name: string, body: unknown) => {
  mkdirSync(join(dir, "rel", tag), { recursive: true });
  writeFileSync(join(dir, "rel", tag, name), typeof body === "string" ? body : JSON.stringify(body));
};
const manifest = (version: string, sha = SHA, over: Record<string, string> = {}) => ({
  version,
  targets: { "macos-aarch64": { url: `https://github.com/${REPO}/releases/download/browser-${sha}/herdr-browser-webkit.tar.gz`, sha256: TAR_SHA, ...over } },
});
const WFS = [".github/workflows/ci.yml", ".github/workflows/fork-browser.yml", ".github/workflows/fork-mac-build.yml"];
const green = (n: number) => WFS.map((path) => ({ path, status: "completed", conclusion: "success", run_number: n }));
// The pushes to master whose build passed, newest first.
const BUILDS = `repos/${REPO}/actions/workflows/fork-mac-build.yml/runs`;
const master = (...shas: string[]) => api(BUILDS, { workflow_runs: shas.map((head_sha) => ({ head_sha })) });
function ready(sha = SHA, n = 412, over: { runs?: unknown[]; prs?: unknown[]; draft?: boolean; version?: string } = {}) {
  api(`repos/${REPO}/commits/${sha}/pulls`, over.prs ?? [{ number: 5, merged_at: "x", base: { ref: "master" }, merge_commit_sha: sha }]);
  api(`repos/${REPO}/actions/runs_${sha}`, { workflow_runs: over.runs ?? green(n) });
  api(`repos/${REPO}/releases/tags/browser-${sha}`, { id: 2, draft: over.draft ?? false });
  rel(`browser-${sha}`, "app-latest.json", manifest(over.version ?? `0.1.21-fork-${String(n).padStart(6, "0")}`, sha));
  rel(`browser-${sha}`, "herdr-browser-webkit.tar.gz", TARBALL);
}
function holds(version: string, sha = C) {
  rel("app-latest", "latest.json", manifest(version, sha));
  api(`repos/${REPO}/releases/tags/app-latest`, { id: 1, draft: false, assets: [{ name: "latest.json" }] });
}
function run(env: Record<string, string> = {}) {
  const r = spawnSync("bash", [join(ROOT, "scripts/fork/app-latest")], {
    encoding: "utf8",
    env: { ...process.env, PATH: `${join(dir, "bin")}:${process.env.PATH}`, FIX: dir, REPO, ...env },
  });
  const latest = join(dir, "rel/app-latest/latest.json");
  return { code: r.status, out: r.stdout + r.stderr, latest: existsSync(latest) ? JSON.parse(readFileSync(latest, "utf8")) : null };
}
const D = "d".repeat(40), E = "e".repeat(40);
// fork-astrolabe.yml's push runs on master, newest first.
const relayRuns = (...runs: [string, string, string | null][]) =>
  api(`repos/${REPO}/actions/workflows/fork-astrolabe.yml/runs`, { workflow_runs: runs.map(([head_sha, status, conclusion]) => ({ head_sha, status, conclusion })) });
const contains = (sha: string, older: string, status = "ahead") => api(`repos/${REPO}/compare/${older}...${sha}`, { status });
const calls = () => (existsSync(join(dir, "calls")) ? readFileSync(join(dir, "calls"), "utf8") : "");

beforeEach(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "app-latest-"));
  mkdirSync(join(dir, "bin"));
  mkdirSync(join(dir, "api"));
  writeFileSync(join(dir, "bin/gh"), GH);
  chmodSync(join(dir, "bin/gh"), 0o755);
  // An earlier push whose relay tests passed, for commits with no fork-astrolabe run.
  relayRuns([D, "completed", "success"]);
  for (const sha of [SHA, B]) contains(sha, D);
});
afterEach(() => { if (dir) rmSync(dir, { recursive: true, force: true }); });

test.skipIf(skip)("a merged, green, attested build becomes app-latest (created on first use)", () => {
  master(SHA);
  ready();
  const r = run();
  expect(r.code).toBe(0);
  expect(r.out).toContain("now 0.1.21-fork-000412");
  expect(r.latest).toEqual(manifest("0.1.21-fork-000412"));
  expect(calls()).toContain("release create app-latest");
  expect(calls()).toContain(`--source-digest ${SHA}`);
  expect(calls()).toContain(`--cert-identity https://github.com/${REPO}/.github/workflows/fork-mac-build.yml@refs/heads/master`);
});

test.skipIf(skip)("the newest commit not ready yet: it takes the newest older one that is", () => {
  master(B, SHA);
  ready(B, 413, { runs: [...green(413).slice(0, 2), { path: WFS[2], status: "in_progress", conclusion: null, run_number: 413 }] });
  ready(SHA, 412);
  const r = run();
  expect(r.out).toContain("fork-mac-build.yml has not succeeded");
  expect(r.latest.version).toBe("0.1.21-fork-000412");
});

test.skipIf(skip)("a failed run of any required workflow holds that commit back, even beside a success", () => {
  master(SHA);
  ready(SHA, 412, { runs: [...green(412), { path: WFS[0], status: "completed", conclusion: "failure", run_number: 1 }] });
  const r = run();
  expect(r.out).toContain("a run of .github/workflows/ci.yml failed");
  expect(r.latest).toBeNull();
});

test.skipIf(skip)("a commit that is not a PR merge, a draft, or a build without a manifest never moves it", () => {
  master(SHA);
  ready(SHA, 412, { prs: [] });
  expect(run().latest).toBeNull();
  ready(SHA, 412, { draft: true });
  expect(run().out).toContain("still a draft");
  ready();
  rmSync(join(dir, "rel", `browser-${SHA}`, "app-latest.json"));
  const r = run();
  expect(r.out).toContain("has no app-latest.json");
  expect(r.code).toBe(0);
  expect(r.latest).toBeNull();
});

test.skipIf(skip)("a relay run that ended without a verdict is said to have ended, one still running is not", () => {
  master(SHA);
  const relay = (status: string, conclusion: string | null) => {
    ready(SHA, 412, { runs: [...green(412), { path: ".github/workflows/fork-astrolabe.yml", status, conclusion, run_number: 9 }] });
    return run();
  };
  for (const conclusion of ["neutral", "stale"]) {
    const r = relay("completed", conclusion);
    expect(r.out).toContain(`fork-astrolabe.yml did not pass on master (${conclusion})`);
    expect(r.out).not.toContain("has not finished");
    expect(r.latest).toBeNull();
  }
  const r = relay("in_progress", null);
  expect(r.out).toContain("fork-astrolabe.yml has not finished on master yet");
  expect(r.latest).toBeNull();
});

test.skipIf(skip)("it never moves backwards or sideways, and stops scanning at what it holds", () => {
  master(SHA, B);
  ready(SHA, 99);
  ready(B, 98);
  holds("0.1.21-fork-000100");
  let r = run();
  expect(r.out).toContain("is not newer than");
  expect(r.latest.version).toBe("0.1.21-fork-000100");
  expect(calls()).not.toContain(`commits/${B}/pulls`);
  holds("0.1.21-fork-000412", SHA);
  ready(SHA, 412);
  expect(run().out).toContain("already at");
  ready(SHA, 101, { version: "0.1.22-fork-000101" });
  r = run();
  expect(r.latest.version).toBe("0.1.22-fork-000101");
  expect(calls()).not.toContain("release create");
});

test.skipIf(skip)("the same version with another sha256 is an error", () => {
  master(SHA);
  ready();
  rel("app-latest", "latest.json", manifest("0.1.21-fork-000412", SHA, { sha256: "d".repeat(64) }));
  api(`repos/${REPO}/releases/tags/app-latest`, { id: 1, draft: false, assets: [{ name: "latest.json" }] });
  expect(run().code).toBe(1);
});

// The repo was renamed: a build from before names the old one, for good.
test.skipIf(skip)("a build made under the repo's old name moves the feed, its attestation pinned to that name", () => {
  master(SHA);
  ready();
  const url = `https://github.com/o/was/releases/download/browser-${SHA}/herdr-browser-webkit.tar.gz`;
  rel(`browser-${SHA}`, "app-latest.json", manifest("0.1.21-fork-000412", SHA, { url }));
  expect(run({ REPO_WAS: "o/was" }).code).toBe(0);
  expect(calls()).toContain("--repo o/was --cert-identity https://github.com/o/was/.github/workflows/fork-mac-build.yml@refs/heads/master");
  // Any other repo's address is still refused.
  expect(run({ REPO_WAS: "o/other" }).code).toBe(1);
});

test.skipIf(skip)("a bad manifest, tarball or attestation fails and moves nothing", () => {
  master(SHA);
  const cases: [string, () => void, Record<string, string>?][] = [
    ["foreign url", () => rel(`browser-${SHA}`, "app-latest.json", manifest("0.1.21-fork-000412", SHA, { url: "https://example.com/x.tar.gz" }))],
    ["no sha256", () => rel(`browser-${SHA}`, "app-latest.json", manifest("0.1.21-fork-000412", SHA, { sha256: "" }))],
    ["plain version", () => rel(`browser-${SHA}`, "app-latest.json", manifest("0.1.21", SHA))],
    ["version not the run number", () => rel(`browser-${SHA}`, "app-latest.json", manifest("999.0.0-fork-999999", SHA))],
    ["tarball differs", () => rel(`browser-${SHA}`, "herdr-browser-webkit.tar.gz", "something else\n")],
    ["no attestation", () => {}, { ATTEST_FAIL: "1" }],
  ];
  for (const [name, spoil, env] of cases) {
    ready();
    spoil();
    const r = run(env);
    expect({ name, code: r.code }).toEqual({ name, code: 1 });
    expect(r.latest).toBeNull();
  }
});

test.skipIf(skip)("a latest.json it cannot read is an error, never 'holds nothing'", () => {
  master(SHA);
  ready();
  api(`repos/${REPO}/releases/tags/app-latest`, { id: 1, draft: false, assets: [{ name: "latest.json" }] });
  const r = run();
  expect(r.code).toBe(1);
  expect(r.out).toContain("could not read app-latest's latest.json");
  expect(calls()).not.toContain("release upload");
  rmSync(join(dir, "api", `repos_${REPO.replace("/", "_")}_releases_tags_app-latest.json`));
  expect(run({ API_DOWN: "1" }).out).toContain("did not answer");
  api(`repos/${REPO}/releases/tags/app-latest`, { id: 1, draft: false, assets: [] });
  expect(run().out).toContain("could not read app-latest's latest.json");
});

test.skipIf(skip)("an upload that fails after the old latest.json went is tried again", () => {
  master(SHA);
  ready();
  holds("0.1.21-fork-000400");
  const r = run({ UPLOAD_FAILS: "2", ASTROLABE_LATEST_WAIT: "0" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("now 0.1.21-fork-000412");
  expect(r.latest).toEqual(manifest("0.1.21-fork-000412"));
});

test.skipIf(skip)("an upload that keeps failing ends the run with an error", () => {
  master(SHA);
  ready();
  holds("0.1.21-fork-000400");
  const r = run({ UPLOAD_FAILS: "99", ASTROLABE_LATEST_WAIT: "0" });
  expect(r.code).toBe(1);
  expect(r.out).toContain("upload failed");
  expect(calls().match(/^release upload/gm)).toHaveLength(4);
});

test.skipIf(skip)("a newest build that fails a check is skipped, an older one moves it, and the run still fails", () => {
  master(B, SHA);
  ready(B, 413);
  rel(`browser-${B}`, "herdr-browser-webkit.tar.gz", "tampered\n");
  ready(SHA, 412);
  const r = run();
  expect(r.code).toBe(1);
  expect(r.latest.version).toBe("0.1.21-fork-000412");
});

test.skipIf(skip)("it looks at ASTROLABE_LATEST_SCAN builds, 1 to 99, not at the commits a merge brings", () => {
  master(SHA);
  ready();
  expect(run({ ASTROLABE_LATEST_SCAN: "0" }).code).toBe(1);
  expect(run({ ASTROLABE_LATEST_SCAN: "3" }).code).toBe(0);
  expect(calls()).toContain("/fork-mac-build.yml/runs?event=push&branch=master&status=success&per_page=3 ");
  expect(calls()).not.toContain("/commits?");
});

// ---- FORK(astrolabe): fork-astrolabe.yml joins the gate ----
// The relay now ships inside the app, so its tests gate the feed too. That
// workflow is path-filtered on push: a commit that touches nothing it watches
// has no run and takes the result of the newest earlier push that has one; a run
// whose jobs all skipped concludes "skipped" and passes.

const ASTRO = ".github/workflows/fork-astrolabe.yml";
const astro = (status: string, conclusion: string | null, n = 412) => [...green(n), { path: ASTRO, status, conclusion, run_number: 7 }];

test("app-latest requires fork-astrolabe.yml beside ci, fork-browser and fork-mac-build", () => {
  const script = readFileSync(join(ROOT, "scripts/fork/app-latest"), "utf8");
  const line = script.split("\n").find((l) => l.startsWith("required=("));
  expect(line).toBe("required=(.github/workflows/ci.yml .github/workflows/fork-browser.yml .github/workflows/fork-mac-build.yml .github/workflows/fork-astrolabe.yml)");
});

test("fork-app-latest.yml still moves the feed only on a successful push run, and app-latest still checks the attestation", () => {
  const yml = readFileSync(join(ROOT, ".github/workflows/fork-app-latest.yml"), "utf8");
  expect(yml).toContain("(github.event.workflow_run.event == 'push' && github.event.workflow_run.conclusion == 'success')");
  expect(yml).toContain("workflows: [ci, fork-browser, fork-mac-build, fork-astrolabe]");
  expect(yml).toContain("      attestations: read\n");
  const script = readFileSync(join(ROOT, "scripts/fork/app-latest"), "utf8");
  expect(script).toContain('gh attestation verify "$dir/herdr-browser-webkit.tar.gz" --repo "$built_as"');
  expect(script).toContain('--cert-identity "https://github.com/$built_as/.github/workflows/fork-mac-build.yml@refs/heads/master"');
  expect(script).toContain('--source-ref refs/heads/master --source-digest "$sha" --signer-digest "$sha"');
});

for (const [why, runs] of [
  ["no fork-astrolabe run, and the last one before it passed,", green(412)],
  ["a successful fork-astrolabe run", astro("completed", "success")],
  ["a skipped fork-astrolabe run", astro("completed", "skipped")],
] as const) {
  test.skipIf(skip)(`${why} lets the build move app-latest`, () => {
    master(SHA);
    ready(SHA, 412, { runs: [...runs] });
    const r = run();
    expect(r.code).toBe(0);
    expect(r.latest?.version).toBe("0.1.21-fork-000412");
  });
}

for (const [why, runs, says] of [
  ["a failed fork-astrolabe run", astro("completed", "failure"), "a run of .github/workflows/fork-astrolabe.yml failed"],
  ["a cancelled fork-astrolabe run", astro("completed", "cancelled"), "a run of .github/workflows/fork-astrolabe.yml failed"],
  ["a fork-astrolabe run still going", astro("in_progress", null), ".github/workflows/fork-astrolabe.yml has not finished on master yet"],
] as const) {
  test.skipIf(skip)(`${why} holds the build back`, () => {
    master(SHA);
    ready(SHA, 412, { runs: [...runs] });
    const r = run();
    expect(r.out).toContain(says);
    expect(r.latest).toBeNull();
  });
}

for (const [why, runs, says] of [
  ["failed", [[E, "completed", "failure"], [D, "completed", "success"]], "did not pass at eeeeeeee"],
  ["was cancelled", [[E, "completed", "cancelled"], [D, "completed", "success"]], "did not pass at eeeeeeee"],
  ["is still going", [[E, "in_progress", null], [D, "completed", "success"]], "has not finished on master yet at eeeeeeee"],
  ["does not exist", [], "no run of .github/workflows/fork-astrolabe.yml on master covers"],
] as [string, [string, string, string | null][], string][]) {
  test.skipIf(skip)(`a commit with no fork-astrolabe run is held back when the last one before it ${why}`, () => {
    master(SHA);
    ready();
    relayRuns(...runs);
    contains(SHA, E);
    const r = run();
    expect(r.out).toContain(says);
    expect(r.code).toBe(0);
    expect(r.latest).toBeNull();
  });
}

test.skipIf(skip)("a fork-astrolabe run on a later commit, or one that skipped, says nothing about this one", () => {
  master(SHA);
  ready();
  relayRuns([B, "completed", "failure"], [E, "completed", "skipped"], [D, "completed", "success"]);
  contains(SHA, B, "behind");
  expect(run().latest?.version).toBe("0.1.21-fork-000412");
});

test.skipIf(skip)("a failed lookup of the earlier fork-astrolabe run is an error", () => {
  master(SHA);
  ready();
  rmSync(join(dir, "api", `repos_${REPO.replace("/", "_")}_actions_workflows_fork-astrolabe.yml_runs.json`));
  holds("0.1.21-fork-000100");
  let r = run({ API_DOWN: "1" });
  expect(r.out).toContain("did not answer (relay runs)");
  expect(r.code).toBe(1);
  expect(r.latest.version).toBe("0.1.21-fork-000100");
  relayRuns([E, "completed", "success"]);
  r = run({ API_DOWN: "1" });
  expect(r.out).toContain("did not answer (compare)");
  expect(r.code).toBe(1);
  expect(r.latest.version).toBe("0.1.21-fork-000100");
});

test.skipIf(skip)("skipped still does not count for the other required workflows", () => {
  master(SHA);
  ready(SHA, 412, { runs: [...green(412).slice(0, 2), { path: WFS[2], status: "completed", conclusion: "skipped", run_number: 412 }] });
  const r = run();
  expect(r.out).toContain("fork-mac-build.yml has not succeeded");
  expect(r.latest).toBeNull();
});
