// FORK(browser): tests for scripts/fork/daily-update's `check`, run against
// stand-ins for gh, pmset and osascript in a temporary HOME, and a fixture repo
// whose fork/master commit carries a changed copy of the script. The signing
// tests add stand-ins for codesign, spctl, xcrun, lsof and ditto, and also
// run scripts/browser-daily `on` under DRY_RUN. Nothing here touches the
// network, the real ~/Applications or the real agent.
//
// On macOS the script runs under /bin/bash (3.2), as launchd runs it: bash 3.2
// fires the ERR trap for a failing `command grep` inside an `if`, which bash 5
// does not, and that turned every check into "check failed" for five days.
import { test, expect, beforeEach, afterEach } from "bun:test";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, rmSync, chmodSync, copyFileSync, symlinkSync, readlinkSync, lstatSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync, spawnSync } from "node:child_process";

const SCRIPT = join(import.meta.dir, "daily-update");
const BASH = existsSync("/bin/bash") ? "/bin/bash" : "bash";
const skip = process.platform === "win32";

let dir = "", home = "", root = "", state = "", self = "", gatedSha = "";

function git(cwd: string, ...args: string[]) {
  return execFileSync("git", args, { cwd, encoding: "utf8", env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" } }).trim();
}

function stub(name: string, body: string) {
  const p = join(home, ".cargo/bin", name);
  writeFileSync(p, `#!/bin/bash\n${body}\n`);
  chmodSync(p, 0o755);
}

// gh answers the four calls check makes; STUB_PR empty means "not a PR merge".
function stubGh(runs: string, pr = "57") {
  stub("gh", `
case "$*" in
  *"/commits/"*"/pulls"*) [ -n ${JSON.stringify(pr)} ] && echo ${JSON.stringify(pr)}; exit 0 ;;
  *"actions/runs?head_sha="*) printf '%b\\n' ${JSON.stringify(runs)} ;;
  *"workflows/fork-mac-build.yml/runs"*) echo completed ;;
  *"workflows/fork-astrolabe.yml/runs"*) echo "${"e".repeat(40)} success" ;;
  *"/compare/"*) echo ahead ;;
  "release view"*) exit 1 ;;
  *) echo "gh stub: unexpected: $*" >&2; exit 3 ;;
esac`);
}

beforeEach(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "daily-update-test-"));
  home = join(dir, "home");
  root = join(dir, "herdr-app");
  state = join(home, ".local/share/herdr-fork");
  self = join(state, "daily-update");
  mkdirSync(join(home, ".cargo/bin"), { recursive: true });
  mkdirSync(join(home, "Library/Logs"), { recursive: true });
  mkdirSync(state, { recursive: true });
  // The fixture repo: fork/master is a commit whose script differs from the agent's.
  mkdirSync(join(root, "scripts/fork"), { recursive: true });
  git(dir, "init", "-q", "-b", "master", root);
  git(root, "remote", "add", "fork", "git@github.com:cameronsjo/herdr-app.git");
  const newer = readFileSync(SCRIPT, "utf8") + "\n# the gated commit's version\n";
  writeFileSync(join(root, "scripts/fork/daily-update"), newer);
  git(root, "add", ".");
  git(root, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "gated");
  gatedSha = git(root, "rev-parse", "HEAD");
  git(root, "update-ref", "refs/remotes/fork/master", gatedSha);
  // The agent's copy runs from outside any checkout, so it finds the repo through state.
  copyFileSync(SCRIPT, self);
  chmodSync(self, 0o755);
  writeFileSync(join(state, "root"), root + "\n");
  // git: real, except fetch (no network); the script puts $HOME/.cargo/bin first on PATH.
  const realGit = execFileSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).trim();
  stub("git", `for a in "$@"; do [ "$a" = fetch ] && exit 0; done\nexport GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1\nexec ${realGit} "$@"`);
  stub("pmset", `echo "Now drawing from 'Battery Power'"`);
  stub("osascript", `echo "$*" >> "$HOME/notified.log"`);
});

