// FORK(icon): scripts/fork/glass-icon adds the Liquid Glass icon to a built .app,
// or warns and leaves the app alone. `xcrun` and PlistBuddy are stubs on PATH, so
// this runs anywhere; the real actool runs only in the Mac build.
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const skip = process.platform === "win32";
const SCRIPT = join(import.meta.dir, "glass-icon");

let dir: string;
let app: string;
let log: string;

function stub(name: string, body: string) {
  const path = join(dir, "bin", name);
  writeFileSync(path, `#!/bin/sh\n${body}\n`);
  chmodSync(path, 0o755);
  return path;
}

// xcrun that reports actool `major` and, on --compile, writes Assets.car unless told not to.
function xcrun(major: number, writeCar = true, failCompile = false) {
  stub("xcrun", `
echo "DEVELOPER_DIR=\${DEVELOPER_DIR-<unset>}" >> "${log}"
shift
for a in "$@"; do
  if [ "$a" = "--version" ]; then printf '/* com.apple.actool.version */\\nbundle-version: 24411\\nshort-bundle-version: ${major}.1\\n'; exit 0; fi
done
echo "actool $*" >> "${log}"
${failCompile ? `echo "actool: boom" >&2; exit 1` : ""}
${writeCar ? `while [ $# -gt 0 ]; do if [ "$1" = "--compile" ]; then echo car > "$2/Assets.car"; fi; shift; done` : ""}
exit 0`);
}

function run(opts: { appArg?: string; cwd?: string; failAdd?: boolean } = {}) {
  const plistbuddy = stub("PlistBuddy", `echo "plist $*" >> "${log}"
${opts.failAdd ? `case "$*" in *Add*) exit 1 ;; esac` : ""}`);
  return Bun.spawnSync([SCRIPT, opts.appArg ?? app], {
    cwd: opts.cwd,
    env: { PATH: `${join(dir, "bin")}:/usr/bin:/bin`, PLISTBUDDY: plistbuddy, HOME: dir },
    stdout: "pipe",
    stderr: "pipe",
  });
}

const logged = () => (existsSync(log) ? readFileSync(log, "utf8") : "");

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "glass-icon-"));
  mkdirSync(join(dir, "bin"));
  app = join(dir, "Test.app");
  mkdirSync(join(app, "Contents/Resources"), { recursive: true });
  writeFileSync(join(app, "Contents/Info.plist"), "<plist/>");
  log = join(dir, "log");
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

describe.skipIf(skip)("glass-icon", () => {
  test("with Xcode 26 it copies Assets.car and sets CFBundleIconName", () => {
    xcrun(26);
    const r = run();
    expect(r.exitCode).toBe(0);
    expect(readFileSync(join(app, "Contents/Resources/Assets.car"), "utf8")).toBe("car\n");
    expect(logged()).toContain("--app-icon astrolabe");
    expect(logged()).toContain("plist -c Add :CFBundleIconName string astrolabe");
  });

  test("an older Xcode warns and leaves the app alone", () => {
    xcrun(16);
    const r = run();
    expect(r.exitCode).toBe(0);
    expect(r.stderr.toString()).toContain("no Xcode 26 actool found");
    expect(existsSync(join(app, "Contents/Resources/Assets.car"))).toBe(false);
    expect(logged()).not.toContain("plist -c");
  });

  test("no Assets.car from actool sets no CFBundleIconName", () => {
    xcrun(26, false);
    const r = run();
    expect(r.exitCode).toBe(0);
    expect(r.stderr.toString()).toContain("wrote no Assets.car");
    expect(logged()).not.toContain("plist -c");
  });

  test("a path that is not an app bundle is refused", () => {
    xcrun(26);
    rmSync(join(app, "Contents/Info.plist"));
    const r = run();
    expect(r.exitCode).toBe(2);
    expect(r.stderr.toString()).toContain("is not an app bundle");
  });

  test("a relative app path still works after the script changes directory", () => {
    xcrun(26);
    const r = run({ appArg: "Test.app", cwd: dir });
    expect(r.exitCode).toBe(0);
    expect(existsSync(join(app, "Contents/Resources/Assets.car"))).toBe(true);
  });

  test("a failing actool warns, shows its log, and leaves the app alone", () => {
    xcrun(26, true, true);
    const r = run();
    expect(r.exitCode).toBe(0);
    expect(r.stderr.toString()).toContain("actool: boom");
    expect(r.stderr.toString()).toContain("actool failed");
    expect(existsSync(join(app, "Contents/Resources/Assets.car"))).toBe(false);
    expect(logged()).not.toContain("plist -c");
  });

  test("if CFBundleIconName cannot be set, Assets.car is taken out again", () => {
    xcrun(26);
    const r = run({ failAdd: true });
    expect(r.exitCode).toBe(0);
    expect(r.stderr.toString()).toContain("cannot set CFBundleIconName");
    expect(existsSync(join(app, "Contents/Resources/Assets.car"))).toBe(false);
  });

  test("the selected Xcode runs with DEVELOPER_DIR left unset, not empty", () => {
    xcrun(26);
    run();
    expect(logged()).toContain("DEVELOPER_DIR=<unset>");
    expect(logged()).not.toMatch(/DEVELOPER_DIR=\n/);
  });
});
