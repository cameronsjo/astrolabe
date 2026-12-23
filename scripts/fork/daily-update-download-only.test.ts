// FORK(browser): tests for scripts/fork/daily-update's download-only mode (a Mac
// with no checkout), run against stand-ins in a temporary HOME. The gh stand-in
// answers `attestation verify` only when every pin the script must pass is
// there with its exact value, and only for a file whose sha256 a fixture marks
// as attested for that commit, so dropping a pin or flipping a byte fails here.
// codesign, spctl and xcrun stand in for the signature checks (STUB_SIGN), and
// ditto for zip and copy. Nothing here touches the network or the real agent.
// On macOS the script runs under /bin/bash (3.2), as launchd runs it.
import { test, expect, beforeAll, afterAll, beforeEach, afterEach } from "bun:test";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, rmSync, chmodSync, copyFileSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";

const SCRIPT = join(import.meta.dir, "daily-update");
const BASH = existsSync("/bin/bash") ? "/bin/bash" : "bash";
const skip = process.platform === "win32";
const REPO = "cameronsjo/herdr-app";
const SHA = "a".repeat(40);
const OLD = "b".repeat(40);
const TAG = `browser-${SHA}`;

let dir = "", home = "", state = "", self = "", fixtures = "", daily = "";

const sha256 = (p: string) => createHash("sha256").update(readFileSync(p)).digest("hex");

function stub(name: string, body: string) {
  const p = join(home, ".cargo/bin", name);
  writeFileSync(p, `#!/bin/bash\n${body}\n`);
  chmodSync(p, 0o755);
}

// What GitHub's compare/<base>...<head> answers for one pair.
function compare(base: string, head: string, status: string, ahead: number, behind: number) {
  mkdirSync(join(fixtures, "compare"), { recursive: true });
  writeFileSync(join(fixtures, "compare", `${base}...${head}`), JSON.stringify({ status, ahead_by: ahead, behind_by: behind }));
}

// master's first-parent history, newest first: master's head is shas[0], and
// each commit's parents[0] is the next one. Without it master's head is SHA.
// A commit not named has no answer (404).
function firstParents(...shas: string[]) {
  mkdirSync(join(fixtures, "commits"), { recursive: true });
  writeFileSync(join(fixtures, "master"), shas[0]);
  shas.forEach((s, i) => writeFileSync(join(fixtures, "commits", s), JSON.stringify({ sha: s, parents: i + 1 < shas.length ? [{ sha: shas[i + 1] }] : [] })));
}
const merge = (i: number) => i.toString(16).padStart(40, "c");

// Marks a fixture file as attested by fork-mac-build.yml at commit <sha>. Keyed
// by digest, as gh looks attestations up; the statement names the subject <name>.
function attest(name: string, sha = SHA) {
  writeFileSync(join(fixtures, "attested", sha256(join(fixtures, "assets", name))), `${name} ${sha}\n`);
}

// The app zip is built once per file and copied into each test's fixtures:
// tests mutate their copy (a flipped byte, a swapped asset), never this one.
// Rebuilding it in every beforeEach flaked on the macOS CI leg (#90).
let zipDir = "", builtZip = "";

beforeAll(() => {
  if (skip) return;
  zipDir = mkdtempSync(join(tmpdir(), "daily-update-dl-zip-"));
  const app = join(zipDir, "build/Herdr Dev.app/Contents/MacOS");
  mkdirSync(app, { recursive: true });
  writeFileSync(join(app, "herdr"), "#!/bin/sh\n");
  builtZip = join(zipDir, "herdr-browser-webkit.zip");
  const args = ["-qr", builtZip, "Herdr Dev.app"];
  const r = spawnSync("zip", args, { cwd: join(zipDir, "build"), encoding: "utf8", timeout: 60_000 });
  if (r.status !== 0) {
    const why = r.error ? String(r.error) : r.signal ? `killed by ${r.signal}` : `exit ${r.status}`;
    throw new Error(`zip ${args.join(" ")} failed (${why}): ${(r.stderr ?? "").trim()}`);
  }
});

afterAll(() => {
  if (zipDir) rmSync(zipDir, { recursive: true, force: true });
});

