// FORK(astrolabe): the path daily-update installs the everyday app at, plus
// the executable name it runs, must be the path the relay lets approve.
// A mismatch fails closed: every Approve/Deny is refused.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "../..");
const read = (p: string) => readFileSync(join(root, p), "utf8");

test("the relay's approver path is where daily-update installs the app", () => {
  const daily = read("scripts/fork/daily-update").match(/^daily="\$HOME\/(.+)"$/m)?.[1];
  const exe = read("scripts/fork/daily-update").match(/^ {2}local exe="\$1\/(Contents\/MacOS\/[^"]+)"$/m)?.[1];
  const relay = read("astrolabe/crates/astrolabe-relay/src/peer_auth.rs").match(
    /^const ASTROLABE_GUI_EXE_SUFFIX: &str = "([^"]+)";$/m,
  )?.[1];
  expect(daily).toBe("Applications/Astrolabe.app");
  expect(exe).toBe("Contents/MacOS/Herdr");
  expect(relay).toBe(`${daily}/${exe}`);
});
