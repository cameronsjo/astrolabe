// FORK(dev-scratch): a scratch dev run's `hc server stop` must name only the scratch
// session (CAM-2421). `scripts/browser-dev-run` (and `scripts/sandbox`) run `hc`, which
// picks the core it stops from HC_* variables, and a terminal inside Herdr carries the
// real core's. Here `hc` is a stub that records its argv and environment, the bundle
// step is a stub, the app is a program that exits at once, and PATH is the stubs plus
// /usr/bin:/bin, so the real hc cannot be reached. Never run the kept /tmp/hbd.dev: the
// copy of the script has that path replaced, and every run sets FRESH, HBD_ROOT or
// HBD_TMPDIR, so nothing here touches /tmp (a short-parent case uses /var/tmp).
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const skip = process.platform === "win32";
const REPO = join(import.meta.dir, "../..");
const SCRIPT_TEXT = readFileSync(join(REPO, "scripts/browser-dev-run"), "utf8");
const KEPT_HOME = "/tmp/hbd.dev";
// What the launching terminal carries, with values that name nothing real.
const LAUNCHING = {
  HC_SOCKET: "/made-up/core.sock",
  HC_TERMINAL_ID: "t99",
  HC_TERMINAL_SOCKET: "/made-up/terminal.sock",
  HC_SCOPE: "made-up-scope",
  HC_SESSION: "made-up-session",
};
const FOUR = ["HC_SOCKET", "HC_TERMINAL_ID", "HC_TERMINAL_SOCKET", "HC_SCOPE"] as const;

const HC_STUB = `#!/bin/sh
# Records its argv and the HC_* and state variables it started with; touches nothing else.
{
  printf 'ARGV:'
  for a in "$@"; do printf ' [%s]' "$a"; done
  printf '\\n'
  for v in HC_SOCKET HC_TERMINAL_ID HC_TERMINAL_SOCKET HC_SCOPE HC_SESSION XDG_STATE_HOME HERDR_APP_HOME; do
    eval "set_=\\\${$v+set}"
    if [ -n "$set_" ]; then eval "val=\\\${$v}"; printf '%s=%s\\n' "$v" "$val"; else printf '%s=<unset>\\n' "$v"; fi
  done
  printf '%s\\n' '--'
} >> "$HC_STUB_LOG"
printf 'hc-stub-stop-output\\n'
printf 'hc-stub-stop-error\\n' >&2
[ -n "\${HC_STUB_FAIL:-}" ] && exit 1
exit 0
`;
// The test-page port reads as taken, so the script serves nothing.
const LSOF_STUB = "#!/bin/sh\nexit 0\n";
// Leaves a fake app that exits 0 for every argument, so the seed's `status` loop ends at once.
const BUNDLE_STUB = `#!/bin/bash
set -euo pipefail
mkdir -p "$BROWSER_DEV_APP/Contents/MacOS"
printf '#!/bin/sh\\nexit 0\\n' > "$BROWSER_DEV_APP/Contents/MacOS/Herdr"
chmod +x "$BROWSER_DEV_APP/Contents/MacOS/Herdr"
`;

type Call = { argv: string; env: Record<string, string> };

function parseCalls(log: string): Call[] {
  if (!existsSync(log)) return [];
  return readFileSync(log, "utf8").split("--\n").filter(block => block.trim()).map(block => {
    const lines = block.trim().split("\n");
    const env: Record<string, string> = {};
    for (const line of lines.slice(1)) {
      const at = line.indexOf("=");
      env[line.slice(0, at)] = line.slice(at + 1);
    }
    return { argv: lines[0].replace(/^ARGV: ?/, ""), env };
  });
}

let tmp: string;
let stubs: string;
let script: string;
let log: string;

beforeEach(() => {
  tmp = mkdtempSync(join(tmpdir(), "bdr-"));
  stubs = join(tmp, "stubs");
  mkdirSync(stubs);
  mkdirSync(join(tmp, "home"));
  for (const [name, text] of [["hc", HC_STUB], ["lsof", LSOF_STUB]] as const) {
    writeFileSync(join(stubs, name), text);
    chmodSync(join(stubs, name), 0o755);
  }
  // The script cds to its parent's parent: a tree of its own, with a stub bundle step.
  const tree = join(tmp, "tree");
  mkdirSync(join(tree, "scripts"), { recursive: true });
  script = join(tree, "scripts/browser-dev-run");
  writeFileSync(script, SCRIPT_TEXT.replaceAll(KEPT_HOME, join(tmp, "kept-home-never-run", "hbd.dev")));
  writeFileSync(join(tree, "scripts/browser-dev-bundle"), BUNDLE_STUB);
  writeFileSync(join(tree, "Cargo.toml"), 'version = "0.0.0"\n');
  log = join(tmp, "hc.log");
  expect(readFileSync(script, "utf8")).not.toContain(KEPT_HOME);
});