beforeEach(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "daily-update-dl-test-"));
  home = join(dir, "home");
  state = join(home, ".local/share/herdr-fork");
  self = join(state, "daily-update");
  fixtures = join(dir, "fixtures");
  daily = join(home, "Applications/Astrolabe.app");
  for (const d of [join(home, ".cargo/bin"), join(home, "Library/Logs"), state, join(fixtures, "assets"), join(fixtures, "attested")]) mkdirSync(d, { recursive: true });
  copyFileSync(SCRIPT, self);
  chmodSync(self, 0o755);
  writeFileSync(join(state, "mode"), "download-only\n");

  // Release assets: an app zip and a newer daily-update, both attested at SHA.
  copyFileSync(builtZip, join(fixtures, "assets/herdr-browser-webkit.zip"));
  writeFileSync(join(fixtures, "assets/daily-update"), readFileSync(SCRIPT, "utf8") + "\n# release version\n");
  attest("herdr-browser-webkit.zip");
  attest("daily-update");

  const pins = [
    `--repo ${REPO}`,
    `--cert-identity https://github.com/${REPO}/.github/workflows/fork-mac-build.yml@refs/heads/master`,
    "--cert-oidc-issuer https://token.actions.githubusercontent.com",
    "--source-ref refs/heads/master",
    "--predicate-type https://slsa.dev/provenance/v1",
    "--deny-self-hosted-runners",
    "--format json",
  ];
  stub("gh", `
F=${JSON.stringify(fixtures)}
echo "gh $*" >> "$HOME/gh.log"
# An empty or default config dir means gh could fall back to its own login.
case "$GH_CONFIG_DIR" in ""|"$HOME/.config/gh") echo "gh stub: GH_CONFIG_DIR is '$GH_CONFIG_DIR'" >&2; exit 9 ;; esac
[ -n "$GH_TOKEN" ] || { echo "gh stub: no GH_TOKEN" >&2; exit 9; }
jqx=''; prev=''; for a in "$@"; do [ "$prev" = --jq ] && jqx=$a; prev=$a; done
answer() { if [ -n "$jqx" ]; then jq -r "$jqx" <<<"$1"; else echo "$1"; fi; }
fail_http() { echo "gh: $1 (HTTP $2)" >&2; exit 1; }
case "$1 $2" in
  "release list")
    case "\${STUB_LIST_HTTP:-}" in
      401) echo "HTTP 401: Bad credentials (https://api.github.com/graphql)" >&2; exit 1 ;;
      403) echo "HTTP 403: Resource not accessible by personal access token (https://api.github.com/graphql)" >&2; exit 1 ;;
      403rl) echo "HTTP 403: API rate limit exceeded for user ID 1. (https://api.github.com/graphql)" >&2; exit 1 ;;
      403long) echo 'gh: Resource not accessible by personal access token. This fine-grained token lacks a permission the endpoint needs; see https://docs.github.com/rest/overview/permissions-required-for-fine-grained-personal-access-tokens for which one, then regenerate it (HTTP 403)' >&2; exit 1 ;;
    esac
    def='[{"tagName":"${TAG}"}]'; answer "\${STUB_RELEASES:-$def}"; exit 0 ;;
  "release download")
    shift 2; tag=$1; shift; dest='' pat=''
    while [ $# -gt 0 ]; do case $1 in -p) pat=$2; shift 2 ;; -D) dest=$2; shift 2 ;; *) shift ;; esac; done
    [ -f "$F/assets/$pat" ] || exit 1
    cp "$F/assets/$pat" "$dest/$pat"; exit 0 ;;
  "release view")
    # The asset names, as --jq '.assets[].name' gives them; STUB_VIEW_FAIL: no answer.
    [ -z "\${STUB_VIEW_FAIL:-}" ] || exit 1
    case " $* " in *" --json assets "*) ls "$F/assets"; exit 0 ;; esac
    echo false; exit 0 ;;
  "attestation verify")
    file=$3 args=" $* " src='' signer='' jqx=''
    for pin in ${pins.map((p) => JSON.stringify(p)).join(" ")}; do
      case "$args" in *" $pin "*) ;; *) echo "gh stub: missing pin: $pin" >> "$HOME/gh.log"; exit 1 ;; esac
    done
    while [ $# -gt 0 ]; do case $1 in --source-digest) src=$2; shift 2 ;; --signer-digest) signer=$2; shift 2 ;; --jq) jqx=$2; shift 2 ;; *) shift ;; esac; done
    [ -z "\${STUB_ATTEST_403:-}" ] || { echo "HTTP 403: Resource not accessible by personal access token" >&2; exit 1; }
    got=$(shasum -a 256 "$file" | cut -d' ' -f1)
    rec="$F/attested/$got"
    [ -f "$rec" ] || { echo "Error: no attestations found for subject" >&2; exit 1; }
    read -r subj_name want_sha < "$rec"
    [ "$src" = "$want_sha" ] && [ "$signer" = "$want_sha" ] || exit 1
    json='[{"verificationResult":{"statement":{"subject":[{"name":"'"$subj_name"'","digest":{"sha256":"'"$got"'"}}]}}}]'
    answer "$json"; exit 0 ;;
esac
case "$*" in
  *"/git/ref/tags/browser-"*)
    case "\${STUB_TAG_HTTP:-}" in 404) fail_http "Not Found" 404 ;; 5*) fail_http "Server Error" "$STUB_TAG_HTTP" ;; esac
    read -r t s <<<"\${STUB_TAG_POINTS:-commit ${SHA}}"
    answer '{"object":{"type":"'"$t"'","sha":"'"$s"'"}}' ;;
  *"/compare/"*)
    [ "\${STUB_COMPARE_HTTP:-}" != 403long ] || { echo 'gh: Resource not accessible by personal access token. This fine-grained token lacks a permission the endpoint needs; see https://docs.github.com/rest/overview/permissions-required-for-fine-grained-personal-access-tokens for which one, then regenerate it (HTTP 403)' >&2; exit 1; }
    [ -z "\${STUB_COMPARE_HTTP:-}" ] || fail_http "Server Error" "$STUB_COMPARE_HTTP"
    path=$2; pair=\${path##*/compare/}
    if [ -f "$F/compare/$pair" ]; then
      body=$(cat "$F/compare/$pair")
      case $body in "HTTP "*) fail_http "Server Error" "\${body#HTTP }" ;; esac
      answer "$body"
    else case $pair in *...master) answer '{"status":"identical","ahead_by":0,"behind_by":0}' ;; *) answer '{"status":"ahead","ahead_by":1,"behind_by":0}' ;; esac; fi ;;
  *"/git/ref/heads/master"*)
    [ -z "\${STUB_HISTORY_HTTP:-}" ] || fail_http "Server Error" "$STUB_HISTORY_HTTP"
    head=${SHA}; [ -f "$F/master" ] && head=$(cat "$F/master")
    answer '{"object":{"type":"commit","sha":"'"$head"'"}}' ;;
  *"/git/commits/"*)
    case "\${STUB_COMMITS_HTTP:-}" in
      401) echo "HTTP 401: Bad credentials (https://api.github.com/repos/x/git/commits/y)" >&2; exit 1 ;;
      5*) fail_http "Server Error" "$STUB_COMMITS_HTTP" ;;
    esac
    path=$2; c=\${path##*/git/commits/}
    [ -f "$F/commits/$c" ] || fail_http "Not Found" 404
    answer "$(cat "$F/commits/$c")" ;;
  *"/commits/"*"/pulls"*) echo 57 ;;
  # STUB_RELAY_RUNS: fork-astrolabe.yml's push runs, "<head_sha> <conclusion>", newest first.
  *"workflows/fork-astrolabe.yml/runs"*) [ -z "\${STUB_RELAY_RUNS_FAIL:-}" ] || fail_http "Server Error" 502
    printf '%b\\n' "\${STUB_RELAY_RUNS-${OLD} success}" ;;
  *"actions/runs?head_sha="*) printf '%b\\n' "\${STUB_RUNS:-.github/workflows/ci.yml success\\n.github/workflows/fork-browser.yml success}" ;;
  *) echo "gh stub: unexpected: $*" >&2; exit 3 ;;
esac`);
  // STUB_RELAUNCH: something starts Astrolabe again while the new app is copied in.
  stub("ditto", `
if [ "$1" = -x ]; then mkdir -p "$4" && cd "$4" && unzip -q "$3"; else [ -z "\${STUB_RELAUNCH:-}" ] || rm -f "$HOME/quit"; cp -R "$1" "$2"; fi`);
  stub("codesign", `
echo "codesign $*" >> "$HOME/codesign.log"
case " $* " in *" --sign "*) exit 0 ;; esac
case "\${STUB_SIGN:-devid}" in devid|unnotarized|stapler-*|spctl-*) exit 0 ;; *) exit 1 ;; esac`);
  // spctl -a -t exec -vv <app>: the app is $5. spctl-label-only names the
  // notarized source but rejects the app, so only the label matches.
  stub("spctl", `
case "\${STUB_SIGN:-devid}" in
  devid|stapler-*) printf '%s: accepted\\nsource=Notarized Developer ID\\n' "$5" ;;
  spctl-label-only) printf '%s: rejected\\nsource=Notarized Developer ID\\n' "$5"; exit 3 ;;
  # One condition fails at a time, so each of genuine_devid's three is pinned.
  spctl-exit0-rejected) printf '%s: rejected\\nsource=Notarized Developer ID\\n' "$5" ;;
  spctl-exit3-accepted) printf '%s: accepted\\nsource=Notarized Developer ID\\n' "$5"; exit 3 ;;
  spctl-other-source) printf '%s: accepted\\nsource=Unnotarized Developer ID\\n' "$5" ;;
  *) echo rejected; exit 3 ;;
esac`);
  // xcrun stapler validate <app>. stapler-offline is the failure herdr-app#84
  // saw on a network that blocks Apple's CloudKit.
  stub("xcrun", `
case "\${STUB_SIGN:-devid}" in
  devid|spctl-*) exit 0 ;;
  stapler-other-68) printf 'Processing: %s\\nsome other stapler failure\\n' "$3"; exit 68 ;;
  stapler-cloudkit-exit1) printf 'Processing: %s\\nCloudKit'"'"'s response is inconsistent with expections\\n' "$3"; exit 1 ;;
  stapler-offline) printf 'Processing: %s\\nCloudKit'"'"'s response is inconsistent with expections\\nThe validate action failed! Error 68.\\n' "$3"; exit 68 ;;
  stapler-invalid) printf 'Processing: %s\\n%s does not have a ticket stapled to it.\\n' "$3" "$3"; exit 1 ;;
  *) exit 1 ;;
esac`);
  stub("xattr", `exit 0`);
  // Running while STUB_RUNNING is set, until osascript asks it to quit.
  stub("lsof", `[ -n "\${STUB_RUNNING:-}" ] && [ ! -e "$HOME/quit" ] && echo 4242 || exit 1`);
  stub("security", `
echo "security $*" >> "$HOME/security.log"
case "$1" in
  find-generic-password) [ -n "\${STUB_KEYCHAIN:-}" ] || exit 44; case " $* " in *" -w "*) echo "$STUB_KEYCHAIN" ;; esac ;;
  *) exit 0 ;;
esac`);
  stub("launchctl", `echo "launchctl $*" >> "$HOME/launchctl.log"\n[ "$1" != print ] || [ -z "\${STUB_NOT_LOADED:-}" ]`);
  stub("plutil", `exit 0`);
  // mv: real, except moving the new app in when STUB_MV_FAIL is set.
  const realMv = existsSync("/bin/mv") ? "/bin/mv" : "/usr/bin/mv";
  stub("mv", `case "$1" in *".app.next") [ -n "\${STUB_MV_FAIL:-}" ] && { echo "mv: stub failure" >&2; exit 1; } ;; esac
case " $* " in *"/$\{STUB_RELAY_MV_FAIL:-none}.next "*) echo "mv: stub failure" >&2; exit 1 ;; esac
exec ${realMv} "$@"`);
  // A quit request makes the app stop running, unless STUB_NO_QUIT is set.
  // A quit that waits for the app's reply (no `ignoring application
  // responses`) blocks for 20 s, as AppleScript does behind a dialog.
  stub("osascript", `echo "$*" >> "$HOME/notified.log"
case " $* " in *" to quit "*)
  case " $* " in *"ignoring application responses"*) ;; *) sleep 20 ;; esac
  [ -n "\${STUB_NO_QUIT:-}" ] || touch "$HOME/quit" ;;
esac`);
  // STUB_OPEN_STARTS_RELAY: opening the app starts the relay, as the real app does.
  stub("open", `echo "open $*" >> "$HOME/open.log"; [ -z "\${STUB_OPEN_STARTS_RELAY:-}" ] || touch "$HOME/relay-up"; echo "token=\${GH_TOKEN:+set} config=\${GH_CONFIG_DIR:-} host=\${GH_HOST:-}" >> "$HOME/open.env"`);
  // FORK(astrolabe): the relay runs while STUB_RELAY_RUNNING is set; file
  // calls every program an arm64 Mach-O unless STUB_FILE says otherwise.
  stub("pgrep", `{ [ -n "\${STUB_RELAY_RUNNING:-}" ] || [ -e "$HOME/relay-up" ]; } && echo 777 && exit 0; exit 1`);
  stub("file", `echo "\${STUB_FILE:-Mach-O 64-bit executable arm64}"`);
});

afterEach(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

function run(args: string[], env: Record<string, string> = {}) {
  const r = spawnSync(BASH, [self, ...args], { encoding: "utf8", env: { HOME: home, PATH: process.env.PATH ?? "/usr/bin:/bin", GH_TOKEN: "test-token", ...env } });
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? "") };
}
const read = (p: string) => (existsSync(p) ? readFileSync(p, "utf8") : "");
const notified = () => read(join(home, "notified.log"));

test.skipIf(skip)("a verified, notarized release installs as is and stages its newer script", () => {
  const before = readFileSync(self);
  const r = run(["check"]);
  expect(r.code).toBe(0);
  expect(r.out).toContain("(Developer ID signed)");
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(existsSync(join(daily, "Contents/MacOS/herdr"))).toBe(true);
  // Never re-signed, and the running script is untouched until `adopt`.
  expect(read(join(home, "codesign.log"))).not.toContain("--sign");
  expect(readFileSync(self).equals(before)).toBe(true);
  expect(read(join(state, "staged/sha")).trim()).toBe(SHA);
  expect(notified()).toContain(`adopt ${SHA}`);
  expect(notified()).not.toContain("check failed");
});

test.skipIf(skip)("a flipped byte in the app zip is refused and nothing is installed", () => {
  const zip = join(fixtures, "assets/herdr-browser-webkit.zip");
  const b = readFileSync(zip); b[b.length - 1] ^= 1; writeFileSync(zip, b);
  const r = run(["check"]);
  expect(r.out).toContain("did not verify");
  expect(existsSync(daily)).toBe(false);
  expect(existsSync(join(state, "installed"))).toBe(false);
  expect(notified()).toContain("was not installed");
});

