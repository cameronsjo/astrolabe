// FORK(signing): which builds scripts/browser-daily `on` leaves with their
// Developer ID signature (genuine_devid). It runs under DRY_RUN in a temporary
// HOME with stand-ins for codesign, spctl and xcrun, so it prints what it would
// do and copies, signs and opens nothing.
import { afterEach, beforeEach, expect, test } from "bun:test";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { execFileSync, spawnSync } from "node:child_process";

const BASH = existsSync("/bin/bash") ? "/bin/bash" : "bash";
const skip = process.platform === "win32";

let dir = "", home = "";

function stub(name: string, body: string) {
  const p = join(home, ".cargo/bin", name);
  writeFileSync(p, `#!/bin/bash\n${body}\n`);
  chmodSync(p, 0o755);
}

// STUB_SIGN picks what the three checks answer. "adhoc" fails codesign; every
// other value has the fork's signature, and one spctl or stapler condition
// fails at a time, so each is pinned on its own.
function signStubs() {
  stub("codesign", `echo "codesign $*" >> "$HOME/codesign.log"
[ "\${STUB_SIGN:-devid}" != adhoc ]`);
  // spctl -a -t exec -vv <app>: the app is $5.
  stub("spctl", `
case "\${STUB_SIGN:-devid}" in
  devid|stapler-*) printf '%s: accepted\\nsource=Notarized Developer ID\\n' "$5" ;;
  spctl-exit0-rejected) printf '%s: rejected\\nsource=Notarized Developer ID\\n' "$5" ;;
  spctl-exit3-accepted) printf '%s: accepted\\nsource=Notarized Developer ID\\n' "$5"; exit 3 ;;
  spctl-other-source) printf '%s: accepted\\nsource=Unnotarized Developer ID\\n' "$5" ;;
  *) echo rejected; exit 3 ;;
esac`);
  // xcrun stapler validate <app>. stapler-offline is the failure herdr-app#84
  // saw on a network that blocks Apple's CloudKit.
  stub("xcrun", `
case "\${STUB_SIGN:-devid}" in
  devid) exit 0 ;;
  stapler-offline) printf 'Processing: %s\\nCloudKit'"'"'s response is inconsistent with expections\\nThe validate action failed! Error 68.\\n' "$3"; exit 68 ;;
  stapler-cloudkit-exit1) printf 'Processing: %s\\nCloudKit'"'"'s response is inconsistent with expections\\n' "$3"; exit 1 ;;
  stapler-other-68) printf 'Processing: %s\\nsome other stapler failure\\n' "$3"; exit 68 ;;
  *) printf 'Processing: %s\\n%s does not have a ticket stapled to it.\\n' "$3" "$3"; exit 1 ;;
esac`);
  stub("lsof", `exit 1`);
}

beforeEach(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "bd-signing-"));
  home = join(dir, "home");
  mkdirSync(join(home, ".cargo/bin"), { recursive: true });
});

afterEach(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

// The script checks the source bundle under DRY_RUN.
function on(sign: string) {
  const repo = join(dir, "repo");
  mkdirSync(join(repo, "scripts"), { recursive: true });
  copyFileSync(join(import.meta.dir, "../browser-daily"), join(repo, "scripts/browser-daily"));
  const app = join(repo, "target/browser-dev-webkit/Herdr Dev.app/Contents/MacOS");
  mkdirSync(app, { recursive: true });
  writeFileSync(join(app, "Herdr"), "#!/bin/sh\n");
  chmodSync(join(app, "Herdr"), 0o755);
  signStubs();
  const env = { HOME: home, PATH: `${join(home, ".cargo/bin")}:${process.env.PATH ?? "/usr/bin:/bin"}`, DRY_RUN: "1", STUB_SIGN: sign };
  const r = spawnSync(BASH, [join(repo, "scripts/browser-daily"), "on"], { encoding: "utf8", env });
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? "") };
}

