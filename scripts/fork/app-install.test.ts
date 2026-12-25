// FORK(app-install): scripts/fork/app-install refuses a build before it touches
// the installed app. gh, codesign and spctl are stand-ins; the script runs in a
// temporary HOME, beside a stand-in browser-daily that only records its call.
import { afterEach, beforeEach, expect, test } from "bun:test";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";

// macOS's own bash 3.2 where there is one: the script must run under it.
const BASH = existsSync("/bin/bash") ? "/bin/bash" : "bash";
const skip = process.platform === "win32";
const SCRIPT = join(import.meta.dir, "app-install");
const REPO = "cameronsjo/astrolabe", REPO_WAS = "cameronsjo/herdr-app";
const NEW = "a".repeat(40), OLD = "b".repeat(40), RELAY = "c".repeat(40);
const NEW_V = "0.1.21-fork-000420", OLD_V = "0.1.21-fork-000411";
const WF = ".github/workflows/";

let dir = "", home = "", repo = "", fix = "";

function exe(path: string, body: string) {
  writeFileSync(path, "#!/bin/bash\n" + body + "\n");
  chmodSync(path, 0o755);
}

type Run = [path: string, status: string, conclusion: string | null, number: number, sha?: string];
const runsJson = (runs: Run[]) => JSON.stringify({ workflow_runs: runs.map(([path, status, conclusion, run_number, head_sha]) => ({ path, status, conclusion, run_number, head_sha })) });
const green = (n: number): Run[] => [
  [WF + "ci.yml", "completed", "success", 9],
  [WF + "fork-browser.yml", "completed", "success", 9],
  [WF + "fork-mac-build.yml", "completed", "success", n],
  [WF + "fork-astrolabe.yml", "completed", "success", 9],
];

// One build's fixtures: its release, tarball, manifest, CI runs and PR.
function build(sha: string, version: string, over: { inside?: string; url?: string; runs?: Run[]; sum?: string; manifest?: string; pr?: object[] } = {}) {
  const tag = "browser-" + sha, at = join(fix, tag);
  mkdirSync(join(at, "x/Herdr.app/Contents/MacOS"), { recursive: true });
  exe(join(at, "x/Herdr.app/Contents/MacOS/Herdr"), "echo 'herdr-app " + (over.inside ?? version) + "'");
  execFileSync("tar", ["-czf", join(at, "herdr-browser-webkit.tar.gz"), "-C", join(at, "x"), "Herdr.app"]);
  const sum = createHash("sha256").update(readFileSync(join(at, "herdr-browser-webkit.tar.gz"))).digest("hex");
  const url = over.url ?? "https://github.com/" + REPO + "/releases/download/" + tag + "/herdr-browser-webkit.tar.gz";
  const manifest = { version: over.manifest ?? version, targets: { "macos-aarch64": { url, sha256: over.sum ?? sum } } };
  writeFileSync(join(at, "app-latest.json"), JSON.stringify(manifest));
  writeFileSync(join(at, "runs"), runsJson(over.runs ?? green(Number(version.slice(-6)))));
  writeFileSync(join(at, "pulls"), JSON.stringify(over.pr ?? [mergedPr(sha)]));
  return manifest;
}

const mergedPr = (sha: string, over: object = {}) => ({ number: 7, merged_at: "2026-12-23T17:00:00Z", base: { ref: "master" }, merge_commit_sha: sha, ...over });

function releases(...list: [sha: string, version: string, draft?: boolean][]) {
  const assets = [{ name: "herdr-browser-webkit.tar.gz", size: 37000000 }];
  writeFileSync(join(fix, "releases"), JSON.stringify([
    ...list.map(([sha, version, draft]) => ({ tag_name: "browser-" + sha, draft: draft ?? false, published_at: "2026-12-23T18:00:00Z", body: "Build of " + sha + ". " + version + "; for the updater.", assets })),
    { tag_name: "app-latest", draft: false, published_at: "2026-12-23T18:00:00Z", body: "the feed", assets: [] },
  ]));
}