afterEach(() => rmSync(tmp, { recursive: true, force: true }));

// The environment is built from nothing: the real hc and the real home are out of reach.
function env(extra: Record<string, string>): Record<string, string> {
  return { PATH: `${stubs}:/usr/bin:/bin`, HOME: join(tmp, "home"), HC_STUB_LOG: log, ...LAUNCHING, ...extra };
}

function runScript(args: string[], extra: Record<string, string>) {
  const result = Bun.spawnSync(["/bin/bash", script, ...args], { cwd: tmp, env: env(extra), stdin: "ignore", timeout: 20000 });
  return { code: result.exitCode, text: result.stdout.toString() + result.stderr.toString() };
}

// What a FRESH run leaves for --stop: its herdr-app wrapper, written by the same printf the
// script uses, around an app that reads as not running (status exits 1), so quit_app returns.
function scratchCli(root: string, make = false) {
  if (make) mkdirSync(root, { recursive: true });
  const app = join(root, "Herdr Dev.app/Contents/MacOS/Herdr");
  mkdirSync(join(root, "Herdr Dev.app/Contents/MacOS"), { recursive: true });
  writeFileSync(app, "#!/bin/sh\nexit 1\n");
  chmodSync(app, 0o755);
  const made = Bun.spawnSync(["/bin/bash", "-c", `printf '#!/bin/bash\\nHERDR_APP_HOME=%q exec %q "$@"\\n' "$1" "$2" > "$3"; chmod +x "$3"`, "_", join(root, "home"), app, join(root, "herdr-app")], { stdin: "ignore" });
  expect(made.exitCode).toBe(0);
}

function scratchRoots(parent: string): string[] {
  return readdirSync(parent).filter(name => name.startsWith("hbd.")).map(name => join(parent, name));
}

// The stop call carries nothing of the launching terminal and only the scratch session.
function expectOnlyScratch(calls: Call[], root: string, session: string) {
  expect(calls.length).toBe(1);
  expect(calls[0].argv).toBe("[server] [stop]");
  for (const name of FOUR) expect(calls[0].env[name]).toBe("<unset>");
  expect(calls[0].env.HC_SESSION).toBe(session);
  expect(calls[0].env.XDG_STATE_HOME).toBe(join(root, "state"));
  expect(JSON.stringify(calls[0].env)).not.toContain("made-up");
}

