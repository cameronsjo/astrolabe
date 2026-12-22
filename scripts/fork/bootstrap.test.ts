// FORK(bootstrap): scripts/fork/bootstrap and scripts/fork/toolchain.sh, run in a
// copy of the repo's layout against stand-ins: zig, mise, rustup, cargo, git,
// brew, bun, just and xcode-select are stubs that log their argv, and PATH is the
// stubs plus /usr/bin:/bin, so nothing installs and nothing reaches the network.
// On macOS the scripts run under /bin/bash (3.2), as daily-update's agent can.
import { afterEach, beforeEach, expect, test } from "bun:test";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const skip = process.platform === "win32";
const BASH = existsSync("/bin/bash") ? "/bin/bash" : "bash";
const HERE = import.meta.dir;

let root = "", repo = "", stubs = "", home = "", log = "", miseZig = "";

function exe(path: string, body: string) {
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, `#!/bin/sh\n${body}\n`);
  chmodSync(path, 0o755);
}
const logged = (name: string) => `echo "${name} $*" >> "${log}"`;

function ci(zig = "0.16.0") {
  writeFileSync(join(repo, ".github/workflows/ci.yml"), `env:\n  RUST_TOOLCHAIN: 1.95.0\n  # comment\n  ZIG_VERSION: ${zig}\n`);
}