beforeEach(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "app-install-"));
  home = join(dir, "home"); repo = join(dir, "repo"); fix = join(dir, "fix");
  for (const d of [join(home, "bin"), join(home, ".config/astrolabe"), join(home, "Applications/Astrolabe.app/Contents/MacOS"), join(repo, "scripts/fork"), join(fix, "app-latest")]) mkdirSync(d, { recursive: true });
  copyFileSync(SCRIPT, join(repo, "scripts/fork/app-install"));
  exe(join(repo, "scripts/browser-daily"), 'echo "$DRY_RUN|$*" >> "$HOME/daily.log"; [ -d "$3" ] || exit 9; exit "${STUB_DAILY:-0}"');
  exe(join(home, "Applications/Astrolabe.app/Contents/MacOS/Herdr"), "echo 'herdr-app " + OLD_V + "'");
  // The fixtures are GitHub's raw JSON: the script's own --jq filters run over
  // them, as gh would run them, so a filter that lets too much through shows.
  exe(join(home, "bin/gh"), [
    'echo "gh $*" >> "$HOME/gh.log"',
    '[[ " $* " != *" ${STUB_GH_FAIL:-no such call} "* ]] || exit 1',
    'q=.; prev=; for a in "$@"; do [ "$prev" != --jq ] || q=$a; prev=$a; done; out() { jq -rc "$q" "$1"; }',
    'case "$1 $2" in',
    '  "api --paginate") out "$FIX/releases" ;;',
    '  "release download") tag=$3; while [ $# -gt 0 ]; do case $1 in -p) p=$2 ;; -D) d=$2 ;; esac; shift; done; mkdir -p "$d"; cp "$FIX/$tag/$p" "$d/" ;;',
    '  "attestation verify") exit "${STUB_ATTEST:-0}" ;;',
    '  "pr list") out "$FIX/titles" ;;',
    '  "api "*/pulls) sha=${2#*commits/}; out "$FIX/browser-${sha%/pulls}/pulls" ;;',
    '  "api "*actions/runs*) sha=${2#*head_sha=}; out "$FIX/browser-${sha%%&*}/runs" ;;',
    '  "api "*/compare/*) echo "{\\"status\\":\\"${STUB_COMPARE:-ahead}\\"}" | jq -rc "$q" ;;',
    '  "api "*workflows*) if [[ $q == *@tsv* ]]; then out "$FIX/listruns"; else out "$FIX/relayruns"; fi ;;',
    '  *) echo "unexpected: $*" >&2; exit 97 ;;',
    'esac',
  ].join("\n"));
  exe(join(home, "bin/codesign"), 'echo "$*" >> "$HOME/codesign.log"; exit "${STUB_CODESIGN:-0}"');
  exe(join(home, "bin/spctl"), 'case ${STUB_SPCTL:-ok} in ok) printf "%s: accepted\\nsource=Notarized Developer ID\\n" "$5" ;; disabled) printf "%s: accepted\\nsource=Notarized Developer ID\\noverride=security disabled\\n" "$5" ;; other) printf "%s: accepted\\nsource=Unnotarized Developer ID\\n" "$5" ;; *) echo rejected; exit 3 ;; esac');
  const feed = build(NEW, NEW_V);
  build(OLD, OLD_V);
  releases([NEW, NEW_V], [OLD, OLD_V]);
  writeFileSync(join(fix, "app-latest/latest.json"), JSON.stringify(feed));
  updates('{"updates":"off"}');
});

