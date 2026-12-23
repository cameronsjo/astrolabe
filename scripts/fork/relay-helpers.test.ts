// FORK(astrolabe): scripts/fork/mac-sign signs the relay helpers in
// Contents/Helpers before the app, and scripts/fork/verify-helpers (run by
// fork-mac-build.yml's sign job) refuses any helper that is not Developer ID
// signed by the fork's team with its own identifier, hardened runtime and no
// entitlements. The fixtures are copies of /usr/bin/true: real Mach-O files
// that codesign re-signs ad hoc. macOS only (codesign).
import { test, expect, beforeEach, afterEach } from "bun:test";
import { mkdtempSync, mkdirSync, writeFileSync, copyFileSync, chmodSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const skip = process.platform !== "darwin";
const ROOT = join(import.meta.dir, "../..");
const MAC_SIGN = join(ROOT, "scripts/fork/mac-sign");
const VERIFY = join(ROOT, "scripts/fork/verify-helpers");
const HELPERS = ["astrolabe-relay", "astrolabe-ctl", "astrolabe-hook"];
let dir = "";

beforeEach(() => {
  if (skip) return;
  dir = mkdtempSync(join(tmpdir(), "relay-helpers-"));
});
afterEach(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

function sh(cmd: string, args: string[], env: Record<string, string> = {}) {
  const r = spawnSync(cmd, args, { encoding: "utf8", env: { PATH: process.env.PATH ?? "/usr/bin:/bin", ...env } });
  return { code: r.status, out: (r.stdout ?? "") + (r.stderr ?? ""), stdout: r.stdout ?? "" };
}

function helpersDir(): string {
  const h = join(dir, "Helpers");
  mkdirSync(h);
  for (const name of HELPERS) {
    copyFileSync("/usr/bin/true", join(h, name));
    chmodSync(join(h, name), 0o755);
  }
  return h;
}

// A minimal app bundle with an executable and the three helpers.
function app(): string {
  const a = join(dir, "Test.app");
  mkdirSync(join(a, "Contents/MacOS"), { recursive: true });
  copyFileSync("/usr/bin/true", join(a, "Contents/MacOS/Test"));
  chmodSync(join(a, "Contents/MacOS/Test"), 0o755);
  writeFileSync(
    join(a, "Contents/Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.example.test</string>
<key>CFBundleExecutable</key><string>Test</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
`,
  );
  mkdirSync(join(a, "Contents/Helpers"));
  for (const name of HELPERS) {
    copyFileSync("/usr/bin/true", join(a, "Contents/Helpers", name));
    chmodSync(join(a, "Contents/Helpers", name), 0o755);
  }
  return a;
}

// mac-sign's ad hoc path: no certificate in the environment.
const adHocEnv = { APPLE_CERTIFICATE_P12: "", APPLE_CERTIFICATE_PASSWORD: "" };

test.skipIf(skip)("mac-sign ad hoc: each helper gets its own identifier, hardened runtime and no entitlements; the app seals them", () => {
  const a = app();
  const r = sh("bash", [MAC_SIGN, a], adHocEnv);
  expect(r.code).toBe(0);
  for (const name of HELPERS) {
    const f = join(a, "Contents/Helpers", name);
    const info = sh("codesign", ["-dvv", f]);
    expect(info.code).toBe(0);
    expect(info.out).toContain(`Identifier=${name}\n`);
    expect(info.out).toContain("Signature=adhoc");
    expect(info.out).toMatch(/flags=0x[0-9a-f]+\([^)]*runtime/);
    const ents = sh("codesign", ["-d", "--entitlements", "-", "--xml", f]);
    expect(ents.code).toBe(0);
    expect(ents.stdout).toBe("");
  }
  expect(sh("codesign", ["--verify", "--deep", "--strict", a]).code).toBe(0);
  // The app's seal covers the helpers: changing one breaks the app's signature.
  writeFileSync(join(a, "Contents/Helpers/astrolabe-hook"), "changed");
  expect(sh("codesign", ["--verify", "--deep", "--strict", a]).code).not.toBe(0);
});

test.skipIf(skip)("mac-sign refuses a symlink in Contents/Helpers", () => {
  const a = app();
  rmSync(join(a, "Contents/Helpers/astrolabe-hook"));
  symlinkSync("/usr/bin/true", join(a, "Contents/Helpers/astrolabe-hook"));
  const r = sh("bash", [MAC_SIGN, a], adHocEnv);
  expect(r.code).not.toBe(0);
  expect(r.out).toContain("astrolabe-hook is not a regular file");
});

test.skipIf(skip)("mac-sign without a Helpers folder signs the app as before", () => {
  const a = app();
  rmSync(join(a, "Contents/Helpers"), { recursive: true });
  expect(sh("bash", [MAC_SIGN, a], adHocEnv).code).toBe(0);
  expect(sh("codesign", ["--verify", "--deep", "--strict", a]).code).toBe(0);
});

test.skipIf(skip)("verify-helpers refuses ad hoc signed helpers (the staged break of the sign job's check)", () => {
  const h = helpersDir();
  for (const name of HELPERS) {
    expect(sh("codesign", ["-s", "-", "-f", "--options", "runtime", "--identifier", name, join(h, name)]).code).toBe(0);
  }
  const r = sh("bash", [VERIFY, h]);
  expect(r.code).toBe(1);
  expect(r.out).toContain("astrolabe-relay does not satisfy the requirement");
  expect(r.out).not.toContain(" ok (");
});

test.skipIf(skip)("verify-helpers refuses Apple's own signature (right anchor, wrong team and identifier)", () => {
  const h = helpersDir();
  const r = sh("bash", [VERIFY, h]);
  expect(r.code).toBe(1);
  expect(r.out).toContain("astrolabe-relay does not satisfy the requirement");
});

// A codesign stand-in, so the checks after the requirement can be driven both
// ways: it passes --verify and prints the flags and entitlements it is given.
function stubCodesign(flags: string, ents: string): Record<string, string> {
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(dir, "ents.txt"), ents);
  writeFileSync(
    join(bin, "codesign"),
    `#!/bin/bash
printf '%s\\n' "$*" >> "${join(dir, "calls")}"
case $1 in
  --verify) exit 0 ;;
  -dvv) echo "CodeDirectory v=20500 size=1 flags=${flags} hashes=1+1 location=embedded"; exit 0 ;;
  -d) cat "${join(dir, "ents.txt")}"; exit 0 ;;
esac
exit 3
`,
  );
  chmodSync(join(bin, "codesign"), 0o755);
  return { PATH: `${bin}:${process.env.PATH ?? "/usr/bin:/bin"}` };
}

test.skipIf(skip)("verify-helpers passes helpers that meet every check (stand-in codesign), and pins team and identifier per helper", () => {
  const h = helpersDir();
  const r = sh("bash", [VERIFY, h], stubCodesign("0x10000(runtime)", ""));
  expect(r.code).toBe(0);
  for (const name of HELPERS) expect(r.out).toContain(`verify-helpers: ${name} ok`);
  const calls = require("node:fs").readFileSync(join(dir, "calls"), "utf8");
  for (const name of HELPERS) {
    expect(calls).toContain(
      `--verify --strict -R =anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = "5H883FMW6H" and identifier "${name}" ${join(h, name)}`,
    );
  }
});

test.skipIf(skip)("verify-helpers refuses a helper with entitlements", () => {
  const h = helpersDir();
  const r = sh("bash", [VERIFY, h], stubCodesign("0x10000(runtime)", "<plist><dict><key>com.apple.security.cs.allow-jit</key><true/></dict></plist>"));
  expect(r.code).toBe(1);
  expect(r.out).toContain("astrolabe-relay carries entitlements");
});

test.skipIf(skip)("verify-helpers refuses a helper without hardened runtime", () => {
  const h = helpersDir();
  const r = sh("bash", [VERIFY, h], stubCodesign("0x0(none)", ""));
  expect(r.code).toBe(1);
  expect(r.out).toContain("astrolabe-relay has no hardened runtime flag");
});

for (const [why, change] of [
  ["a missing helper", (h: string) => rmSync(join(h, "astrolabe-hook"))],
  ["an extra file", (h: string) => writeFileSync(join(h, "extra"), "x")],
  ["a symlinked helper", (h: string) => { rmSync(join(h, "astrolabe-ctl")); symlinkSync("/usr/bin/true", join(h, "astrolabe-ctl")); }],
] as const) {
  test.skipIf(skip)(`verify-helpers refuses ${why}`, () => {
    const h = helpersDir();
    change(h);
    const r = sh("bash", [VERIFY, h], stubCodesign("0x10000(runtime)", ""));
    expect(r.code).toBe(1);
    expect(r.out).toContain("::error::verify-helpers:");
  });
}
