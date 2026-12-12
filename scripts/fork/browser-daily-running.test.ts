// FORK(browser): scripts/browser-daily `status` must tell a running app from a
// process whose arguments merely name the bundle (CAM-1903: `pgrep -f` matched
// the argument text). Runs under /bin/bash in a temporary HOME; the fake app
// is a re-signed copy of /bin/sleep placed at the bundle's executable path.
import { afterEach, beforeEach, expect, test } from "bun:test";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const skip = process.platform !== "darwin";
const SCRIPT = join(import.meta.dir, "../browser-daily");

let home: string;
let exe: string;
const pids: number[] = [];

beforeEach(() => {
  home = mkdtempSync(join(tmpdir(), "bd-running-"));
  exe = join(home, "Applications/Astrolabe.app/Contents/MacOS/Astrolabe");
  mkdirSync(join(exe, ".."), { recursive: true });
});

afterEach(() => {
  for (const pid of pids.splice(0)) {
    try {
      process.kill(pid, "SIGKILL");
    } catch {}
  }
  rmSync(home, { recursive: true, force: true });
});

function spawnDetached(cmd: string[], env: Record<string, string> = {}, stdio: ("ignore" | number)[] = ["ignore", "ignore", "ignore"]): void {
  const p = Bun.spawn(cmd, { env: { ...process.env, ...env }, stdio: stdio as never });
  pids.push(p.pid);
}

function status(): string {
  const r = Bun.spawnSync(["/bin/bash", SCRIPT, "status"], { env: { ...process.env, HOME: home } });
  return r.stdout.toString() + r.stderr.toString();
}

test.skipIf(skip)("a process whose arguments name the bundle is not the app", async () => {
  writeFileSync(exe, "not a program");
  spawnDetached(["/bin/sh", "-c", "sleep 30; :", exe]);
  spawnDetached(["/bin/sleep", "30"], { AGENT_BROWSER_PLUGINS: JSON.stringify([{ command: exe }]) });
  // Holds the file open on a descriptor; the path is only in its environment.
  spawnDetached(["/bin/sh", "-c", 'exec 3<"$HELD"; sleep 30; :'], { HELD: exe });
  await Bun.sleep(300);
  expect(status()).not.toContain("browser build");
});

test.skipIf(skip)("positive control: the app run from the bundle is found", async () => {
  copyFileSync("/bin/sleep", exe);
  expect(Bun.spawnSync(["codesign", "--force", "--sign", "-", exe]).exitCode).toBe(0);
  spawnDetached([exe, "30"]);
  await Bun.sleep(300);
  expect(status()).toContain("browser build");
});

test.skipIf(skip)("running() is identical in browser-daily and daily-update", async () => {
  const fn = async (p: string) => {
    const m = (await Bun.file(p).text()).match(/^running\(\) \{\n[\s\S]*?^\}$/m);
    expect(m).not.toBeNull();
    return (m?.[0] ?? "").replace(/(browser-daily|daily-update): lsof/, "X: lsof");
  };
  expect(await fn(join(import.meta.dir, "daily-update"))).toBe(await fn(SCRIPT));
});
