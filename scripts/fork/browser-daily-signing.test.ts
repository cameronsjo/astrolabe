// FORK(signing): which builds scripts/browser-daily `on` leaves with their
// Developer ID signature (genuine_devid). It runs under DRY_RUN in a temporary
// HOME with stand-ins for codesign, spctl and xcrun, so it prints what it would
// do and copies, signs and opens nothing.
import { afterEach, beforeEach, expect, test } from "bun:test";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