test.skipIf(skip)("a notarized, stapled build keeps its Developer ID signature, checked against the fork's team and bundle id", () => {
  const r = on("devid");
  expect(r.code).toBe(0);
  expect(r.out).toContain("keeping its Developer ID signature");
  expect(r.out).not.toContain("--sign");
  expect(r.out).toContain("env -u GH_TOKEN -u GITHUB_TOKEN -u GH_HOST -u GH_CONFIG_DIR open -n ");
  expect(readFileSync(join(home, "codesign.log"), "utf8")).toContain(
    'certificate leaf[subject.OU] = "5H883FMW6H" and identifier "com.artificermade.astrolabe"',
  );
});

test.skipIf(skip)("the signature is kept when stapler cannot reach Apple, and the script says so", () => {
  const r = on("stapler-offline");
  expect(r.code).toBe(0);
  expect(r.out).toContain("keeping its Developer ID signature");
  expect(r.out).toContain("browser-daily: stapler validate could not reach Apple (CloudKit)");
  expect(r.out).not.toContain("--sign");
});

test.skipIf(skip)("a build without the fork's signature is signed ad hoc", () => {
  const r = on("adhoc");
  expect(r.code).toBe(0);
  expect(r.out).not.toContain("keeping its Developer ID signature");
  expect(r.out).toContain("--sign -");
});

for (const [sign, why] of [
  ["spctl-exit0-rejected", "spctl does not accept it as notarized"],
  ["spctl-exit3-accepted", "spctl does not accept it as notarized"],
  ["spctl-other-source", "spctl does not accept it as notarized"],
  ["stapler-cloudkit-exit1", "stapler validate fails (exit 1)"],
  ["stapler-other-68", "stapler validate fails (exit 68)"],
  ["stapler-invalid", "stapler validate fails (exit 1)"],
] as const) {
  test.skipIf(skip)(`${sign}: signed ad hoc, with the reason`, () => {
    const r = on(sign);
    expect(r.code).toBe(0);
    expect(r.out).toContain(why);
    expect(r.out).not.toContain("keeping its Developer ID signature");
    expect(r.out).toContain("--sign -");
  });
}

// The CI leg on macos-latest exists for this: if /bin/bash there stops being
// 3.2, these tests no longer cover the shell macOS ships.
test.skipIf(process.platform !== "darwin")("on macOS the tests run under /bin/bash 3.2", () => {
  expect(BASH).toBe("/bin/bash");
  expect(execFileSync("/bin/bash", ["-c", "echo $BASH_VERSION"], { encoding: "utf8" })).toMatch(/^3\.2\./);
});