describe.skipIf(skip)("scripts/browser-dev-run clears the launching terminal's HC_* variables", () => {
  test("positive control: the hc stub records argv and environment", () => {
    const result = Bun.spawnSync([join(stubs, "hc"), "server", "stop"], { env: { PATH: "/usr/bin:/bin", HC_STUB_LOG: log, HC_SCOPE: "control-value" }, stdin: "ignore" });
    expect(result.exitCode).toBe(0);
    const calls = parseCalls(log);
    expect(calls.length).toBe(1);
    expect(calls[0].argv).toBe("[server] [stop]");
    expect(calls[0].env.HC_SCOPE).toBe("control-value");
    expect(calls[0].env.HC_SOCKET).toBe("<unset>");
  }, 20000);

  test("a FRESH run's exit step names only the scratch session", () => {
    const parent = join(tmp, "roots");
    mkdirSync(parent);
    const result = runScript([], { FRESH: "1", HBD_TMPDIR: parent });
    expect(result.code).toBe(0);
    const roots = scratchRoots(parent);
    expect(roots.length).toBe(1);
    expectOnlyScratch(parseCalls(log), roots[0], "hbd-" + roots[0].split(".").pop());
    // The stop's own output stays in the run's log (it was sent to /dev/null before).
    expect(readFileSync(join(roots[0], "app.log"), "utf8")).toContain("hc-stub-stop-output");
  }, 20000);

  // CAM-2544: the trap appends the stop's output and errors to the log file itself
  // (`>> "$5" 2>&1`), never down the pipe to tee, which Ctrl-C can kill first. In the
  // foreground everything else reaches the terminal through tee, so a stop line on the
  // script's own stdout or stderr means the redirect is gone or narrowed.
  test("a FRESH run's exit trap writes the stop's output to the log file, not the pipe", () => {
    const parent = join(tmp, "roots");
    mkdirSync(parent);
    const result = runScript([], { FRESH: "1", HBD_TMPDIR: parent });
    expect(result.code).toBe(0);
    const roots = scratchRoots(parent);
    expect(roots.length).toBe(1);
    expect(parseCalls(log).length).toBe(1);
    // Positive control: the pipe to tee carries the run's own lines.
    expect(result.text).toContain("home: ");
    const appLog = readFileSync(join(roots[0], "app.log"), "utf8");
    for (const line of ["hc-stub-stop-output", "hc-stub-stop-error"]) {
      expect(appLog).toContain(line);
      expect(result.text).not.toContain(line);
    }
  }, 20000);

  test("--stop on a named scratch root names only that root's session", () => {
    const root = join(tmp, "hbd.abc123");
    mkdirSync(root);
    scratchCli(root);
    const result = runScript(["--stop"], { HBD_ROOT: root });
    expect(result.code).toBe(0);
    expectOnlyScratch(parseCalls(log), root, "hbd-abc123");
  }, 20000);

  test("--stop accepts a root typed with a trailing slash", () => {
    const root = join(tmp, "hbd.slash1");
    mkdirSync(root);
    scratchCli(root);
    const result = runScript(["--stop"], { HBD_ROOT: root + "/" });
    expect(result.code).toBe(0);
    expectOnlyScratch(parseCalls(log), root, "hbd-slash1");
  }, 20000);

  // CAM-2544: --stop runs <root>/herdr-app, so only the wrapper a FRESH run writes may run.
  test("--stop refuses a root with no herdr-app, or one this script did not write", () => {
    const marker = join(tmp, "ran-a-stranger");
    const cases: [string, (root: string) => void][] = [
      ["hbd.none01", () => {}],
      ["hbd.other1", root => {
        writeFileSync(join(root, "herdr-app"), `#!/bin/sh\ntouch '${marker}'\n`);
        chmodSync(join(root, "herdr-app"), 0o755);
      }],
      ["hbd.edit01", root => {
        scratchCli(root);
        writeFileSync(join(root, "herdr-app"), readFileSync(join(root, "herdr-app"), "utf8") + `touch '${marker}'\n`);
      }],
      ["hbd.noapp1", root => {
        scratchCli(root);
        rmSync(join(root, "Herdr Dev.app"), { recursive: true });
      }],
      // Another root's wrapper, whose app is there: it names a different folder.
      ["hbd.copy01", root => {
        const other = join(tmp, "hbd.orig01");
        mkdirSync(other);
        scratchCli(other);
        cpSync(join(other, "herdr-app"), join(root, "herdr-app"));
      }],
    ];
    for (const [name, setUp] of cases) {
      const root = join(tmp, name);
      mkdirSync(root);
      setUp(root);
      const result = runScript(["--stop"], { HBD_ROOT: root });
      expect(result.code).toBe(2);
      expect(result.text).toContain("holds no herdr-app");
      expect(result.text).not.toContain("stopped the dev app");
      // The refusal hands over the scratch-environment stop it did not run.
      expect(result.text).toContain(`env -u HC_SOCKET -u HC_TERMINAL_ID -u HC_TERMINAL_SOCKET -u HC_SCOPE HC_SESSION=hbd-${name.slice(4)} XDG_STATE_HOME=${join(root, "state")} hc server stop`);
    }
    expect(existsSync(marker)).toBe(false);
    expect(parseCalls(log).length).toBe(0);
  }, 20000);

  // The wrapper names the root as mktemp spelled it; --stop takes any spelling of that folder.
  test("--stop accepts a root the wrapper spells differently (a doubled slash, a symlinked parent)", () => {
    // A real FRESH run under HBD_TMPDIR with a trailing slash writes `<parent>//hbd.X` into its wrapper.
    const parent = join(tmp, "roots");
    mkdirSync(parent);
    expect(runScript([], { FRESH: "1", HBD_TMPDIR: parent + "/" }).code).toBe(0);
    const [root] = scratchRoots(parent);
    expect(readFileSync(join(root, "herdr-app"), "utf8")).toContain(parent + "//hbd.");
    // Its app now reads as quit, so --stop goes straight to the core.
    writeFileSync(join(root, "Herdr Dev.app/Contents/MacOS/Herdr"), "#!/bin/sh\nexit 1\n");
    rmSync(log, { force: true });
    const result = runScript(["--stop"], { HBD_ROOT: root });
    expect(result.text).not.toContain("holds no herdr-app");
    expect(result.code).toBe(0);
    expectOnlyScratch(parseCalls(log), root, "hbd-" + root.split(".").pop());

    // Written through a symlinked parent (/tmp on macOS), stopped by the real path (/private/tmp).
    const real = join(tmp, "real");
    mkdirSync(real);
    symlinkSync(real, join(tmp, "link"));
    scratchCli(join(tmp, "link", "hbd.link01"), true);
    rmSync(log, { force: true });
    const linked = runScript(["--stop"], { HBD_ROOT: join(real, "hbd.link01") });
    expect(linked.text).not.toContain("holds no herdr-app");
    expect(linked.code).toBe(0);
    expectOnlyScratch(parseCalls(log), join(real, "hbd.link01"), "hbd-link01");
  }, 20000);

  test("--stop reports a failed stop and does not claim success", () => {
    const root = join(tmp, "hbd.fails1");
    mkdirSync(root);
    scratchCli(root);
    const result = runScript(["--stop"], { HBD_ROOT: root, HC_STUB_FAIL: "1" });
    expect(result.code).toBe(1);
    expect(result.text).toContain("failed");
    expect(result.text).not.toContain("stopped the dev app");
  }, 20000);

  test("HBD_ROOT and HBD_TMPDIR must be absolute", () => {
    mkdirSync(join(tmp, "hbd.rel1"));
    expect(runScript(["--stop"], { HBD_ROOT: "hbd.rel1" }).code).toBe(2);
    expect(runScript([], { FRESH: "1", HBD_TMPDIR: "relative/parent" }).code).toBe(2);
    expect(parseCalls(log).length).toBe(0);
  }, 20000);

  test("HBD_ROOT is refused unless it names an existing hbd.* folder and --stop", () => {
    const other = join(tmp, "not-a-scratch-root");
    mkdirSync(other);
    for (const [args, extra] of [
      [["--stop"], { HBD_ROOT: other }],
      [["--stop"], { HBD_ROOT: join(tmp, "hbd.missing") }],
      [[], { HBD_ROOT: join(tmp, "hbd.xyz789") }],
    ] as const) {
      mkdirSync(join(tmp, "hbd.xyz789"), { recursive: true });
      const result = runScript([...args], { ...extra });
      expect(result.code).toBe(2);
      expect(result.text).toContain("HBD_ROOT");
    }
    expect(parseCalls(log).length).toBe(0);
  }, 20000);

  test("a FRESH root is made under HBD_TMPDIR", () => {
    const parent = join(tmp, "elsewhere");
    mkdirSync(parent);
    expect(runScript([], { FRESH: "1", HBD_TMPDIR: parent }).code).toBe(0);
    expect(scratchRoots(parent).length).toBe(1);
  }, 20000);

  test("a root over 43 bytes warns about hc's socket path and the run goes on", () => {
    const parent = join(tmp, "x".repeat(40));
    mkdirSync(parent);
    const result = runScript([], { FRESH: "1", HBD_TMPDIR: parent });
    expect(result.code).toBe(0);
    expect(result.text).toContain("warning");
    expect(result.text).toContain("103");
    expect(parseCalls(log).length).toBe(1);
  }, 20000);

  // The only case that may assert silence: the other roots sit under the test's own long folder.
  test("a short root does not warn", () => {
    let parent: string;
    try { parent = mkdtempSync("/var/tmp/hbt-"); } catch { return; }
    try {
      const result = runScript([], { FRESH: "1", HBD_TMPDIR: parent });
      expect(result.code).toBe(0);
      expect(result.text).not.toContain("warning");
    } finally {
      rmSync(parent, { recursive: true, force: true });
    }
  }, 20000);

  // Covers this repo's sources only: hc's own binary reads more HC_ names (timeouts, install flags),
  // none of which was found to pick a core. Its order is HC_SOCKET, the config's socket key, then HC_SESSION.
  test("every HC_ name this repo's sources mention is cleared or reviewed as picking no core", () => {
    const cleared = /^unset (HC_[A-Z_ ]+)$/m.exec(SCRIPT_TEXT)?.[1].split(" ") ?? [];
    for (const name of [...FOUR, "HC_SESSION"]) expect(cleared).toContain(name);
    const found = Bun.spawnSync(["git", "grep", "-ohE", "HC_[A-Z_]+", "--", "src", "scripts", "tests", "defaults", ":(exclude)scripts/fork/browser-dev-run.test.ts"], { cwd: REPO, stdin: "ignore" });
    const names = new Set(found.stdout.toString().split("\n").filter(Boolean));
    // Positive control: the search sees a name the sources certainly use.
    expect(names.has("HC_TERMINAL_ID")).toBe(true);
    const picksNoCore = new Set(["HC_BUNDLE_ONLY", "HC_INSTALL_DIR", "HC_IS_THE_CORE", "HC_VERSION"]);
    const unclassified = [...names].filter(name => !cleared.includes(name) && !picksNoCore.has(name));
    expect(unclassified).toEqual([]);
  }, 20000);
});

describe.skipIf(skip)("scripts/sandbox clears them too", () => {
  test("down names only the sandbox's session", () => {
    const name = `bdr-test-${process.pid}-${Date.now()}`;
    expect(name).toMatch(/^bdr-test-/);
    const root = `/var/tmp/herdr-app-${name}`;
    expect(existsSync(root)).toBe(false);
    const result = Bun.spawnSync(["/bin/bash", join(REPO, "scripts/sandbox"), "down"], { cwd: tmp, env: env({ HERDR_APP_SANDBOX: name }), stdin: "ignore", timeout: 20000 });
    expect(result.exitCode).toBe(0);
    expectOnlyScratch(parseCalls(log), root, `herdr-app-${name}`);
  }, 20000);
});