afterEach(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

function updates(text: string | null) {
  const p = join(home, ".config/astrolabe/settings.json");
  if (text === null) rmSync(p, { force: true });
  else writeFileSync(p, text);
}

function run(args: string[], env: Record<string, string> = {}) {
  const r = spawnSync(BASH, [join(repo, "scripts/fork/app-install"), ...args], {
    encoding: "utf8",
    env: { HOME: home, FIX: fix, TMPDIR: dir, TZ: "UTC", PATH: join(home, "bin") + ":" + (process.env.PATH ?? "/usr/bin:/bin"), ...env },
  });
  const log = (n: string) => (existsSync(join(home, n)) ? readFileSync(join(home, n), "utf8") : "");
  return { code: r.status, out: r.stdout ?? "", err: r.stderr ?? "", daily: log("daily.log"), gh: log("gh.log"), codesign: log("codesign.log") };
}

test.skipIf(skip)("with no argument it installs the feed's build, through browser-daily on --signed", () => {
  updates(null);
  const r = run([]);
  expect(r.err).toBe("");
  expect(r.code).toBe(0);
  expect(r.daily).toMatch(/^\|on --signed .*\/Herdr\.app\n$/);
  expect(r.out).toContain("installed " + NEW_V);
  expect(r.codesign).toContain('certificate leaf[subject.OU] = "5H883FMW6H" and identifier "com.artificermade.astrolabe"');
});

const installedApp = () => join(home, "Applications/Astrolabe.app/Contents/MacOS/Herdr");

for (const [installed, dry] of [["0.1.21-fork-000421", ""], ["0.1.22-fork-000001", ""], ["0.1.21-fork-000421", "1"]])
  test.skipIf(skip)("with no argument, a feed older than the installed " + installed + " is refused, DRY_RUN=" + dry, () => {
    exe(installedApp(), "echo 'herdr-app " + installed + "'");
    const r = run([], { DRY_RUN: dry });
    expect(r.err).toContain(NEW_V + ", which is older than the installed " + installed);
    expect(r.err).toContain("scripts/fork/app-install " + NEW_V);
    expect(r.code).toBe(1);
    expect(r.daily).toBe("");
  });

test.skipIf(skip)("naming the feed's build installs it over a newer one", () => {
  exe(installedApp(), "echo 'herdr-app 0.1.21-fork-000421'");
  const r = run([NEW_V]);
  expect(r.err).toBe("");
  expect(r.code).toBe(0);
  expect(r.daily).toContain("on --signed");
});

test.skipIf(skip)("with no argument, the installed build installs again without a word", () => {
  exe(installedApp(), "echo 'herdr-app " + NEW_V + "'");
  const r = run([]);
  expect(r.code).toBe(0);
  expect(r.out).toStartWith("checking browser-" + NEW);
});

// The runbooks put the published build back over an own build this way.
for (const [name, body, says] of [
  ["an own build", "echo 'herdr-app 0.1.21'", "replacing 0.1.21, which is no published build, with " + NEW_V],
  ["an app that does not run", "exit 1", "could not read the installed app's version"],
])
  test.skipIf(skip)("with no argument, " + name + " is replaced, and that is said", () => {
    exe(installedApp(), body);
    const r = run([]);
    expect(r.err).toBe("");
    expect(r.out).toContain(says);
    expect(r.code).toBe(0);
    expect(r.daily).toContain("on --signed");
  });

test.skipIf(skip)("with no argument and no app installed, there is nothing to compare", () => {
  rmSync(join(home, "Applications/Astrolabe.app"), { recursive: true });
  const r = run([]);
  expect(r.code).toBe(0);
  expect(r.out).toStartWith("checking browser-" + NEW);
});

for (const name of ["411", "000411", OLD_V, "browser-" + OLD])
  test.skipIf(skip)("an older build installs with updates off, named as " + name.slice(0, 20), () => {
    const r = run([name]);
    expect(r.err).toBe("");
    expect(r.code).toBe(0);
    expect(r.daily).toContain("on --signed");
    expect(r.out).toContain("To go forward again: Settings → Updates → Automatic");
  });

test.skipIf(skip)("the attestation is pinned to the workflow, master, the commit and hosted runners", () => {
  const line = run(["411"]).gh.split("\n").find((l) => l.startsWith("gh attestation verify")) ?? "";
  for (const pin of ["--repo " + REPO, "--cert-identity https://github.com/" + REPO + "/.github/workflows/fork-mac-build.yml@refs/heads/master", "--cert-oidc-issuer https://token.actions.githubusercontent.com", "--source-ref refs/heads/master", "--source-digest " + OLD, "--signer-digest " + OLD, "--predicate-type https://slsa.dev/provenance/v1", "--deny-self-hosted-runners"])
    expect(line).toContain(pin);
});

// The repo was renamed: a build from before names the old one, for good.
test.skipIf(skip)("a build made under the repo's old name installs, its attestation pinned to that name", () => {
  const was = (sha: string) => ({ url: "https://github.com/" + REPO_WAS + "/releases/download/browser-" + sha + "/herdr-browser-webkit.tar.gz" });
  build(OLD, OLD_V, was(OLD));
  writeFileSync(join(fix, "app-latest/latest.json"), JSON.stringify(build(NEW, NEW_V, was(NEW))));
  for (const args of [["411"], []]) {
    const r = run(args);
    expect(r.err).toBe("");
    expect(r.code).toBe(0);
    const line = r.gh.split("\n").filter((l) => l.startsWith("gh attestation verify")).at(-1) ?? "";
    expect(line).toContain("--repo " + REPO_WAS + " ");
    expect(line).toContain("--cert-identity https://github.com/" + REPO_WAS + "/.github/workflows/fork-mac-build.yml@refs/heads/master");
  }
});

test.skipIf(skip)("DRY_RUN=1 makes every check and only prints browser-daily's steps", () => {
  const r = run(["411"], { DRY_RUN: "1" });
  expect(r.code).toBe(0);
  expect(r.daily).toStartWith("1|on --signed");
  expect(r.out).toContain("nothing changes");
  expect(run(["411"], { DRY_RUN: "1", STUB_ATTEST: "1" }).code).toBe(1);
});

for (const bad of ["", "1234567", "41 1", "411;id", "../411", "browser-abc", "browser-" + "A".repeat(40), "v0.1.21", "0.1.21", "--force", "app-latest"])
  test.skipIf(skip)("a malformed build is a usage error before any call: " + JSON.stringify(bad), () => {
    const r = run([bad]);
    expect(r.code).toBe(2);
    expect(r.gh).toBe("");
    expect(r.daily).toBe("");
  });

const relayRun = (status: string, conclusion: string | null) => runsJson([[WF + "fork-astrolabe.yml", status, conclusion, 5, RELAY]]);

// Each case breaks one check. browser-daily is never called, and the reason is named.
const refusals: [name: string, why: string, setup: () => void, env?: Record<string, string>][] = [
  ["a build that is not kept", "no kept build matches 411", () => releases([NEW, NEW_V])],
  ["two builds with one number", "more than one build matches 411", () => releases([NEW, NEW_V], [OLD, OLD_V], [RELAY, OLD_V])],
  ["a commit that is no PR merge", "not the merge commit", () => build(OLD, OLD_V, { pr: [] })],
  ["a commit inside a PR, not its merge commit", "not the merge commit", () => build(OLD, OLD_V, { pr: [mergedPr(NEW)] })],
  ["a PR closed without merging", "not the merge commit", () => build(OLD, OLD_V, { pr: [mergedPr(OLD, { merged_at: null })] })],
  ["a PR merged into another branch", "not the merge commit", () => build(OLD, OLD_V, { pr: [mergedPr(OLD, { base: { ref: "dev" } })] })],
  ["a draft release", "no kept build matches 411", () => releases([NEW, NEW_V], [OLD, OLD_V, true])],
  ["a skipped ci run", "ci.yml has not succeeded", () => build(OLD, OLD_V, { runs: [[WF + "ci.yml", "completed", "skipped", 9], ...green(411).slice(1)] })],
  ["a relay run on a commit this build does not contain", "covers the relay this build ships", () => { build(OLD, OLD_V, { runs: green(411).slice(0, 3) }); writeFileSync(join(fix, "relayruns"), relayRun("completed", "success")); }, { STUB_COMPARE: "diverged" }],
  ["an earlier relay run still going", "CI has not finished", () => { build(OLD, OLD_V, { runs: green(411).slice(0, 3) }); writeFileSync(join(fix, "relayruns"), relayRun("in_progress", null)); }],
  ["a failed CI run beside a passed one", "a run of .github/workflows/ci.yml failed", () => build(OLD, OLD_V, { runs: [...green(411), [WF + "ci.yml", "completed", "failure", 10]] })],
  ["a cancelled browser run", "a run of .github/workflows/fork-browser.yml failed", () => build(OLD, OLD_V, { runs: [...green(411).filter((r) => !r[0].endsWith("browser.yml")), [WF + "fork-browser.yml", "completed", "cancelled", 9]] })],
  ["a CI run that never started", "ci.yml has not succeeded", () => build(OLD, OLD_V, { runs: [[WF + "ci.yml", "completed", "startup_failure", 9], ...green(411).slice(1)] })],
  ["a relay run that never started, though an earlier one passed", "fork-astrolabe.yml has not succeeded", () => { build(OLD, OLD_V, { runs: [...green(411).slice(0, 3), [WF + "fork-astrolabe.yml", "completed", "startup_failure", 9]] }); writeFileSync(join(fix, "relayruns"), relayRun("completed", "success")); }],
  ["CI still running", "CI has not finished", () => build(OLD, OLD_V, { runs: [[WF + "ci.yml", "in_progress", null, 9], ...green(411).slice(1)] })],
  ["a missing CI run", "fork-browser.yml has not succeeded", () => build(OLD, OLD_V, { runs: green(411).filter((r) => !r[0].endsWith("browser.yml")) })],
  ["an earlier relay run that failed", "whose relay this build ships (failure)", () => { build(OLD, OLD_V, { runs: green(411).slice(0, 3) }); writeFileSync(join(fix, "relayruns"), relayRun("completed", "failure")); }],
  ["no relay run at all", "covers the relay this build ships", () => { build(OLD, OLD_V, { runs: green(411).slice(0, 3) }); writeFileSync(join(fix, "relayruns"), runsJson([])); }],
  ["a manifest from another run", "but build 412 made it", () => build(OLD, OLD_V, { runs: green(412) })],
  ["a manifest with another version", "not build 411", () => build(OLD, OLD_V, { manifest: "0.1.21-fork-000410", runs: green(410) })],
  ["a tag holding another build's file", "points at another file", () => build(OLD, OLD_V, { url: "https://github.com/" + REPO + "/releases/download/browser-" + NEW + "/herdr-browser-webkit.tar.gz" })],
  ["a manifest naming a third repo", "points at another file", () => build(OLD, OLD_V, { url: "https://github.com/someone/astrolabe/releases/download/browser-" + OLD + "/herdr-browser-webkit.tar.gz" })],
  ["a changed tarball", "does not match its manifest's sha256", () => build(OLD, OLD_V, { sum: "0".repeat(64) })],
  ["no attestation", "no attestation says", () => {}, { STUB_ATTEST: "1" }],
  ["another signature", "not signed by the fork's Developer ID", () => {}, { STUB_CODESIGN: "3" }],
  ["a refused notarization", "notarization check refused it", () => {}, { STUB_SPCTL: "no" }],
  ["a signature with no notarization", "not accepted as a notarized", () => {}, { STUB_SPCTL: "other" }],
  ["Gatekeeper switched off", "not accepted as a notarized", () => {}, { STUB_SPCTL: "disabled" }],
  ["another version inside", "the app inside is 'herdr-app 0.1.21-fork-000410'", () => build(OLD, OLD_V, { inside: "0.1.21-fork-000410" })],
  ["updates on", "updates are not off", () => updates('{"updates":"auto"}')],
  ["updates only announced", "updates are not off", () => updates('{"updates":"notify"}')],
  ["updates not set", "updates are not off", () => updates("{}")],
  ["no settings file", "updates are not off", () => updates(null)],
  ["a settings file that does not parse", "updates are not off", () => updates('{"updates":"off",}')],
  ["a settings file with a byte-order mark", "updates are not off", () => updates(String.fromCharCode(0xfeff) + '{"updates":"off"}')],
  ["a settings file with NaN", "updates are not off", () => updates('{"zoom":NaN,"updates":"off"}')],
  ["an empty settings file", "updates are not off", () => updates("")],
  ["a PR read that fails", "GitHub did not answer (pull requests)", () => {}, { STUB_GH_FAIL: "repos/" + REPO + "/commits/" + OLD + "/pulls" }],
  ["a feed that can't be read", "GitHub did not answer (the updater's feed)", () => rmSync(join(fix, "app-latest/latest.json"))],
];
for (const [name, why, setup, env] of refusals)
  test.skipIf(skip)("refused, with the installed app left alone: " + name, () => {
    setup();
    const r = run(["411"], env);
    expect(r.err).toContain(why);
    expect(r.code).toBe(1);
    expect(r.daily).toBe("");
  });

test.skipIf(skip)("a relay left alone by the commit counts when its last run passed", () => {
  build(OLD, OLD_V, { runs: green(411).slice(0, 3) });
  writeFileSync(join(fix, "relayruns"), relayRun("completed", "success"));
  expect(run(["411"]).code).toBe(0);
});

test.skipIf(skip)("with no argument, a build whose manifest is not the feed's version is refused", () => {
  build(NEW, NEW_V, { manifest: "0.1.21-fork-000421", runs: green(421) });
  const r = run([]);
  expect(r.err).toContain("not the feed's " + NEW_V);
  expect(r.code).toBe(1);
  expect(r.daily).toBe("");
});

test.skipIf(skip)("with no argument, a feed build that is gone is named plainly", () => {
  releases([OLD, OLD_V]);
  expect(run([]).err).toContain("no kept build matches the build the updater offers; see");
});

test.skipIf(skip)("a browser-daily that fails is a failure", () => {
  const r = run(["411"], { STUB_DAILY: "1" });
  expect(r.code).toBe(1);
  expect(r.out).not.toContain("installed " + OLD_V);
});

test.skipIf(skip)("--list marks the installed, latest and rejected builds, and escapes titles", () => {
  const runs = (sha: string, bad?: string): Run[] => ["ci.yml", "fork-browser.yml", "fork-mac-build.yml"].map((w) => [WF + w, "completed", w === bad ? "failure" : "success", 9, sha]);
  writeFileSync(join(fix, "listruns"), runsJson([...runs(NEW, "ci.yml"), ...runs(OLD)]));
  const esc = String.fromCharCode(27), bel = String.fromCharCode(7), bidi = String.fromCharCode(0x202e);
  writeFileSync(join(fix, "titles"), JSON.stringify([{ mergeCommit: { oid: OLD }, title: "bad " + esc + "]52;c;eA==" + bel + " " + bidi + "title" }]));
  const r = run(["--list"]);
  expect(r.err).toBe("");
  const [first, second] = r.out.split("\n");
  expect(first).toContain("420");
  expect(first).toContain("[latest, CI failed]");
  expect(second).toContain(["411  Wed Dec 23 18:00  bad ", "x1b]52;c;eA==", "x07 ", "u202etitle  [installed]"].join("\\"));
  expect(r.daily).toBe("");
});

test.skipIf(skip)("the CI rule names the same workflows as app-latest", () => {
  const rule = (p: string) => readFileSync(p, "utf8").split("\n").filter((l) => l.startsWith("required=(") || l.startsWith("may_skip="));
  expect(rule(SCRIPT)).toHaveLength(2);
  expect(rule(SCRIPT)).toEqual(rule(join(import.meta.dir, "app-latest")));
});