// FORK(app-install): browser-daily on --signed <app>, run for real in the
// temporary HOME. The installed app logs app.quit; lsof says it runs until then.
function onSigned(sign: string, setup: { lsof?: string; args?: string[]; run?: string[]; env?: Record<string, string>; mv?: string; files?: () => void; open?: string; newApp?: string } = {}) {
  const repo = join(dir, "repo");
  mkdirSync(join(repo, "scripts"), { recursive: true });
  copyFileSync(join(import.meta.dir, "../browser-daily"), join(repo, "scripts/browser-daily"));
  const app = (at: string, name: string) => {
    mkdirSync(join(at, "Contents/MacOS"), { recursive: true });
    writeFileSync(join(at, "Contents/MacOS/Herdr"), "#!/bin/bash\n# " + name + "\necho \"" + name + " $*\" >> \"$HOME/app.log\"\n[ \"$2\" != app.quit ] || touch \"$HOME/quit\"\n");
    chmodSync(join(at, "Contents/MacOS/Herdr"), 0o755);
  };
  const installed = join(home, "Applications/Astrolabe.app"), next = join(dir, "next/Herdr.app");
  app(installed, "old");
  app(next, "new");
  if (setup.newApp) writeFileSync(join(next, "Contents/MacOS/Herdr"), "#!/bin/bash\n# new\n" + setup.newApp + "\n");
  signStubs();
  stub("ditto", 'cp -R "$1" "$2"');
  stub("open", setup.open ?? 'echo "open $*" >> "$HOME/app.log"');
  stub("lsof", setup.lsof ?? '[ ! -e "$HOME/quit" ] && [[ "$*" == *Astrolabe.app* ]] && echo 123');
  stub("ps", "exit 0");
  stub("sleep", "exit 0");
  // macOS `defaults` ignores HOME: the real one would change this Mac's own app.
  stub("defaults", 'echo "defaults $*" >> "$HOME/app.log"');
  if (setup.mv) stub("mv", setup.mv);
  setup.files?.();
  const env = { HOME: home, PATH: join(home, ".cargo/bin") + ":" + (process.env.PATH ?? "/usr/bin:/bin"), STUB_SIGN: sign };
  const r = spawnSync(BASH, [join(repo, "scripts/browser-daily"), ...(setup.run ?? ["on", "--signed", ...(setup.args ?? [next])])], { encoding: "utf8", env: { ...env, ...setup.env } });
  const read = (p: string) => (existsSync(p) ? readFileSync(p, "utf8") : "");
  return {
    code: r.status, out: (r.stdout ?? "") + (r.stderr ?? ""), log: read(join(home, "app.log")), codesign: read(join(home, "codesign.log")),
    installed: read(join(installed, "Contents/MacOS/Herdr")).includes("# new") ? "new" : existsSync(installed) ? "old" : "none",
    left: readdirSync(join(home, "Applications")).filter((n) => n !== "Astrolabe.app"),
  };
}

test.skipIf(skip)("on --signed checks the copy, then quits, swaps and opens it", () => {
  const r = onSigned("devid");
  expect(r.code).toBe(0);
  expect(r.installed).toBe("new");
  expect(r.left).toEqual([]);
  expect(r.log.split("\n")[0]).toBe("old do app.quit");
  expect(r.log).toContain("open -n " + join(home, "Applications/Astrolabe.app"));
  expect(r.codesign).toContain("Astrolabe.app.signed-new.noindex");
});

// adhoc is genuine_devid 1, the others 2.
for (const sign of ["adhoc", "spctl-exit3-accepted", "stapler-invalid"])
  test.skipIf(skip)("on --signed refuses before quitting anything, and never signs: " + sign, () => {
    const r = onSigned(sign);
    expect(r.code).toBe(1);
    expect(r.out).toContain("nothing changed");
    expect(r.installed).toBe("old");
    expect(r.left).toEqual([]);
    expect(r.log).toBe("");
    expect(r.codesign).not.toContain("--force");
    expect(r.codesign).not.toContain("--sign");
  });

test.skipIf(skip)("on --signed leaves the installed app when it will not quit", () => {
  const r = onSigned("devid", { lsof: "echo 123" });
  expect(r.code).toBe(1);
  expect(r.out).toContain("quit it yourself");
  expect(r.installed).toBe("old");
});

test.skipIf(skip)("on --signed puts the old app back when the new one can't be moved in", () => {
  const r = onSigned("devid", { mv: '[[ "$1" != *signed-new* ]] || exit 1\nexec /bin/mv "$@"' });
  expect(r.code).toBe(1);
  expect(r.out).toContain("the old one is back");
  expect(r.installed).toBe("old");
});

// After the swap: each failure says that the new app is in and where the old one is.
for (const [what, setup, says] of [
  ["macOS will not open the new app", { open: "exit 1" }, "macOS would not open it"],
  ["the new app's window never answers", { newApp: '[ "$1" != ls ]' }, "didn't answer within 20 s"],
] as const)
  test.skipIf(skip)("on --signed says where both apps are when " + what, () => {
    const r = onSigned("devid", setup);
    expect(r.code).toBe(1);
    expect(r.out).toContain(says);
    expect(r.out).toContain("the new app is installed");
    expect(r.out).toContain("the one it replaced is still at " + join(home, "Applications/Astrolabe.app.signed-old.noindex"));
    expect(r.installed).toBe("new");
    expect(r.left).toEqual(["Astrolabe.app.signed-old.noindex"]);
  });