afterEach(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

function check() {
  const r = spawnSync(BASH, [self, "check"], { encoding: "utf8", env: { HOME: home, PATH: process.env.PATH ?? "/usr/bin:/bin" } });
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

const GREEN = [".github/workflows/ci.yml success", ".github/workflows/fork-browser.yml success", ".github/workflows/fork-mods.yml success"].join("\n");

test.skipIf(skip)("a commit whose CI failed leaves the agent's script byte-identical", () => {
  const before = readFileSync(self);
  stubGh([".github/workflows/ci.yml failure", ".github/workflows/ci.yml success", ".github/workflows/fork-browser.yml success"].join("\n"));
  const r = check();
  expect(r.out).toContain("a run of .github/workflows/ci.yml failed");
  expect(r.out).toContain("not building");
  expect(r.code).toBe(0);
  expect(readFileSync(self).equals(before)).toBe(true);
  expect(existsSync(join(state, "script-from"))).toBe(false);
});

test.skipIf(skip)("a commit that is not a PR merge leaves the agent's script byte-identical", () => {
  const before = readFileSync(self);
  stubGh(GREEN, "");
  const r = check();
  expect(r.out).toContain("not the merge commit of a PR merged into master");
  expect(r.code).toBe(0);
  expect(readFileSync(self).equals(before)).toBe(true);
});

test.skipIf(skip)("green CI with no failed run passes the check (bash 3.2 ERR trap)", () => {
  stubGh(GREEN);
  const r = check();
  expect(r.out).not.toContain("check failed");
  expect(r.code).toBe(0);
});

test.skipIf(skip)("a gated commit refreshes the script before the download, even when no build follows", () => {
  stubGh(GREEN);
  const r = check();
  expect(r.code).toBe(0);
  // No release and on battery: nothing was built, but the gated script is in place.
  expect(r.out).toContain("local build skipped");
  expect(existsSync(join(state, "built"))).toBe(false);
  expect(readFileSync(self, "utf8")).toBe(readFileSync(join(root, "scripts/fork/daily-update"), "utf8"));
  expect(readFileSync(join(state, "script-from"), "utf8").trim()).toBe(`fork/master ${gatedSha}`);
  // Only the script-changed notice: under bash 3.2 a failing command inside $(...)
  // runs the ERR trap in that subshell, which notified "check failed" on a good run.
  const notified = readFileSync(join(home, "notified.log"), "utf8");
  expect(notified).toContain("agent's script changed");
  expect(notified).not.toContain("check failed");
});

// codesign, spctl and xcrun stand in for genuine_devid's checks, as in the
// download-only tests: every STUB_SIGN value here is the fork's Developer ID
// signature; spctl accepts it, and stapler passes (devid), cannot reach
// Apple's CloudKit (stapler-offline), or finds no ticket (stapler-invalid).
function signStubs() {
  stub("codesign", `echo "codesign $*" >> "$HOME/codesign.log"`);
  stub("spctl", `printf '%s: accepted\\nsource=Notarized Developer ID\\n' "$5"`);
  stub("xcrun", `
case "\${STUB_SIGN:-devid}" in
  devid) exit 0 ;;
  stapler-offline) printf 'Processing: %s\\nCloudKit'"'"'s response is inconsistent with expections\\nThe validate action failed! Error 68.\\n' "$3"; exit 68 ;;
  *) printf 'Processing: %s\\n%s does not have a ticket stapled to it.\\n' "$3" "$3"; exit 1 ;;
esac`);
  stub("lsof", `exit 1`);
  stub("ditto", `cp -R "$1" "$2"`);
}

// A build already in the build worktree for fork/master: check goes straight
// to install_bundle (not strict, so rc 2 holds the build instead of refusing).
function builtAndWaiting(): string {
  const app = join(dir, "herdr-app-worktrees/daily/target/browser-dev-webkit/Herdr Dev.app/Contents/MacOS");
  mkdirSync(app, { recursive: true });
  writeFileSync(join(app, "herdr"), "#!/bin/sh\n");
  writeFileSync(join(state, "built"), gatedSha + "\n");
  signStubs();
  return join(home, "Applications/Astrolabe.app");
}

function checkWith(env: Record<string, string>) {
  const r = spawnSync(BASH, [self, "check"], { encoding: "utf8", env: { HOME: home, PATH: process.env.PATH ?? "/usr/bin:/bin", ...env } });
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

test.skipIf(skip)("checkout mode installs a stapler-offline build as is and logs why", () => {
  const daily = builtAndWaiting();
  const r = checkWith({ STUB_SIGN: "stapler-offline" });
  expect(r.code).toBe(0);
  expect(r.out).toContain(`${gatedSha.slice(0, 8)}: stapler validate could not reach Apple (CloudKit); installed on spctl's notarization result`);
  expect(r.out).toContain("(Developer ID signed)");
  expect(readFileSync(join(state, "installed"), "utf8").trim()).toBe(gatedSha);
  expect(existsSync(join(daily, "Contents/MacOS/herdr"))).toBe(true);
  expect(readFileSync(join(home, "codesign.log"), "utf8")).not.toContain("--sign");
});

test.skipIf(skip)("checkout mode holds a build that fails stapler for another reason", () => {
  const daily = builtAndWaiting();
  const r = checkWith({ STUB_SIGN: "stapler-invalid" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("not installed: signed by the fork's Developer ID, but stapler validate fails (exit 1)");
  expect(existsSync(daily)).toBe(false);
  expect(existsSync(join(state, "installed"))).toBe(false);
  expect(readFileSync(join(state, "devid-held"), "utf8").trim()).toBe(gatedSha);
  expect(readFileSync(join(home, "notified.log"), "utf8")).toContain("did not pass its notarization check");
});

// The `herdr-app` command in ~/.local/bin: an install moves a link into the
// pre-rename app to Astrolabe.app and leaves any other link, or none, alone.
function cliLink(target?: string) {
  const bin = join(home, ".local/bin");
  mkdirSync(bin, { recursive: true });
  const link = join(bin, "herdr-app");
  if (target) symlinkSync(target, link);
  return link;
}

test.skipIf(skip)("an install points a herdr-app link into the old app at Astrolabe.app", () => {
  const daily = builtAndWaiting();
  const link = cliLink(join(home, "Applications/Herdr Browser.app/Contents/MacOS/Herdr"));
  const r = checkWith({ STUB_SIGN: "stapler-offline" });
  expect(r.code).toBe(0);
  expect(readlinkSync(link)).toBe(join(daily, "Contents/MacOS/Herdr"));
  expect(r.out).toContain(`pointed ${link} at ${daily}`);
});

test.skipIf(skip)("an install leaves a herdr-app link to another app alone", () => {
  builtAndWaiting();
  const other = join(home, "Applications/Herdr.app/Contents/MacOS/Herdr");
  const link = cliLink(other);
  const r = checkWith({ STUB_SIGN: "stapler-offline" });
  expect(r.code).toBe(0);
  expect(readlinkSync(link)).toBe(other);
  expect(r.out).not.toContain("pointed ");
});

test.skipIf(skip)("an install makes no herdr-app link where none was", () => {
  builtAndWaiting();
  const link = cliLink();
  expect(checkWith({ STUB_SIGN: "stapler-offline" }).code).toBe(0);
  expect(() => lstatSync(link)).toThrow();
});

// A new build while Astrolabe runs: lsof reports it until osascript asks it
// to quit (STUB_NO_QUIT: it never does); ioreg reports STUB_IDLE seconds of no
// input (unset: ioreg fails); open logs what it would open.
function runningApp(idle?: number) {
  const daily = builtAndWaiting();
  stub("lsof", `[ ! -e "$HOME/quit" ] && echo 4242 || exit 1`);
  stub("osascript", `echo "$*" >> "$HOME/notified.log"
case " $* " in *" to quit "*) [ -n "\${STUB_NO_QUIT:-}" ] || touch "$HOME/quit" ;; esac`);
  stub("open", `echo "open $*" >> "$HOME/open.log"`);
  stub("ioreg", idle === undefined ? "exit 1" : `printf '    | |   "HIDIdleTime" = %s\\n' ${idle * 1_000_000_000}`);
  return daily;
}
const readOr = (p: string) => (existsSync(p) ? readFileSync(p, "utf8") : "");

test.skipIf(skip)("an idle Mac restarts a running Astrolabe to install the new build", () => {
  const daily = runningApp(600);
  const r = checkWith({});
  expect(r.code).toBe(0);
  expect(r.out).toContain("has been idle 600s, so it restarts to install it");
  expect(readFileSync(join(state, "installed"), "utf8").trim()).toBe(gatedSha);
  expect(existsSync(join(daily, "Contents/MacOS/herdr"))).toBe(true);
  expect(readOr(join(home, "notified.log"))).toContain("ignoring application responses");
  expect(readOr(join(home, "open.log")).trim()).toBe(`open ${daily}`);
});

test.skipIf(skip)("a Mac in use leaves the running app alone and notifies once", () => {
  const daily = runningApp(30);
  const r = checkWith({});
  expect(r.code).toBe(0);
  expect(r.out).toContain("so it waits (in use: idle 30s of the 300s it waits for)");
  expect(existsSync(daily)).toBe(false);
  expect(existsSync(join(state, "installed"))).toBe(false);
  expect(readOr(join(home, "open.log"))).toBe("");
  const notified = readOr(join(home, "notified.log"));
  expect(notified).not.toContain(" to quit ");
  expect(notified).toContain("installs once the Mac is idle 5 min");
  checkWith({});
  expect(readOr(join(home, "notified.log"))).toBe(notified);
});

test.skipIf(skip)("HERDR_DAILY_IDLE sets how long it waits", () => {
  runningApp(30);
  const r = checkWith({ HERDR_DAILY_IDLE: "20" });
  expect(r.out).toContain("has been idle 30s, so it restarts");
  expect(readFileSync(join(state, "installed"), "utf8").trim()).toBe(gatedSha);
});

test.skipIf(skip)("an unreadable idle time never counts as idle", () => {
  const daily = runningApp();
  const r = checkWith({});
  expect(r.code).toBe(0);
  expect(r.out).toContain("so it waits (could not read the idle time)");
  expect(r.out).not.toContain("check failed");
  expect(existsSync(daily)).toBe(false);
});

test.skipIf(skip)("the no-auto-apply file keeps the old wait-for-a-quit behaviour", () => {
  const daily = runningApp(600);
  writeFileSync(join(state, "no-auto-apply"), "");
  const r = checkWith({});
  expect(r.out).toContain("auto-apply is off");
  expect(existsSync(daily)).toBe(false);
  expect(readOr(join(home, "open.log"))).toBe("");
});

test.skipIf(skip)("a build install_bundle holds restarts the app once, not every check", () => {
  const daily = runningApp(600);
  mkdirSync(join(daily, "Contents/MacOS"), { recursive: true });
  writeFileSync(join(daily, "Contents/MacOS/old"), "");
  const first = checkWith({ STUB_SIGN: "stapler-invalid" });
  expect(first.out).toContain("so it restarts to install it");
  expect(first.out).toContain("not installed: signed by the fork's Developer ID, but stapler validate fails");
  expect(existsSync(join(daily, "Contents/MacOS/old"))).toBe(true);
  expect(existsSync(join(daily, "Contents/MacOS/herdr"))).toBe(false);
  expect(readOr(join(home, "open.log")).trim()).toBe(`open ${daily}`);
  rmSync(join(home, "quit"));  // it opened again: running
  const second = checkWith({ STUB_SIGN: "stapler-invalid" });
  expect(second.out).toContain("so it waits (already restarted once for this build)");
  expect(readOr(join(home, "open.log")).trim().split("\n").length).toBe(1);
  expect(readOr(join(home, "notified.log"))).toContain("It installs when you quit Astrolabe");
});

test.skipIf(skip)("with auto-apply off the notification says it waits for a quit", () => {
  runningApp(30);
  writeFileSync(join(state, "no-auto-apply"), "");
  checkWith({});
  const notified = readOr(join(home, "notified.log"));
  expect(notified).toContain("It installs when you quit Astrolabe");
  expect(notified).not.toContain("once the Mac is idle");
});

test.skipIf(skip)("an app that does not quit is left running and nothing is installed", () => {
  const daily = runningApp(600);
  const r = checkWith({ STUB_NO_QUIT: "1", HERDR_DAILY_QUIT_WAIT: "1" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("did not quit within 1s (a dialog may be open); the next check tries again");
  expect(r.out).not.toContain("check failed");
  expect(existsSync(daily)).toBe(false);
  expect(existsSync(join(state, "installed"))).toBe(false);
  expect(readOr(join(home, "open.log"))).toBe("");
  // A quit that never happened doesn't use up the build's one restart.
  const again = checkWith({ HERDR_DAILY_QUIT_WAIT: "1" });
  expect(again.out).toContain("so it restarts to install it");
  expect(readFileSync(join(state, "installed"), "utf8").trim()).toBe(gatedSha);
});

// browser-daily on (what `daily-update apply` runs) under DRY_RUN: it checks the
// source bundle and prints what it would do, so nothing is copied or opened.
function browserDailyOn(env: Record<string, string>) {
  const bd = join(dir, "bd");
  mkdirSync(join(bd, "scripts"), { recursive: true });
  copyFileSync(join(import.meta.dir, "../browser-daily"), join(bd, "scripts/browser-daily"));
  const app = join(bd, "target/browser-dev-webkit/Herdr Dev.app/Contents/MacOS");
  mkdirSync(app, { recursive: true });
  writeFileSync(join(app, "Herdr"), "#!/bin/sh\n");
  chmodSync(join(app, "Herdr"), 0o755);
  signStubs();
  const r = spawnSync(BASH, [join(bd, "scripts/browser-daily"), "on"], { encoding: "utf8", env: { HOME: home, PATH: `${join(home, ".cargo/bin")}:${process.env.PATH ?? "/usr/bin:/bin"}`, DRY_RUN: "1", ...env } });
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

test.skipIf(skip)("browser-daily on keeps the Developer ID signature when stapler cannot reach Apple", () => {
  const r = browserDailyOn({ STUB_SIGN: "stapler-offline" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("keeping its Developer ID signature");
  expect(r.out).toContain("browser-daily: stapler validate could not reach Apple (CloudKit)");
  expect(r.out).not.toContain("--sign");
});

test.skipIf(skip)("browser-daily on re-signs ad hoc when stapler fails for another reason", () => {
  const r = browserDailyOn({ STUB_SIGN: "stapler-invalid" });
  expect(r.code).toBe(0);
  expect(r.out).toContain("stapler validate fails (exit 1); signing it ad hoc instead");
  expect(r.out).toContain("--sign -");
});

// The CI leg on macos-latest exists for this: if /bin/bash there stops being
// 3.2, the tests above no longer cover what launchd runs.
test.skipIf(process.platform !== "darwin")("on macOS the tests run under /bin/bash 3.2", () => {
  expect(BASH).toBe("/bin/bash");
  expect(execFileSync("/bin/bash", ["-c", "echo $BASH_VERSION"], { encoding: "utf8" })).toMatch(/^3\.2\./);
});