beforeEach(() => {
  root = mkdtempSync(join(tmpdir(), "bootstrap-"));
  repo = join(root, "repo"); stubs = join(root, "stubs"); home = join(root, "home"); log = join(root, "log");
  miseZig = join(root, "mise/zig/0.16.0");
  for (const d of [join(repo, "scripts/fork"), join(repo, ".github/workflows"), join(repo, "vendor/ghostty"), stubs, home]) mkdirSync(d, { recursive: true });
  for (const f of ["bootstrap", "toolchain.sh"]) copyFileSync(join(HERE, f), join(repo, "scripts/fork", f));
  writeFileSync(join(repo, "vendor/ghostty/build.zig"), "");
  writeFileSync(join(repo, ".github/workflows/fork-mods.yml"), "        with:\n          bun-version: 1.4.4\n");
  writeFileSync(log, "");
  ci();
  exe(join(stubs, "zig"), `[ "$1" = version ] && echo 0.15.2`);
  exe(join(miseZig, "bin/zig"), `[ "$1" = version ] && echo 0.16.0`);
  // mise knows zig@0.16.0 once its dir exists; install creates it.
  exe(join(stubs, "mise"), [
    logged("mise"),
    `case "$1" in`,
    `  where) v=\${2#zig@}; [ -d "${root}/mise/zig/$v" ] && echo "${root}/mise/zig/$v" && exit 0; echo "mise ERROR $2 not installed" >&2; exit 1 ;;`,
    `  install) [ -n "$MISE_INSTALL_FAILS" ] && exit 1; v=\${2#zig@}; mkdir -p "${root}/mise/zig/$v/bin"; printf '#!/bin/sh\\necho %s\\n' "$v" > "${root}/mise/zig/$v/bin/zig"; chmod +x "${root}/mise/zig/$v/bin/zig" ;;`,
    `esac`,
  ].join("\n"));
  exe(join(stubs, "rustup"), `${logged("rustup")}\n[ "$1 $2" = "toolchain list" ] && echo "1.95.0-aarch64-apple-darwin (default)"; exit 0`);
  exe(join(stubs, "cargo"), logged("cargo"));
  exe(join(stubs, "git"), logged("git"));
  exe(join(stubs, "brew"), logged("brew"));
  exe(join(stubs, "just"), logged("just"));
  exe(join(stubs, "bun"), `echo 1.4.4`);
  exe(join(stubs, "xcode-select"), `echo /Library/Developer/CommandLineTools`);
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

function run(args: string[] = [], env: Record<string, string> = {}) {
  const r = spawnSync(BASH, [join(repo, "scripts/fork/bootstrap"), ...args], {
    env: { PATH: `${stubs}:/usr/bin:/bin`, HOME: home, HOMEBREW_PREFIX: join(root, "brew"), ...env }, encoding: "utf8",
  });
  return { rc: r.status, out: `${r.stdout}${r.stderr}`, log: readFileSync(log, "utf8") };
}
function setup(env: Record<string, string> = {}) {
  const r = spawnSync(BASH, ["-c", `. "${repo}/scripts/fork/toolchain.sh"; herdr_toolchain_setup; rc=$?; echo "rc=$rc"; echo "ZIG=$ZIG"; echo "PATH=$PATH"; echo "RUSTUP_TOOLCHAIN=$RUSTUP_TOOLCHAIN"`], {
    env: { PATH: `${stubs}:/usr/bin:/bin`, HOME: home, HOMEBREW_PREFIX: join(root, "brew"), ...env }, encoding: "utf8",
  });
  return `${r.stdout}${r.stderr}`;
}

test.skipIf(skip)("--check finds mise's Zig when the zig on PATH is another version, and installs nothing", () => {
  const r = run(["--check"]);
  expect(r.out).toContain(`ok       Zig 0.16.0: ${miseZig}/bin/zig`);
  expect(r.out).toContain("zig on PATH is not 0.16.0");
  expect(r.rc).toBe(0);
  expect(r.log).not.toContain("install");
});

test.skipIf(skip)("--check names the fix and installs nothing when no Zig of CI's version exists", () => {
  rmSync(join(root, "mise"), { recursive: true });
  const r = run(["--check"]);
  expect(r.rc).toBe(1);
  expect(r.out).toContain("MISSING  Zig 0.16.0");
  expect(r.out).toContain("fix: mise install zig@0.16.0");
  expect(r.log).not.toContain("mise install");
});

test.skipIf(skip)("bootstrap installs CI's Zig through mise, then reports ready", () => {
  rmSync(join(root, "mise"), { recursive: true });
  const r = run();
  expect(r.log).toContain("mise install zig@0.16.0");
  expect(r.out).toContain(`ok       Zig 0.16.0: ${miseZig}/bin/zig`);
  expect(r.rc).toBe(0);
});

test.skipIf(skip)("bootstrap reports a failed install as missing", () => {
  rmSync(join(root, "mise"), { recursive: true });
  const r = run([], { MISE_INSTALL_FAILS: "1" });
  expect(r.rc).toBe(1);
  expect(r.out).toContain("MISSING  Zig 0.16.0");
});

test.skipIf(skip)("the pinned version follows ci.yml", () => {
  ci("0.17.0");
  const r = run(["--check"]);
  expect(r.out).toContain("Zig 0.17.0");
  expect(r.out).toContain("fix: mise install zig@0.17.0");
  expect(r.rc).toBe(1);
});

test.skipIf(skip)("a pin that is not a plain version is refused before rustup or mise sees it", () => {
  writeFileSync(join(repo, ".github/workflows/ci.yml"), "env:\n  RUST_TOOLCHAIN: --force\n  ZIG_VERSION: 0.16.0\n");
  const r = run();
  expect(r.rc).toBe(2);
  expect(r.out).toContain("no plain-version RUST_TOOLCHAIN or ZIG_VERSION");
  expect(r.log).not.toContain("rustup");
});

test.skipIf(skip)("an empty vendor/ghostty is missing under --check and initialised by bootstrap", () => {
  rmSync(join(repo, "vendor/ghostty/build.zig"));
  const checked = run(["--check"]);
  expect(checked.rc).toBe(1);
  expect(checked.out).toContain("fix: git submodule update --init --depth 1 vendor/ghostty");
  expect(checked.log).not.toContain("git ");
  const installed = run();
  expect(installed.log).toContain("git submodule update --init --depth 1 vendor/ghostty");
});

test.skipIf(skip)("setup puts ~/.cargo/bin on PATH when cargo is not found, and exports CI's Zig", () => {
  rmSync(join(stubs, "cargo"));
  exe(join(home, ".cargo/bin/cargo"), "exit 0");
  const out = setup();
  expect(out).toContain("rc=0");
  expect(out).toContain(`ZIG=${miseZig}/bin/zig`);
  expect(out).toContain(`PATH=${home}/.cargo/bin:`);
});

test.skipIf(skip)("setup refuses an exported ZIG of another version and names both versions", () => {
  const out = setup({ ZIG: join(stubs, "zig") });
  expect(out).toContain("rc=2");
  expect(out).toContain("is Zig 0.15.2, the build needs 0.16.0");
});

test.skipIf(skip)("setup fails with the bootstrap hint when cargo is nowhere", () => {
  rmSync(join(stubs, "cargo"));
  const out = setup();
  expect(out).toContain("rc=2");
  expect(out).toContain("cargo not found on PATH, in ~/.cargo/bin or in Homebrew's rustup; run: just bootstrap");
});

test.skipIf(skip)("--check does not block the build on rustup, CI's exact Rust or Bun", () => {
  rmSync(join(stubs, "rustup"));
  rmSync(join(stubs, "bun"));
  const r = run(["--check"]);
  expect(r.out).toContain("note     rustup (installs CI's Rust 1.95.0)");
  expect(r.out).toContain("note     bun is not installed; just test needs it");
  expect(r.out).not.toContain("MISSING");
  expect(r.rc).toBe(0);
});

test.skipIf(skip)("a bun that does not run is a note, and the check still finishes", () => {
  exe(join(stubs, "bun"), "exit 1");
  const r = run(["--check"]);
  expect(r.out).toContain("bun is on PATH but does not run");
  expect(r.out).toContain("ready: just browser-build --webkit");
  expect(r.rc).toBe(0);
});

test.skipIf(skip)("an exported ZIG of another version fails --check as the build would", () => {
  const r = run(["--check"], { ZIG: join(stubs, "zig") });
  expect(r.out).toContain("MISSING  Zig 0.16.0: ZIG=");
  expect(r.out).toContain("fix: unset ZIG, or point it at Zig 0.16.0");
  expect(r.rc).toBe(1);
});

test.skipIf(skip)("setup ignores an exported ZIG that does not run and finds CI's Zig", () => {
  const out = setup({ ZIG: join(root, "no-such-zig") });
  expect(out).toContain("rc=0");
  expect(out).toContain(`ZIG=${miseZig}/bin/zig`);
});

test.skipIf(skip)("setup finds cargo in Homebrew's keg-only rustup", () => {
  rmSync(join(stubs, "cargo"));
  exe(join(root, "brew/opt/rustup/bin/cargo"), "exit 0");
  const out = setup();
  expect(out).toContain("rc=0");
  expect(out).toContain(`PATH=${root}/brew/opt/rustup/bin:`);
});

test.skipIf(skip)("setup pins CI's Rust when rustup has it, and leaves an exported RUSTUP_TOOLCHAIN alone", () => {
  expect(setup()).toContain("RUSTUP_TOOLCHAIN=1.95.0");
  expect(setup({ RUSTUP_TOOLCHAIN: "stable" })).toContain("RUSTUP_TOOLCHAIN=stable");
  exe(join(stubs, "rustup"), "exit 0");
  expect(setup()).toContain("RUSTUP_TOOLCHAIN=\n");
});

test.skipIf(skip)("a later patch of the pinned Zig matches; a dev build or the next minor does not", () => {
  const ok = (got: string, pin: string) => spawnSync(BASH, ["-c", `. "${repo}/scripts/fork/toolchain.sh"; herdr_zig_ok "$1" "$2"`, "_", got, pin]).status;
  expect(ok("0.16.0", "0.16.0")).toBe(0);
  expect(ok("0.16.1", "0.16.0")).toBe(0);
  expect(ok("0.16.10", "0.16.2")).toBe(0);
  expect(ok("0.16.1", "0.16.2")).toBe(1);
  expect(ok("0.16.0-dev.123", "0.16.0")).toBe(1);
  expect(ok("0.17.0", "0.16.0")).toBe(1);
  expect(ok("0.1.16", "0.16.0")).toBe(1);
  expect(ok("", "0.16.0")).toBe(1);
});

test.skipIf(skip)("zig 0.16.1 on PATH builds for a 0.16.0 pin, with no mise", () => {
  rmSync(join(root, "mise"), { recursive: true });
  exe(join(stubs, "zig"), `[ "$1" = version ] && echo 0.16.1`);
  const r = run(["--check"]);
  expect(r.out).toContain(`ok       Zig 0.16.0: ${stubs}/zig`);
  expect(r.rc).toBe(0);
});

test.skipIf(skip)("cargo only in ~/.cargo/bin gets the PATH note, fork-build and the PATH= hint for a bare just build", () => {
  rmSync(join(stubs, "cargo"));
  rmSync(join(stubs, "rustup"));
  exe(join(home, ".cargo/bin/cargo"), "exit 0");
  exe(join(home, ".cargo/bin/rustup"), `[ "$1 $2" = "toolchain list" ] && echo "1.95.0-aarch64-apple-darwin"; exit 0`);
  exe(join(stubs, "zig"), `[ "$1" = version ] && echo 0.16.0`);
  const r = run(["--check"]);
  expect(r.out).toContain("is not on this shell's PATH");
  expect(r.out).toContain("just fork-build, just fork-test");
  expect(r.out).toContain(`PATH="${home}/.cargo/bin:$PATH"`);
  expect(r.rc).toBe(0);
});

// with-toolchain: what `just fork-build` and `just fork-test` run.
function withToolchain(args: string[], env: Record<string, string> = {}) {
  copyFileSync(join(HERE, "with-toolchain"), join(repo, "scripts/fork/with-toolchain"));
  const r = spawnSync(BASH, [join(repo, "scripts/fork/with-toolchain"), ...args], {
    env: { PATH: `${stubs}:/usr/bin:/bin`, HOME: home, HOMEBREW_PREFIX: join(root, "brew"), ...env }, encoding: "utf8",
  });
  return { rc: r.status, out: `${r.stdout}${r.stderr}` };
}

test.skipIf(skip)("with-toolchain runs the command with cargo's dir on PATH and CI's Zig in ZIG", () => {
  rmSync(join(stubs, "cargo"));
  exe(join(home, ".cargo/bin/cargo"), "exit 0");
  const r = withToolchain(["sh", "-c", 'echo "ZIG=$ZIG"; echo "PATH=$PATH"; exit 7']);
  expect(r.out).toContain(`ZIG=${miseZig}/bin/zig`);
  expect(r.out).toContain(`PATH=${home}/.cargo/bin:`);
  expect(r.rc).toBe(7);
});

test.skipIf(skip)("with-toolchain exits 2 and runs nothing when no Zig of CI's version exists", () => {
  rmSync(join(root, "mise"), { recursive: true });
  const r = withToolchain(["sh", "-c", `echo ran >> "${log}"`]);
  expect(r.rc).toBe(2);
  expect(r.out).toContain("run: just bootstrap");
  expect(readFileSync(log, "utf8")).not.toContain("ran");
});

test.skipIf(skip)("with-toolchain with no command prints usage and exits 2", () => {
  const r = withToolchain([]);
  expect(r.rc).toBe(2);
  expect(r.out).toContain("usage:");
});