test.skipIf(skip)("on --signed still succeeds when only the agent-browser setup fails", () => {
  const r = onSigned("devid", { newApp: '[ "$2" != browser.agent_browser_setup ]' });
  expect(r.code).toBe(0);
  expect(r.out).toContain("only the agent-browser setup failed");
  expect(r.installed).toBe("new");
  expect(r.left).toEqual([]);
});

test.skipIf(skip)("on --signed says the everyday app is closed when stock Herdr will not quit", () => {
  const r = onSigned("devid", { lsof: '[[ "$*" == */Applications/Herdr.app* || ! -e "$HOME/quit" ]] && echo 123' });
  expect(r.code).toBe(1);
  expect(r.out).toContain("Astrolabe.app is closed and unchanged");
  expect(r.installed).toBe("old");
});

test.skipIf(skip)("on --signed clears a build the updater staged, which would offer to undo a roll back", () => {
  const staged = join(home, "Applications/Astrolabe.app.new.noindex"), receipt = join(home, "Applications/Astrolabe.app.new.json.noindex");
  const files = () => { mkdirSync(staged); writeFileSync(receipt, "{}"); };
  expect(onSigned("devid", { files }).left).toEqual([]);
});

test.skipIf(skip)("on --signed leaves the staged build alone when it refuses", () => {
  const files = () => mkdirSync(join(home, "Applications/Astrolabe.app.new.noindex"));
  expect(onSigned("adhoc", { files }).left).toEqual(["Astrolabe.app.new.noindex"]);
});

test.skipIf(skip)("on --signed puts back the app a dead run left aside, before anything else", () => {
  const apps = join(home, "Applications");
  const files = () => renameSync(join(apps, "Astrolabe.app"), join(apps, "Astrolabe.app.signed-old.noindex"));
  const r = onSigned("adhoc", { files });
  expect(r.code).toBe(1);
  expect(r.installed).toBe("old");
  expect(r.left).toEqual([]);
});

test.skipIf(skip)("on --signed keeps the caller's GitHub token out of the app", () => {
  const r = onSigned("devid", { env: { GH_TOKEN: "t", GH_HOST: "h" }, open: 'echo "token=[$GH_TOKEN] host=[$GH_HOST]" >> "$HOME/app.log"' });
  expect(r.code).toBe(0);
  expect(r.log).toContain("token=[] host=[]");
});

test.skipIf(skip)("on --signed says nothing was quit when a left-aside app can't be put back", () => {
  const apps = join(home, "Applications");
  const files = () => renameSync(join(apps, "Astrolabe.app"), join(apps, "Astrolabe.app.signed-old.noindex"));
  const r = onSigned("devid", { files, mv: "exit 1" });
  expect(r.code).toBe(1);
  expect(r.out).toContain("nothing was quit");
  expect(r.left).toEqual(["Astrolabe.app.signed-old.noindex"]);
});

test.skipIf(skip)("uninstall also removes what a failed switch left behind", () => {
  const files = () => { for (const n of ["old", "new"]) mkdirSync(join(home, "Applications/Astrolabe.app.signed-" + n + ".noindex")); };
  const r = onSigned("devid", { run: ["uninstall"], files });
  expect(r.code).toBe(0);
  expect(r.installed).toBe("none");
  expect(r.log).toContain("defaults delete com.artificermade.astrolabe"); // the stand-in got it
  expect(r.left).toEqual([]);
});

test.skipIf(skip)("on --signed needs exactly one app that exists", () => {
  expect(onSigned("devid", { args: [] }).code).toBe(2);
  const r = onSigned("devid", { args: [join(dir, "missing.app")] });
  expect(r.code).toBe(1);
  expect(r.log).toBe("");
  expect(r.installed).toBe("old");
});