test.skipIf(skip)("attested bytes under another asset's name are refused (subject name)", () => {
  // The release's script, attested as daily-update, uploaded as the app zip.
  copyFileSync(join(fixtures, "assets/daily-update"), join(fixtures, "assets/herdr-browser-webkit.zip"));
  const r = run(["check"]);
  expect(r.out).toContain("herdr-browser-webkit.zip did not verify");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a flipped byte in the script asset is refused and nothing is staged", () => {
  const s = join(fixtures, "assets/daily-update");
  writeFileSync(s, readFileSync(s, "utf8") + "x");
  const r = run(["check"]);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(r.out).toContain("its daily-update did not verify");
  expect(existsSync(join(state, "staged"))).toBe(false);
});

test.skipIf(skip)("a release that is not ahead of the installed commit is refused (downgrade floor)", () => {
  writeFileSync(join(state, "installed"), OLD + "\n");
  compare(OLD, SHA, "behind", 0, 2);
  const r = run(["check"]);
  expect(r.out).toContain("is not ahead of the installed");
  expect(read(join(state, "installed")).trim()).toBe(OLD);
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a release whose commit is not an ancestor of master is never chosen", () => {
  compare(SHA, "master", "diverged", 2, 1);
  const r = run(["check"]);
  expect(r.out).toContain("no browser-<sha> release on master yet");
  expect(existsSync(daily)).toBe(false);
});

// I4: a re-run of an old commit publishes later and is listed first.
const RERUN = JSON.stringify([{ tagName: `browser-${OLD}` }, { tagName: TAG }]);

