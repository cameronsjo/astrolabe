// FORK(browser): scripts/ci-sources run twice in one checkout, as the Mac job does: a file the second cached
// build doesn't know has to look new, or Cargo tests the old build of it.
import { test, expect } from "bun:test";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

test.skipIf(process.platform === "win32")("ci-sources: what changed since the cached build is new, also after another build's restore", () => {
  const root = mkdtempSync(join(tmpdir(), "ci-sources-"));
  try {
    const sh = (...argv: string[]) => { const p = Bun.spawnSync(argv, { cwd: root }); expect(p.exitCode, `${argv.join(" ")}: ${p.stderr}`).toBe(0); };
    const year = (file: string) => statSync(join(root, file)).mtime.getFullYear();
    mkdirSync(join(root, "scripts"));
    copyFileSync(new URL("../ci-sources", import.meta.url).pathname, join(root, "scripts/ci-sources"));
    writeFileSync(join(root, "same"), "1"); writeFileSync(join(root, "changed"), "1");
    sh("git", "init", "-q"); sh("git", "add", "."); sh("bash", "scripts/ci-sources", "record");
    copyFileSync(join(root, "target/.ci-sources"), join(root, "note"));
    writeFileSync(join(root, "changed"), "2"); writeFileSync(join(root, "added"), "1");
    sh("git", "add", "changed", "added");
    rmSync(join(root, "target"), { recursive: true });
    sh("bash", "scripts/ci-sources", "restore"); // no cached build: everything is old
    expect(year("changed")).toBe(2000);
    copyFileSync(join(root, "note"), join(root, "target/.ci-sources"));
    sh("bash", "scripts/ci-sources", "restore");
    expect([year("same"), year("changed") > 2000, year("added") > 2000]).toEqual([2000, true, true]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});