test.skipIf(skip)("a re-run of an old commit does not win a first install", () => {
  compare(OLD, "master", "ahead", 3, 0);
  const r = run(["check"], { STUB_RELEASES: RERUN });
  expect(r.code).toBe(0);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("a re-run of an old commit does not stall an installed Mac", () => {
  writeFileSync(join(state, "installed"), SHA + "\n");
  compare(OLD, "master", "ahead", 3, 0);
  const r = run(["check"], { STUB_RELEASES: RERUN });
  expect(r.out).toContain(`browser-${SHA.slice(0, 8)} already installed`);
  expect(r.out).not.toContain("refused");
  expect(notified()).not.toContain("was not installed");
});

test.skipIf(skip)("a first install refuses a release more than 5 merges behind master", () => {
  compare(SHA, "master", "ahead", 6, 0);
  firstParents(merge(1), merge(2), merge(3), merge(4), merge(5), merge(6), SHA);
  const r = run(["check"]);
  expect(r.out).toContain("is 6 merges behind master, more than 5");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a first install refuses a release past the walk's bound, without walking further", () => {
  compare(SHA, "master", "ahead", 80, 0);
  firstParents(...Array.from({ length: 9 }, (_, i) => merge(i + 1)), SHA);
  const r = run(["check"]);
  expect(r.out).toContain("is more than 5 merges behind master (80 commits)");
  // Six commit reads: merge(1)..merge(6); merge(7) is compared, never read.
  expect(read(join(home, "gh.log")).match(/git\/commits\//g)?.length).toBe(6);
  expect(read(join(home, "gh.log"))).not.toContain(`git/commits/${merge(7)}`);
  expect(existsSync(daily)).toBe(false);
});

// herdr-app#67: one upstream sync merge brings dozens of commits; it is one step.
test.skipIf(skip)("a first install takes a release one sync merge behind master, however many commits it brought", () => {
  compare(SHA, "master", "ahead", 39, 0);
  firstParents(merge(1), SHA);
  const r = run(["check"]);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("a first install takes a release exactly 5 merges behind master", () => {
  compare(SHA, "master", "ahead", 40, 0);
  firstParents(merge(1), merge(2), merge(3), merge(4), merge(5), SHA);
  const r = run(["check"]);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

// The case the walk exists for: an ancestor of master merged in through a
// second parent is on no first-parent step, however few commits it is behind.
test.skipIf(skip)("a first install refuses an ancestor of master that is not on its first-parent chain", () => {
  compare(SHA, "master", "ahead", 39, 0);
  firstParents(merge(1), merge(2));
  const r = run(["check"]);
  expect(r.out).toContain("is more than 5 merges behind master (39 commits)");
  expect(read(join(state, "installed"))).toBe("");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a 401 during the first-parent walk is a setup error", () => {
  compare(SHA, "master", "ahead", 39, 0);
  firstParents(merge(1), SHA);
  const r = run(["check"], { STUB_COMMITS_HTTP: "401" });
  expect(r.code).toBe(2);
  expect(r.out).toContain("setup error: GitHub refused the token (HTTP 401: Bad credentials");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a commit read the API does not answer mid-walk is retried, not refused", () => {
  compare(SHA, "master", "ahead", 39, 0);
  firstParents(merge(1), SHA);
  const r = run(["check"], { STUB_COMMITS_HTTP: "503" });
  expect(r.out).toContain("the next check tries again");
  expect(r.out).not.toContain("refused");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a first-parent walk the API does not answer is retried, not refused", () => {
  compare(SHA, "master", "ahead", 39, 0);
  const r = run(["check"], { STUB_HISTORY_HTTP: "502" });
  expect(r.out).toContain("the next check tries again");
  expect(r.out).not.toContain("refused");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a first install takes a release 5 commits behind master", () => {
  compare(SHA, "master", "ahead", 5, 0);
  const r = run(["check"]);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

// N3: no answer from the API is a retry, not a refusal.
test.skipIf(skip)("a tag lookup the API does not answer is retried, not refused", () => {
  const r = run(["check"], { STUB_TAG_HTTP: "502" });
  expect(r.out).toContain("the next check tries again");
  expect(r.out).not.toContain("refused");
  expect(notified()).toBe("");
});

test.skipIf(skip)("a tag that does not exist is refused", () => {
  const r = run(["check"], { STUB_TAG_HTTP: "404" });
  expect(r.out).toContain("refused: tag");
});

test.skipIf(skip)("a compare the API does not answer is retried, not refused", () => {
  const r = run(["check"], { STUB_COMPARE_HTTP: "500" });
  expect(r.out).toContain("the next check tries again");
  expect(r.out).not.toContain("refused");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a floor compare the API does not answer is retried, not refused", () => {
  writeFileSync(join(state, "installed"), OLD + "\n");
  mkdirSync(join(fixtures, "compare"), { recursive: true });
  writeFileSync(join(fixtures, "compare", `${OLD}...${SHA}`), "HTTP 503");
  const r = run(["check"]);
  expect(r.out).toContain("(compare: gh: Server Error (HTTP 503)");
  expect(r.out).toContain("the next check tries again");
  expect(r.out).not.toContain("refused");
  expect(read(join(state, "installed")).trim()).toBe(OLD);
});

// I5: gh's own error stays in the log.
test.skipIf(skip)("a failed attestation check logs gh's error (a 403 is not a forgery)", () => {
  const r = run(["check"], { STUB_ATTEST_403: "1" });
  expect(r.out).toContain("HTTP 403: Resource not accessible by personal access token");
  // docs/browser-dev.md § Another Mac: a token without Attestations: read reads
  // as a verification refusal, not a setup error.
  expect(r.code).toBe(0);
  expect(r.out).toContain("refused: herdr-browser-webkit.zip did not verify");
  expect(r.out).not.toContain("setup error");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("a tag that points elsewhere is refused", () => {
  const r = run(["check"], { STUB_TAG_POINTS: `commit ${OLD}` });
  expect(r.out).toContain(`does not point at commit ${SHA}`);
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("an ad hoc build is refused, never re-signed", () => {
  const r = run(["check"], { STUB_SIGN: "adhoc" });
  expect(r.out).toContain("download-only installs only a notarized Developer ID build");
  expect(existsSync(daily)).toBe(false);
  expect(read(join(home, "codesign.log"))).not.toContain("--sign");
});

test.skipIf(skip)("a Developer ID build that fails the notarization check is refused", () => {
  const r = run(["check"], { STUB_SIGN: "unnotarized" });
  expect(r.out).toContain("refused");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("stapler unable to reach Apple installs the notarized build and logs why", () => {
  const r = run(["check"], { STUB_SIGN: "stapler-offline" });
  expect(r.code).toBe(0);
  expect(r.out).toContain(`${SHA.slice(0, 8)}: stapler validate could not reach Apple (CloudKit); installed on spctl's notarization result`);
  expect(r.out).toContain("(Developer ID signed)");
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(read(join(home, "codesign.log"))).not.toContain("--sign");
  expect(notified()).not.toContain("check failed");
});

test.skipIf(skip)("any other stapler failure is still refused", () => {
  const r = run(["check"], { STUB_SIGN: "stapler-invalid" });
  expect(r.out).toContain("stapler validate fails (exit 1)");
  expect(r.out).toContain("refused");
  expect(existsSync(daily)).toBe(false);
  expect(existsSync(join(state, "installed"))).toBe(false);
});

test.skipIf(skip)("spctl must accept the app, not only name a notarized source", () => {
  const r = run(["check"], { STUB_SIGN: "spctl-label-only" });
  expect(r.out).toContain("spctl does not accept it as notarized (spctl exit 3)");
  expect(r.out).toContain("refused");
  expect(existsSync(daily)).toBe(false);
});

for (const [kind, why] of [
  ["spctl-exit0-rejected", "exit 0 but rejected"],
  ["spctl-exit3-accepted", "accepted but a non-zero exit"],
  ["spctl-other-source", "accepted, but not as notarized"],
] as const) {
  test.skipIf(skip)(`spctl ${why} is refused`, () => {
    const r = run(["check"], { STUB_SIGN: kind });
    expect(r.out).toContain("spctl does not accept it as notarized");
    expect(r.out).toContain("refused");
    expect(existsSync(daily)).toBe(false);
  });
}

test.skipIf(skip)("the CloudKit text with an exit other than 68 is still refused", () => {
  const r = run(["check"], { STUB_SIGN: "stapler-cloudkit-exit1" });
  expect(r.out).toContain("stapler validate fails (exit 1)");
  expect(r.out).toContain("refused");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("exit 68 without the CloudKit text is still refused", () => {
  const r = run(["check"], { STUB_SIGN: "stapler-other-68" });
  expect(r.out).toContain("stapler validate fails (exit 68)");
  expect(r.out).toContain("refused");
  expect(existsSync(daily)).toBe(false);
});

// Text only, so it runs on every platform: the two copies must not drift.
test("genuine_devid is byte-identical in daily-update and browser-daily", () => {
  const fn = (p: string) => {
    const m = readFileSync(p, "utf8").match(/^genuine_devid\(\) \{\n[\s\S]*?^\}$/m);
    expect(m).not.toBeNull();
    return m?.[0] ?? "";
  };
  const ours = fn(SCRIPT);
  expect(ours).toContain("devid_note=");
  expect(fn(join(import.meta.dir, "../browser-daily"))).toBe(ours);
});

test.skipIf(skip)("red CI installs nothing", () => {
  const r = run(["check"], { STUB_RUNS: ".github/workflows/ci.yml failure\n.github/workflows/ci.yml success\n.github/workflows/fork-browser.yml success" });
  expect(r.out).toContain("not installing");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("while Astrolabe runs and the idle time is unknown, its app is not downloaded", () => {
  stub("ioreg", "exit 1");
  const r = run(["check"], { STUB_RUNNING: "1" });
  expect(r.out).toContain("Astrolabe is running");
  // The relay is not the app: it may still come down (see the relay tests).
  expect(read(join(home, "gh.log"))).not.toContain("-p herdr-browser-webkit.zip");
  expect(existsSync(join(state, "installed"))).toBe(false);
});

// ioreg reports each value in turn (the last one repeats): seconds of no input.
function idle(...secs: number[]) {
  writeFileSync(join(home, "idle"), secs.join("\n") + "\n");
  stub("ioreg", `f="$HOME/idle"; s=$(head -1 "$f"); [ "$(wc -l < "$f")" -le 1 ] || { tail -n +2 "$f" > "$f.n"; /bin/mv -f "$f.n" "$f"; }
printf '    | |   "HIDIdleTime" = %s\\n' "\${s}000000000"`);
}
const asset = "-p herdr-browser-webkit.zip";

test.skipIf(skip)("an idle Mac restarts a running Astrolabe to install the release", () => {
  idle(600);
  const r = run(["check"], { STUB_RUNNING: "1" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("has been idle 600s, so it restarts to install it");
  expect(notified()).toContain(`to quit -e end ignoring -e end run ${daily}`);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(read(join(state, "built")).trim()).toBe(SHA);
  expect(read(join(state, "staged/sha")).trim()).toBe(SHA);
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
});

test.skipIf(skip)("a Mac in use is left alone, with nothing downloaded and one notification", () => {
  idle(30);
  const r = run(["check"], { STUB_RUNNING: "1" });
  expect(r.out).toContain("so it waits (in use: idle 30s of the 300s it waits for)");
  expect(read(join(home, "gh.log"))).not.toContain(asset);
  expect(notified()).toContain("installs once the Mac is idle 5 min");
  const before = notified();
  run(["check"], { STUB_RUNNING: "1" });
  expect(notified()).toBe(before);
  expect(notified()).not.toContain("to quit -e");
});

test.skipIf(skip)("someone back at the Mac during the download keeps the app open", () => {
  idle(600, 2);
  const r = run(["check"], { STUB_RUNNING: "1" });
  expect(read(join(home, "gh.log"))).toContain(asset);
  expect(r.out).toContain("so it waits (in use: idle 2s");
  expect(notified()).not.toContain("to quit -e");
  expect(existsSync(join(state, "installed"))).toBe(false);
});

test.skipIf(skip)("an unverified release never quits a running Astrolabe", () => {
  idle(600);
  const zip = join(fixtures, "assets/herdr-browser-webkit.zip");
  const b = readFileSync(zip); b[b.length - 1] ^= 1; writeFileSync(zip, b);
  const r = run(["check"], { STUB_RUNNING: "1" });
  expect(r.out).toContain("did not verify");
  expect(notified()).not.toContain("to quit -e");
});

test.skipIf(skip)("the reopened app does not get the updater's GitHub login", () => {
  idle(600);
  run(["check"], { STUB_RUNNING: "1" });
  rmSync(join(home, "quit"));
  rmSync(join(state, "installed"));
  run(["apply"], { STUB_RUNNING: "1" });
  expect(read(join(home, "open.env")).trim().split("\n")).toEqual(["token= config= host=", "token= config= host="]);
});

test.skipIf(skip)("a build that is not notarized never quits a running Astrolabe, and a good check later still restarts it", () => {
  idle(600);
  const first = run(["check"], { STUB_RUNNING: "1", STUB_SIGN: "stapler-invalid" });
  expect(first.out).toContain("download-only installs only a notarized Developer ID build");
  expect(notified()).not.toContain("to quit -e");
  expect(existsSync(join(state, "installed"))).toBe(false);
  expect(read(join(state, "staged/sha")).trim()).toBe(SHA);
  const second = run(["check"], { STUB_RUNNING: "1" });
  expect(second.out).toContain("so it restarts to install it");
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("a failed install reopens the app, stages the newer script, and restarts only once", () => {
  idle(600);
  mkdirSync(join(daily, "Contents/MacOS"), { recursive: true });
  writeFileSync(join(daily, "Contents/MacOS/old"), "");
  const env = { STUB_RUNNING: "1", STUB_MV_FAIL: "1" };
  const first = run(["check"], env);
  expect(first.out).toContain("install failed; reopening the app that was there");
  expect(existsSync(join(daily, "Contents/MacOS/old"))).toBe(true);
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
  expect(existsSync(join(state, "built"))).toBe(false);
  expect(read(join(state, "staged/sha")).trim()).toBe(SHA);
  rmSync(join(home, "quit"));  // it opened again: running
  expect(run(["check"], env).out).toContain("so it waits (already restarted once for this build)");
});

test.skipIf(skip)("an app that does not quit is asked once, and a late quit still installs and reopens it", () => {
  idle(600);
  const env = { STUB_RUNNING: "1", STUB_NO_QUIT: "1", HERDR_DAILY_QUIT_WAIT: "1" };
  const first = run(["check"], env);
  expect(first.out).toContain("it installs after you quit it");
  expect(notified()).toContain("but Astrolabe did not quit");
  expect(existsSync(join(state, "installed"))).toBe(false);
  expect(read(join(home, "open.log"))).toBe("");
  writeFileSync(join(home, "quit"), "");  // the dialog was answered: it quit after all
  run(["check"], env);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
  // Paid off: a later quit by the person stays a quit.
  run(["check"], env);
  expect(read(join(home, "open.log")).trim().split("\n").length).toBe(1);
});

test.skipIf(skip)("an owed reopen happens even when GitHub refuses the token, and is kept while the open fails", () => {
  idle(600);
  const env = { STUB_RUNNING: "1", STUB_NO_QUIT: "1", HERDR_DAILY_QUIT_WAIT: "1", STUB_LIST_HTTP: "" };
  run(["check"], env);
  writeFileSync(join(home, "quit"), "");
  const openStub = readFileSync(join(home, ".cargo/bin/open"), "utf8");
  stub("open", "exit 1");
  const refused = { ...env, STUB_LIST_HTTP: "401" };
  expect(run(["check"], refused).code).toBe(2);
  expect(existsSync(join(state, "reopen"))).toBe(true);
  writeFileSync(join(home, ".cargo/bin/open"), openStub);
  expect(run(["check"], refused).code).toBe(2);
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
  expect(existsSync(join(state, "reopen"))).toBe(false);
});

test.skipIf(skip)("a quit request that hangs is cut off", () => {
  idle(600);
  stub("osascript", `case " $* " in *" to quit "*) exec sleep 60 ;; esac`);
  const started = Date.now();
  const r = run(["check"], { STUB_RUNNING: "1", HERDR_DAILY_QUIT_WAIT: "1" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("it installs after you quit it");
  expect(Date.now() - started).toBeLessThan(45_000);
}, 60_000);

test.skipIf(skip)("an app that stayed open after a quit request is not reopened when the person quits it later", () => {
  idle(600);
  const env = { STUB_RUNNING: "1", STUB_NO_QUIT: "1", HERDR_DAILY_QUIT_WAIT: "1" };
  run(["check"], env);
  const second = run(["check"], env);
  expect(second.out).toContain("so it waits (already restarted once for this build)");
  expect(read(join(home, "gh.log")).split(asset).length).toBe(2);  // one download
  writeFileSync(join(home, "quit"), "");
  run(["check"], env);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(read(join(home, "open.log"))).toBe("");
});

test.skipIf(skip)("no-auto-apply waits for a quit in download-only mode too", () => {
  idle(600);
  writeFileSync(join(state, "no-auto-apply"), "");
  const r = run(["check"], { STUB_RUNNING: "1" });
  expect(r.out).toContain("auto-apply is off");
  expect(notified()).toContain("installs at the first check after you quit Astrolabe");
  expect(notified()).not.toContain("to quit -e");
});

// apply in download-only mode: quit, check, reopen.
test.skipIf(skip)("apply gates the release once: no second gate after the quit (#499)", () => {
  const r = run(["apply"], { STUB_RUNNING: "1" });
  expect(r.code).toBe(0);
  // gate_release starts with the release list.
  const gates = read(join(home, "gh.log")).split("\n").filter((l) => l.startsWith("gh release list")).length;
  expect(gates).toBe(1);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("apply restarts an Astrolabe started again during the install (#499)", () => {
  const r = run(["apply"], { STUB_RUNNING: "1", STUB_RELAUNCH: "1" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("started again during the install");
  expect(notified().split("to quit").length - 1).toBe(2);
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
});

test.skipIf(skip)("apply exits 1 when it quit Astrolabe and installed nothing (#499)", () => {
  mkdirSync(join(daily, "Contents/MacOS"), { recursive: true });
  const r = run(["apply"], { STUB_RUNNING: "1", STUB_SIGN: "adhoc" });
  expect(r.code).toBe(1);
  expect(r.out).toContain("nothing new installed");
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
});

test.skipIf(skip)("apply quits a running Astrolabe, installs the release, and opens it again", () => {
  const r = run(["apply"], { STUB_RUNNING: "1" });
  expect(r.code).toBe(0);
  expect(notified()).toContain(`to quit -e end ignoring -e end run ${daily}`);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(r.out).toContain(`installed browser-${SHA.slice(0, 8)}`);
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
});

test.skipIf(skip)("apply with Astrolabe not running installs and opens it, quitting nothing", () => {
  const r = run(["apply"]);
  expect(r.code).toBe(0);
  expect(notified()).not.toContain("to quit");
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
});

test.skipIf(skip)("apply stops when Astrolabe does not quit: nothing downloaded, nothing opened", () => {
  const start = Date.now();
  const r = run(["apply"], { STUB_RUNNING: "1", STUB_NO_QUIT: "1", HERDR_DAILY_QUIT_WAIT: "1" });
  // The quit request does not wait for a reply: the bounded wait is the only wait.
  expect(Date.now() - start).toBeLessThan(15_000);
  expect(r.code).toBe(1);
  expect(r.out).toContain("did not quit within 1s");
  expect(read(join(home, "gh.log"))).not.toContain("release download");
  expect(existsSync(join(state, "installed"))).toBe(false);
  expect(read(join(home, "open.log"))).toBe("");
});

test.skipIf(skip)("apply with no release that would install leaves Astrolabe running", () => {
  mkdirSync(join(daily, "Contents/MacOS"), { recursive: true });
  writeFileSync(join(state, "installed"), `${OLD}\n`);
  const r = run(["apply"], { STUB_RUNNING: "1", STUB_RUNS: ".github/workflows/ci.yml failure" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("nothing to install now");
  expect(notified()).not.toContain("to quit");
  expect(read(join(home, "gh.log"))).not.toContain("release download");
  expect(read(join(state, "installed")).trim()).toBe(OLD);
  expect(read(join(home, "open.log"))).toBe("");
});

test.skipIf(skip)("apply with the newest release already installed quits nothing", () => {
  mkdirSync(join(daily, "Contents/MacOS"), { recursive: true });
  writeFileSync(join(state, "installed"), `${SHA}\n`);
  const r = run(["apply"], { STUB_RUNNING: "1" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("nothing to install now");
  expect(notified()).not.toContain("to quit");
  expect(read(join(home, "open.log"))).toBe("");
});

test.skipIf(skip)("apply keeps the check's errexit: a failing step trips its ERR trap, and the app reopens", () => {
  // Recording the build after the install fails on a directory in its place;
  // nothing checks that write but errexit.
  mkdirSync(join(state, "built"));
  const r = run(["apply"], { STUB_RUNNING: "1" });
  expect(r.code).toBe(1);
  expect(notified()).toContain("The daily update check failed");
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
});

test.skipIf(skip)("apply with no token exits 2 before quitting anything", () => {
  mkdirSync(join(daily, "Contents/MacOS"), { recursive: true });
  const r = run(["apply"], { STUB_RUNNING: "1", GH_TOKEN: "" });
  expect(r.code).toBe(2);
  expect(notified()).not.toContain("to quit");
  expect(read(join(home, "open.log"))).toBe("");
});

test.skipIf(skip)("apply with a token GitHub refuses exits 2 before quitting anything", () => {
  const r = run(["apply"], { STUB_RUNNING: "1", STUB_LIST_HTTP: "401" });
  expect(r.code).toBe(2);
  expect(r.out).toContain("setup error: GitHub refused the token");
  expect(notified()).not.toContain("to quit");
});

test.skipIf(skip)("apply waits for no one: with another run holding the lock it quits nothing", () => {
  mkdirSync(join(state, "lock"));
  writeFileSync(join(state, "lock/pid"), `${process.pid}\n`);
  const r = run(["apply"], { STUB_RUNNING: "1" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("skipped");
  expect(notified()).not.toContain("to quit");
  expect(read(join(home, "open.log"))).toBe("");
});

test.skipIf(skip)("no token: exits 2 and never uses gh's own login", () => {
  const r = run(["check"], { GH_TOKEN: "" });
  expect(r.code).toBe(2);
  expect(r.out).toContain("no Keychain item herdr-fork-gh-token");
  expect(read(join(home, "gh.log"))).toBe("");
});

test.skipIf(skip)("the Keychain token is used when GH_TOKEN is unset", () => {
  const r = run(["check"], { GH_TOKEN: "", STUB_KEYCHAIN: "kc-token" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("gh token: Keychain item herdr-fork-gh-token");
});

test.skipIf(skip)("adopt re-verifies the staged bytes, then puts them in place", () => {
  run(["check"]);
  const staged = join(state, "staged/daily-update");
  expect(existsSync(staged)).toBe(true);
  const r = run(["adopt", SHA]);
  expect(r.code).toBe(0);
  expect(readFileSync(self, "utf8")).toBe(readFileSync(join(fixtures, "assets/daily-update"), "utf8"));
  expect(read(join(state, "script-from"))).toContain(`release browser-${SHA}`);
  expect(existsSync(join(state, "staged"))).toBe(false);
});

test.skipIf(skip)("adopt refuses staged bytes changed after staging", () => {
  run(["check"]);
  const before = readFileSync(self);
  const staged = join(state, "staged/daily-update");
  writeFileSync(staged, readFileSync(staged, "utf8") + "echo injected\n");
  const r = run(["adopt", SHA]);
  expect(r.code).toBe(1);
  expect(r.out).toContain("no longer verifies");
  expect(readFileSync(self).equals(before)).toBe(true);
});

test.skipIf(skip)("adopt refuses a sha other than the staged one", () => {
  run(["check"]);
  const r = run(["adopt", OLD]);
  expect(r.code).toBe(1);
  expect(r.out).toContain("nothing staged for");
});

// N2: one set of pins. The checkout mode's download and download-only both go
// through verify_attested; a second `gh attestation verify` could drift.
test("every attestation check goes through verify_attested", () => {
  const src = readFileSync(SCRIPT, "utf8").split("\n").filter((l) => !l.trimStart().startsWith("#"));
  expect(src.filter((l) => /\bgh attestation verify "\$/.test(l)).length).toBe(1);
  const fetch = readFileSync(SCRIPT, "utf8").split(/\nfetch_release\(\) \{\n/)[1].split(/\n\}\n/)[0];
  expect(fetch).toContain('verify_attested "$dir/$asset" "$sha"');
});

// N4: the bootstrap, as a file run with bash. It shares the stand-ins above;
// the agent path starts empty.
const BOOTSTRAP = join(import.meta.dir, "bootstrap-download-only");
function bootstrap(env: Record<string, string> = {}) {
  rmSync(self, { force: true });
  rmSync(join(state, "mode"), { force: true });
  const r = spawnSync(BASH, [BOOTSTRAP], {
    encoding: "utf8",
    env: { HOME: home, USER: "test", PATH: `${join(home, ".cargo/bin")}:${process.env.PATH}`, STUB_KEYCHAIN: "kc-token", ...env },
  });
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

test.skipIf(skip)("bootstrap installs the verified release script and sets up the agent", () => {
  const r = bootstrap();
  expect(r.code).toBe(0);
  expect(r.out).toContain(`release ${TAG}`);
  expect(readFileSync(self, "utf8")).toBe(readFileSync(join(fixtures, "assets/daily-update"), "utf8"));
  expect(read(join(state, "mode")).trim()).toBe("download-only");
  expect(read(join(state, "script-from"))).toContain(`release browser-${SHA}, bootstrap`);
  expect(read(join(home, "launchctl.log"))).toContain("bootstrap");
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("bootstrap refuses a script asset with a flipped byte and installs nothing", () => {
  const f = join(fixtures, "assets/daily-update");
  writeFileSync(f, readFileSync(f, "utf8") + "x");
  const r = bootstrap();
  expect(r.code).toBe(1);
  expect(r.out).toContain("did not verify");
  expect(existsSync(self)).toBe(false);
});

test.skipIf(skip)("bootstrap refuses attested bytes that are not the script (subject name)", () => {
  copyFileSync(join(fixtures, "assets/herdr-browser-webkit.zip"), join(fixtures, "assets/daily-update"));
  const r = bootstrap();
  expect(r.code).toBe(1);
  expect(existsSync(self)).toBe(false);
});

test.skipIf(skip)("bootstrap picks the release closest to master, not a re-run listed first", () => {
  compare(OLD, "master", "ahead", 3, 0);
  const r = bootstrap({ STUB_RELEASES: RERUN });
  expect(r.out).toContain(`release ${TAG} (0 commits behind master)`);
});

test.skipIf(skip)("bootstrap refuses a tag that points elsewhere", () => {
  const r = bootstrap({ STUB_TAG_POINTS: `commit ${OLD}` });
  expect(r.code).toBe(1);
  expect(existsSync(self)).toBe(false);
});

test("bootstrap never exports the token", () => {
  const src = readFileSync(BOOTSTRAP, "utf8");
  expect(src).not.toMatch(/^\s*export\s+GH_TOKEN/m);
  expect(src).not.toMatch(/^\s*GH_TOKEN=[^ ]*$/m);
  // The sourcing check comes before set -euo pipefail, so a sourcing shell keeps its options.
  expect(src.indexOf("return 2 2>/dev/null || exit 2")).toBeGreaterThan(0);
  expect(src.indexOf("return 2 2>/dev/null || exit 2")).toBeLessThan(src.search(/^set -euo pipefail$/m));
});

// Important 2: a refused token is a setup error, not a silent retry.
const notifyCount = (needle: string) => notified().split("\n").filter((l) => l.includes(needle)).length;

test.skipIf(skip)("a 401 from GitHub is a setup error: gh's text in the log, one notification", () => {
  const r1 = run(["check"], { STUB_LIST_HTTP: "401" });
  expect(r1.code).toBe(2);
  expect(r1.out).toContain("setup error: GitHub refused the token (HTTP 401: Bad credentials");
  const r2 = run(["check"], { STUB_LIST_HTTP: "401" });
  expect(r2.code).toBe(2);
  expect(notifyCount("GitHub refused the token")).toBe(1);
  expect(notified()).not.toContain("check failed");
});

test.skipIf(skip)("a 403 that is not a rate limit is a setup error too", () => {
  const r = run(["check"], { STUB_LIST_HTTP: "403" });
  expect(r.code).toBe(2);
  expect(r.out).toContain("Resource not accessible by personal access token");
});

test.skipIf(skip)("a rate-limited 403 is retried quietly", () => {
  const r = run(["check"], { STUB_LIST_HTTP: "403rl" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("the next check tries again");
  expect(notified()).toBe("");
});

test.skipIf(skip)("a 401 on a later call (compare) is a setup error as well", () => {
  const r = run(["check"], { STUB_COMPARE_HTTP: "401" });
  expect(r.code).toBe(2);
  expect(r.out).toContain("setup error: GitHub refused the token");
});

test.skipIf(skip)("once GitHub takes the token again, the next refusal notifies again", () => {
  run(["check"], { STUB_LIST_HTTP: "401" });
  run(["check"]);
  run(["check"], { STUB_LIST_HTTP: "401" });
  expect(notifyCount("GitHub refused the token")).toBe(2);
});

// Nit: a failed swap leaves the old app in place and records nothing.
test.skipIf(skip)("a failed move of the new app keeps the installed app and its record", () => {
  mkdirSync(join(daily, "Contents"), { recursive: true });
  writeFileSync(join(daily, "Contents/old-marker"), "old\n");
  writeFileSync(join(state, "installed"), OLD + "\n");
  const r = run(["check"], { STUB_MV_FAIL: "1" });
  expect(r.out).toContain("could not move the new app into place");
  expect(read(join(state, "installed")).trim()).toBe(OLD);
  expect(existsSync(join(daily, "Contents/old-marker"))).toBe(true);
  expect(existsSync(join(state, "built"))).toBe(false);
  expect(existsSync(`${daily}.next`)).toBe(false);
});

test.skipIf(skip)("a successful swap replaces the old app and leaves no .prev", () => {
  mkdirSync(join(daily, "Contents"), { recursive: true });
  writeFileSync(join(daily, "Contents/old-marker"), "old\n");
  writeFileSync(join(state, "installed"), OLD + "\n");
  run(["check"]);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  expect(existsSync(join(daily, "Contents/old-marker"))).toBe(false);
  expect(existsSync(`${daily}.prev`)).toBe(false);
});

// Nits: the bootstrap's sourcing refusal and its first-install bound.
for (const sh of ["bash", "zsh"]) {
  const have = spawnSync("sh", ["-c", `command -v ${sh}`]).status === 0;
  test.skipIf(skip || !have)(`sourcing the bootstrap from ${sh} returns 2 and leaves the shell's options alone`, () => {
    const opts = sh === "zsh" ? "[[ -o errexit ]] && echo errexit-on || echo errexit-off" : "case $- in *e*) echo errexit-on ;; *) echo errexit-off ;; esac";
    const r = spawnSync(sh, ["-c", `source '${BOOTSTRAP}'; echo "rc=$?"; ${opts}`], { encoding: "utf8", env: { HOME: home, PATH: process.env.PATH ?? "" } });
    const out = (r.stdout ?? "") + (r.stderr ?? "");
    expect(out).toContain("run it with bash, not source");
    expect(out).toContain("rc=2");
    expect(out).toContain("errexit-off");
    expect(read(join(home, "security.log"))).toBe("");
  });
}

test.skipIf(skip)("bootstrap refuses a release more than 5 merges behind master, like a first install", () => {
  compare(SHA, "master", "ahead", 6, 0);
  firstParents(merge(1), merge(2), merge(3), merge(4), merge(5), merge(6), SHA);
  const r = bootstrap();
  expect(r.code).toBe(1);
  expect(r.out).toContain("is 6 merges behind master (more than 5)");
  expect(existsSync(self)).toBe(false);
});

test.skipIf(skip)("bootstrap takes a release one sync merge behind master, however many commits it brought", () => {
  compare(SHA, "master", "ahead", 39, 0);
  firstParents(merge(1), SHA);
  const r = bootstrap();
  expect(r.code).toBe(0);
  expect(r.out).toContain(`release ${TAG} (1 merge, 39 commits behind master)`);
});

test.skipIf(skip)("bootstrap refuses an ancestor of master that is not on its first-parent chain", () => {
  compare(SHA, "master", "ahead", 39, 0);
  firstParents(merge(1), merge(2));
  const r = bootstrap();
  expect(r.code).toBe(1);
  expect(r.out).toContain("is more than 5 merges behind master (39 commits)");
  expect(existsSync(self)).toBe(false);
});

test.skipIf(skip)("bootstrap refuses a release past the walk's bound, without walking further", () => {
  compare(SHA, "master", "ahead", 80, 0);
  firstParents(...Array.from({ length: 9 }, (_, i) => merge(i + 1)), SHA);
  const r = bootstrap();
  expect(r.code).toBe(1);
  expect(r.out).toContain("is more than 5 merges behind master (80 commits)");
  expect(read(join(home, "gh.log"))).not.toContain(`git/commits/${merge(7)}`);
  expect(existsSync(self)).toBe(false);
});

test.skipIf(skip)("bootstrap stops when the first-parent walk gets no answer", () => {
  compare(SHA, "master", "ahead", 39, 0);
  const r = bootstrap({ STUB_HISTORY_HTTP: "502" });
  expect(r.code).toBe(1);
  expect(r.out).toContain("did not answer for master");
  expect(existsSync(self)).toBe(false);
});

test("the bootstrap's bound is the agent's", () => {
  const n = (src: string, re: RegExp) => src.match(re)?.[1];
  expect(n(readFileSync(BOOTSTRAP, "utf8"), /^max_behind=(\d+)/m)).toBe(n(readFileSync(SCRIPT, "utf8"), /^first_install_max_behind=(\d+)/m));
});

// gh puts "(HTTP 403)" at the end of its line; a cut before classifying lost it.
test.skipIf(skip)("a 403 whose line is longer than 200 characters is still a setup error (release list)", () => {
  const r = run(["check"], { STUB_LIST_HTTP: "403long" });
  expect(r.code).toBe(2);
  expect(r.out).toContain("setup error: GitHub refused the token (gh: Resource not accessible");
});

test.skipIf(skip)("a 403 whose line is longer than 200 characters is still a setup error (compare)", () => {
  const r = run(["check"], { STUB_COMPARE_HTTP: "403long" });
  expect(r.code).toBe(2);
  expect(r.out).toContain("setup error: GitHub refused the token");
});

// install writes the check interval into the agent's plist; status reads it back.
const plistPath = () => join(home, "Library/LaunchAgents/dev.herdr.fork.daily-update.plist");
const startInterval = () => read(plistPath()).match(/<key>StartInterval<\/key><integer>(\d+)<\/integer>/)?.[1];

test.skipIf(skip)("install checks every 15 minutes by default, and status says so", () => {
  const r = run(["install", "--download-only"]);
  expect(r.code).toBe(0);
  expect(startInterval()).toBe("900");
  expect(r.out).toContain("a check every 15 min");
  expect(run(["status"]).out).toContain("interval:       every 15 min (900 s)");
});

test.skipIf(skip)("HERDR_DAILY_INTERVAL sets the plist's interval", () => {
  const r = run(["install", "--download-only"], { HERDR_DAILY_INTERVAL: "3600" });
  expect(r.code).toBe(0);
  expect(startInterval()).toBe("3600");
  expect(run(["status"]).out).toContain("interval:       every 1 h (3600 s)");
});

test.skipIf(skip)("an interval under a minute or not in whole seconds is refused, and no plist is written", () => {
  for (const bad of ["59", "15m", "-900", "0x3c", "99999999999999999999"]) {
    const r = run(["install", "--download-only"], { HERDR_DAILY_INTERVAL: bad });
    expect(r.code).toBe(2);
    expect(r.out).toContain("HERDR_DAILY_INTERVAL must be whole seconds, 60 to 9999999");
    expect(existsSync(plistPath())).toBe(false);
  }
});

test.skipIf(skip)("status without an installed agent says there is no interval", () => {
  expect(run(["status"]).out).toContain("interval:       none (no agent plist)");
});

test.skipIf(skip)("status says when the plist's interval is not running yet", () => {
  expect(run(["install", "--download-only"]).code).toBe(0);
  expect(run(["status"], { STUB_NOT_LOADED: "1" }).out).toContain("interval:       every 15 min (900 s) once the agent is loaded");
});

// herdr-app#87: install copies the proxy variables, and only those, from its
// shell into the plist, because launchd gives the agent none of them.
const PROXY = "http://agent:p&<s>\"w'd@proxy.corp:8080";
const envDict = () => read(plistPath()).match(/<key>EnvironmentVariables<\/key>\s*<dict>([\s\S]*?)<\/dict>/)?.[1] ?? "";
const envKeys = () => [...envDict().matchAll(/<key>([^<]*)<\/key>/g)].map((m) => m[1]);

test.skipIf(skip)("install carries the shell's proxy variables into the plist, XML-escaped", () => {
  const r = run(["install", "--download-only"], {
    HTTPS_PROXY: PROXY,
    http_proxy: "http://proxy.corp:3128",
    NO_PROXY: "localhost,release-assets.githubusercontent.com",
    no_proxy: "release-assets.githubusercontent.com",
  });
  expect(r.code).toBe(0);
  expect(r.out).toContain("the agent carries HTTPS_PROXY, http_proxy, NO_PROXY, no_proxy from this shell");
  expect(envKeys()).toEqual(["HTTPS_PROXY", "http_proxy", "NO_PROXY", "no_proxy"]);
  expect(envDict()).toContain("<key>HTTPS_PROXY</key><string>http://agent:p&amp;&lt;s&gt;&quot;w&apos;d@proxy.corp:8080</string>");
  expect(envDict()).toContain("<key>http_proxy</key><string>http://proxy.corp:3128</string>");
  expect(envDict()).toContain("<key>NO_PROXY</key><string>localhost,release-assets.githubusercontent.com</string>");
  expect(envDict()).toContain("<key>no_proxy</key><string>release-assets.githubusercontent.com</string>");
  // The raw value never lands unescaped.
  expect(read(plistPath())).not.toContain(PROXY);
  // It can hold a proxy password: owner-only.
  expect(statSync(plistPath()).mode & 0o777).toBe(0o600);
});

test.skipIf(skip)("no other environment variable leaks into the plist", () => {
  const r = run(["install", "--download-only"], {
    HTTPS_PROXY: "http://proxy.corp:8080",
    HTTP_PROXY: "",
    ALL_PROXY: "socks5://leak.example:1080",
    SECRET_SENTINEL: "sentinel-value-87",
    HERDR_DAILY_INTERVAL: "600",
  });
  expect(r.code).toBe(0);
  expect(envKeys()).toEqual(["HTTPS_PROXY"]);
  const plist = read(plistPath());
  for (const leaked of ["test-token", "GH_TOKEN", "sentinel-value-87", "SECRET_SENTINEL", "ALL_PROXY", "leak.example", "HTTP_PROXY</key>"]) {
    expect(plist).not.toContain(leaked);
  }
  // Every key the plist holds: the fixed ones, then the one variable.
  expect([...plist.matchAll(/<key>([^<]*)<\/key>/g)].map((m) => m[1])).toEqual([
    "Label", "ProgramArguments", "WorkingDirectory", "StartInterval", "StandardOutPath",
    "StandardErrorPath", "LowPriorityIO", "Nice", "EnvironmentVariables", "HTTPS_PROXY",
  ]);
});

test.skipIf(skip)("with no proxy set the plist has no EnvironmentVariables, and both commands say so", () => {
  const r = run(["install", "--download-only"]);
  expect(r.code).toBe(0);
  expect(r.out).toContain("proxy:          none set in this shell, so the agent gets none");
  expect(read(plistPath())).not.toContain("EnvironmentVariables");
  expect(run(["status"]).out).toContain("proxy:          none (the agent runs with no proxy; re-run install from a shell that has it set)");
});

test.skipIf(skip)("status names the agent's proxy variables and masks their credentials", () => {
  expect(run(["install", "--download-only"], { HTTPS_PROXY: PROXY, no_proxy: "localhost" }).code).toBe(0);
  const out = run(["status"]).out;
  expect(out).toContain("proxy:          HTTPS_PROXY=http://***@proxy.corp:8080; no_proxy=localhost");
  expect(out).not.toContain("agent:p");
  expect(out).not.toContain("w'd");
});

test.skipIf(skip)("status without an installed agent says there is no proxy to show", () => {
  expect(run(["status"]).out).toContain("proxy:          none (no agent plist)");
});

test.skipIf(skip)("a proxy value with a control character is refused, and no plist is written", () => {
  const r = run(["install", "--download-only"], { HTTPS_PROXY: "http://proxy\n.corp:8080" });
  expect(r.code).toBe(2);
  expect(r.out).toContain("HTTPS_PROXY holds a control character");
  expect(existsSync(plistPath())).toBe(false);
});

// ---- FORK(astrolabe): the relay from the same release ----------------------

const RELAY = "astrolabe-macos-aarch64.tar.gz";
const RELAY_BINS = ["astrolabe-relay", "astrolabe-ctl", "astrolabe-hook"];
const bin = () => join(home, ".local/bin");

// The relay tarball as fork-mac-build.yml packs it, each program's text
// naming its build; attested at SHA unless told otherwise.
function relayRelease(tag = "new", opts: { extra?: string; attested?: boolean } = {}) {
  const pack = join(dir, "relay-pack");
  rmSync(pack, { recursive: true, force: true });
  mkdirSync(join(pack, "astrolabe"), { recursive: true });
  for (const b of [...RELAY_BINS, "THIRD-PARTY-NOTICES"]) writeFileSync(join(pack, "astrolabe", b), `${b} ${tag}\n`);
  if (opts.extra) writeFileSync(join(pack, "astrolabe", opts.extra), "x\n");
  const r = spawnSync("tar", ["-czf", join(fixtures, "assets", RELAY), "-C", pack, "astrolabe"], { encoding: "utf8" });
  if (r.status !== 0) throw new Error(`tar failed: ${r.stderr}`);
  if (opts.attested !== false) attest(RELAY);
}
const relayText = (b: string) => read(join(bin(), b));

test.skipIf(skip)("the relay from the release installs into ~/.local/bin beside the app", () => {
  relayRelease();
  const r = run(["check"]);
  expect(r.code).toBe(0);
  for (const b of RELAY_BINS) {
    expect(relayText(b)).toBe(`${b} new\n`);
    expect(statSync(join(bin(), b)).mode & 0o777).toBe(0o755);
  }
  expect(read(join(state, "relay-installed")).trim()).toBe(SHA);
  expect(read(join(home, ".local/state/astrolabe/installed"))).toContain(`release rev=${SHA} astrolabe-relay=`);
  expect(r.out).toContain("installed the Astrolabe relay from browser-aaaaaaaa");
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("an installed relay is kept as .prev when a new one goes in", () => {
  mkdirSync(bin(), { recursive: true });
  for (const b of RELAY_BINS) writeFileSync(join(bin(), b), `${b} old\n`);
  relayRelease();
  run(["check"]);
  for (const b of RELAY_BINS) {
    expect(relayText(b)).toBe(`${b} new\n`);
    expect(read(join(bin(), `${b}.prev`))).toBe(`${b} old\n`);
    expect(existsSync(join(bin(), `${b}.next`))).toBe(false);
  }
});

test.skipIf(skip)("apply updates the relay before reopening the app that starts it", () => {
  relayRelease();
  const r = run(["apply"], { STUB_RUNNING: "1", STUB_OPEN_STARTS_RELAY: "1" });
  expect(r.code).toBe(0);
  expect(r.out).not.toContain("the relay is running");
  for (const b of RELAY_BINS) expect(relayText(b)).toBe(`${b} new\n`);
  expect(read(join(state, "relay-installed")).trim()).toBe(SHA);
  expect(read(join(home, "open.log")).trim()).toBe(`open ${daily}`);
});

test.skipIf(skip)("a running relay is never replaced; a check after it exits installs it", () => {
  mkdirSync(bin(), { recursive: true });
  for (const b of RELAY_BINS) writeFileSync(join(bin(), b), `${b} old\n`);
  relayRelease();
  const r = run(["check"], { STUB_RELAY_RUNNING: "1" });
  expect(r.out).toContain("the relay is running");
  expect(relayText("astrolabe-relay")).toBe("astrolabe-relay old\n");
  expect(read(join(home, "gh.log"))).not.toContain(`-p ${RELAY}`);
  // The app still installed: the relay does not hold it.
  expect(read(join(state, "installed")).trim()).toBe(SHA);
  // Next check: the app is already installed, the relay has exited.
  const r2 = run(["check"]);
  expect(r2.out).toContain("already installed");
  expect(relayText("astrolabe-relay")).toBe("astrolabe-relay new\n");
  expect(read(join(state, "relay-installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("a relay tarball that fails its attestation is refused, notified once, and tried again", () => {
  relayRelease("new", { attested: false });
  const r = run(["check"]);
  expect(r.out).toContain(`${RELAY} did not verify`);
  expect(existsSync(join(bin(), "astrolabe-relay"))).toBe(false);
  expect(existsSync(join(state, "relay-skipped"))).toBe(false);
  expect(notified().split("The Astrolabe relay from aaaaaaaa was not installed").length).toBe(2);
  // A lookup that failed for a passing reason: the next check gets it.
  attest(RELAY);
  run(["check"]);
  expect(notified().split("The Astrolabe relay from aaaaaaaa was not installed").length).toBe(2);
  expect(relayText("astrolabe-relay")).toBe("astrolabe-relay new\n");
});

test.skipIf(skip)("a relay download that fails while the release lists it is tried again", () => {
  relayRelease();
  // The download fails (the stub finds no file), but the release still lists it.
  const asset = join(fixtures, "assets", RELAY);
  const keep = readFileSync(asset);
  rmSync(asset);
  writeFileSync(join(fixtures, "assets", "listed-only"), "");
  const r = run(["check"], { STUB_VIEW_FAIL: "1" });
  expect(r.out).toContain(`download of ${RELAY} failed; the next check tries again`);
  expect(existsSync(join(state, "relay-skipped"))).toBe(false);
  writeFileSync(asset, keep);
  run(["check"]);
  expect(relayText("astrolabe-relay")).toBe("astrolabe-relay new\n");
});

test.skipIf(skip)("an unchanged program keeps its .prev, the real rollback target", () => {
  mkdirSync(bin(), { recursive: true });
  for (const b of RELAY_BINS) {
    writeFileSync(join(bin(), b), `${b} new\n`);
    writeFileSync(join(bin(), `${b}.prev`), `${b} older\n`);
  }
  writeFileSync(join(bin(), "astrolabe-hook"), "astrolabe-hook old\n");
  relayRelease();
  run(["check"]);
  expect(read(join(bin(), "astrolabe-relay.prev"))).toBe("astrolabe-relay older\n");
  expect(read(join(bin(), "astrolabe-hook.prev"))).toBe("astrolabe-hook old\n");
  expect(read(join(state, "relay-installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("a failed move puts back what this run replaced and removes what it added", () => {
  mkdirSync(bin(), { recursive: true });
  writeFileSync(join(bin(), "astrolabe-relay"), "astrolabe-relay old\n");
  // astrolabe-ctl absent before; astrolabe-hook's move fails (relay, ctl, hook order).
  relayRelease();
  const r = run(["check"], { STUB_RELAY_MV_FAIL: "astrolabe-hook" });
  expect(r.out).toContain("could not move astrolabe-hook into");
  expect(relayText("astrolabe-relay")).toBe("astrolabe-relay old\n");
  expect(existsSync(join(bin(), "astrolabe-ctl"))).toBe(false);
  expect(existsSync(join(bin(), "astrolabe-hook"))).toBe(false);
  for (const b of RELAY_BINS) expect(existsSync(join(bin(), `${b}.next`))).toBe(false);
  expect(existsSync(join(state, "relay-installed"))).toBe(false);
  expect(notified()).toContain("did not install");
});

test.skipIf(skip)("a relay tarball holding anything else is refused", () => {
  relayRelease("new", { extra: "surprise" });
  const r = run(["check"]);
  expect(r.out).toContain("does not hold the three relay programs");
  expect(existsSync(join(bin(), "astrolabe-relay"))).toBe(false);
});

test.skipIf(skip)("a relay program that is not an arm64 Mach-O is refused", () => {
  relayRelease();
  const r = run(["check"], { STUB_FILE: "Mach-O 64-bit executable x86_64" });
  expect(r.out).toContain("is not a signed arm64 program");
  expect(existsSync(join(bin(), "astrolabe-relay"))).toBe(false);
});

test.skipIf(skip)("a release without the relay leaves the installed one alone and quietly", () => {
  mkdirSync(bin(), { recursive: true });
  writeFileSync(join(bin(), "astrolabe-relay"), "astrolabe-relay old\n");
  const r = run(["check"]);
  expect(r.code).toBe(0);
  expect(r.out).toContain(`has no ${RELAY}`);
  expect(relayText("astrolabe-relay")).toBe("astrolabe-relay old\n");
  expect(notified()).not.toContain("Astrolabe relay");
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("a failed relay test run on that push holds the app, which carries that relay", () => {
  relayRelease();
  const runs = ".github/workflows/ci.yml success\n.github/workflows/fork-browser.yml success\n.github/workflows/fork-astrolabe.yml failure";
  const r = run(["check"], { STUB_RUNS: runs });
  expect(r.out).toContain("a run of .github/workflows/fork-astrolabe.yml failed");
  expect(existsSync(join(bin(), "astrolabe-relay"))).toBe(false);
  expect(read(join(state, "installed"))).toBe("");
});

const EARLIER = "e".repeat(40), LATER = "f".repeat(40);
for (const [why, env, says] of [
  ["failed", { STUB_RELAY_RUNS: `${EARLIER} failure\\n${OLD} success` }, "did not pass at eeeeeeee"],
  ["is still going", { STUB_RELAY_RUNS: `${EARLIER} null\\n${OLD} success` }, "did not pass at eeeeeeee"],
  ["does not exist", { STUB_RELAY_RUNS: "" }, "no run of .github/workflows/fork-astrolabe.yml on master covers its relay"],
  ["cannot be read", { STUB_RELAY_RUNS_FAIL: "1" }, "the GitHub API did not answer (relay runs)"],
] as [string, Record<string, string>, string][]) {
  test.skipIf(skip)(`a push with no relay test run is held when the last one before it ${why}`, () => {
    relayRelease();
    const r = run(["check"], env);
    expect(r.code).toBe(0);
    expect(r.out).toContain(says);
    expect(existsSync(join(bin(), "astrolabe-relay"))).toBe(false);
    expect(read(join(state, "installed"))).toBe("");
  });
}

test.skipIf(skip)("a relay test run on a later push says nothing about this one", () => {
  relayRelease();
  compare(LATER, SHA, "behind", 0, 1);
  const r = run(["check"], { STUB_RELAY_RUNS: `${LATER} failure\\n${OLD} success` });
  expect(r.code).toBe(0);
  expect(existsSync(join(bin(), "astrolabe-relay"))).toBe(true);
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("the relay of an installed app is held on a failed test run, and installs once a rerun passes", () => {
  relayRelease();
  writeFileSync(join(state, "installed"), SHA + "\n");
  const green = ".github/workflows/ci.yml success\n.github/workflows/fork-browser.yml success\n.github/workflows/fork-astrolabe.yml ";
  expect(run(["check"], { STUB_RUNS: green + "failure" }).out).toContain("the relay waits for the next check");
  expect(existsSync(join(bin(), "astrolabe-relay"))).toBe(false);
  run(["check"], { STUB_RUNS: green + "success" });
  expect(existsSync(join(bin(), "astrolabe-relay"))).toBe(true);
});

// Once astrolabe-ctl stack owns the relay (Astrolabe.app's installer, stack
// upgrade, stack rollback, install.sh), daily-update installs nothing there.
const astroState = () => join(home, ".local/state/astrolabe");
const LEGACY_LINE = `2026-12-17T03:05:40Z release rev=${OLD} astrolabe-relay=${"1".repeat(64)} astrolabe-ctl=${"2".repeat(64)} astrolabe-hook=${"3".repeat(64)}\n`;
const ACTOR_LINE = `2026-12-17T04:00:00Z installed actor=app version=0.1.0 rev=abcdef123456 built=1765000000 relay=${"1".repeat(64)} ctl=${"2".repeat(64)} hook=${"3".repeat(64)} app=0.1.21 reason=installed the bundled relay\n`;
function installedRelay(record: string) {
  mkdirSync(bin(), { recursive: true });
  for (const b of RELAY_BINS) writeFileSync(join(bin(), b), `${b} old\n`);
  mkdirSync(astroState(), { recursive: true });
  writeFileSync(join(astroState(), "installed"), record);
}

test.skipIf(skip)("the install-hold marker keeps daily-update off the relay", () => {
  installedRelay(LEGACY_LINE);
  writeFileSync(join(astroState(), "install-hold"), "");
  relayRelease();
  const r = run(["check"]);
  expect(r.code).toBe(0);
  expect(r.out).toContain("relay left alone");
  expect(r.out).toContain("install-hold is set (astrolabe-ctl stack release-hold clears it)");
  for (const b of RELAY_BINS) expect(relayText(b)).toBe(`${b} old\n`);
  expect(read(join(home, "gh.log"))).not.toContain(`-p ${RELAY}`);
  expect(existsSync(join(state, "relay-installed"))).toBe(false);
  // The app itself still installs.
  expect(read(join(state, "installed")).trim()).toBe(SHA);
});

test.skipIf(skip)("an actor= record line hands the relay to astrolabe-ctl stack", () => {
  installedRelay(LEGACY_LINE + ACTOR_LINE);
  relayRelease();
  const r = run(["check"]);
  expect(r.code).toBe(0);
  expect(r.out).toContain("relay left alone: Astrolabe.app's installer owns it now");
  for (const b of RELAY_BINS) expect(relayText(b)).toBe(`${b} old\n`);
  expect(read(join(home, "gh.log"))).not.toContain(`-p ${RELAY}`);
  expect(read(join(astroState(), "installed"))).toBe(LEGACY_LINE + ACTOR_LINE);
});

test.skipIf(skip)("a legacy-only record and no hold still install as before", () => {
  installedRelay(LEGACY_LINE);
  relayRelease();
  const r = run(["check"]);
  expect(r.code).toBe(0);
  expect(r.out).not.toContain("relay left alone");
  for (const b of RELAY_BINS) expect(relayText(b)).toBe(`${b} new\n`);
  expect(read(join(state, "relay-installed")).trim()).toBe(SHA);
  expect(read(join(astroState(), "installed"))).toContain(`release rev=${SHA} astrolabe-relay=`);
});

test.skipIf(skip)("status names the installed relay", () => {
  relayRelease();
  run(["check"]);
  const r = run(["status"]);
  expect(r.out).toContain(`relay:          ${SHA}`);
});
