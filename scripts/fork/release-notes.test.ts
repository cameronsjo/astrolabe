// FORK(app-update): scripts/fork/release-notes, the changelog.md a fork
// build's What's new shows. Runs against a gh stand-in that serves fixture
// API answers and release files from a temp folder.
import { test, expect, beforeEach, afterEach } from "bun:test";
import { mkdtempSync, writeFileSync, rmSync, chmodSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";

const ROOT = join(import.meta.dir, "../..");
const skip = process.platform === "win32" || spawnSync("jq", ["--version"]).status !== 0;
const REPO = "o/r";
const FEED = "f".repeat(40), HEAD = "a".repeat(40);
const V = "0.1.21-fork-000412";
let dir = "";

const GH = `#!/bin/bash
# api answers from $FIX/api/<path without query, / as _>.json; release files from $FIX/rel/<tag>/.
if [ "$1" = api ]; then
  [ "$2" = --paginate ] && set -- api "\${@:3}"
  path=\${2%%\\?*}; f="$FIX/api/\${path//\\//_}.json"
  [ -f "$f" ] || { echo "HTTP 404: Not Found" >&2; exit 1; }
  if [ "$3" = --jq ]; then jq -r "$4" "$f"; else cat "$f"; fi
  exit
fi
[ "$1 $2" = "release download" ] || exit 3
tag=$3; shift 3; pat='' out=''
while [ $# -gt 0 ]; do case $1 in -p) pat=$2; shift 2 ;; -D) out=$2; shift 2 ;; *) shift ;; esac; done
[ -f "$FIX/rel/$tag/$pat" ] || exit 1
mkdir -p "$out" && cp "$FIX/rel/$tag/$pat" "$out/"
`;

const api = (path: string, body: unknown) => writeFileSync(join(dir, "api", path.replaceAll("/", "_") + ".json"), JSON.stringify(body));
const rel = (tag: string, name: string, body: unknown) => {
  mkdirSync(join(dir, "rel", tag), { recursive: true });
  writeFileSync(join(dir, "rel", tag, name), typeof body === "string" ? body : JSON.stringify(body));
};
const feed = (sha = FEED) =>
  rel("app-latest", "latest.json", { version: "0.1.21-fork-000400", targets: { "macos-aarch64": { url: `https://github.com/${REPO}/releases/download/browser-${sha}/herdr-browser-webkit.tar.gz`, sha256: "x" } } });
type PR = { number: number; title: string; body?: string; files: string[]; base?: string; merged?: boolean };
function merged(prs: PR[], status = "ahead") {
  api(`repos/${REPO}/compare/${FEED}...${HEAD}`, {
    status,
    commits: prs.flatMap((p) => [
      { parents: [{}], commit: { message: "a commit on the branch" } },
      { parents: [{}, {}], commit: { message: `Merge pull request #${p.number} from o/branch\n\n${p.title}` } },
    ]),
  });
  for (const p of prs) {
    api(`repos/${REPO}/pulls/${p.number}`, { number: p.number, base: { ref: p.base ?? "master" }, merged_at: p.merged === false ? null : "x", title: p.title, body: p.body ?? null });
    api(`repos/${REPO}/pulls/${p.number}/files`, p.files.map((filename) => ({ filename })));
  }
}
function run(args: string[] = [V, HEAD]) {
  const r = spawnSync("bash", [join(ROOT, "scripts/fork/release-notes"), ...args], {
    encoding: "utf8",
    env: { ...process.env, PATH: `${join(dir, "bin")}:${process.env.PATH}`, FIX: dir, REPO },
  });
  return { code: r.status, out: r.stdout, err: r.stderr };
}

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "release-notes-"));
  mkdirSync(join(dir, "bin"));
  mkdirSync(join(dir, "api"));
  writeFileSync(join(dir, "bin/gh"), GH);
  chmodSync(join(dir, "bin/gh"), 0o755);
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

test.skipIf(skip)("lists user-facing PRs since the feed's build, newest first, fixes apart", () => {
  feed();
  merged([
    { number: 10, title: "feat(doc): draw mermaid blocks in Read", files: ["defaults/mods/astrolabe-doc/main.js"] },
    { number: 11, title: "fix(browser): don't abort on an auth challenge", files: ["src/browser/webkit.rs"] },
    { number: 12, title: "Needs you panel: fewer borders", files: ["defaults/mods/astrolabe-needs/main.js", "scripts/fork-mods.test.ts"] },
  ]);
  const r = run();
  expect(r.code).toBe(0);
  const today = new Date().toISOString().slice(0, 10);
  expect(r.out).toBe(
    `# Astrolabe changelog\n\n## [${V}] - ${today}\n\n### New\n` +
      "- Needs you panel: fewer borders (#12)\n- Draw mermaid blocks in Read (#10)\n\n" +
      "### Fixed\n- Don't abort on an auth challenge (#11)\n",
  );
});

test.skipIf(skip)("drops chores, CI-only and test-only PRs, other bases and unmerged ones", () => {
  feed();
  merged([
    { number: 20, title: "ci: let master runs finish", files: ["src/main.rs"] },
    { number: 21, title: "sync-paths: narrow the admin list", files: [".github/workflows/fork-sync-paths.yml", "scripts/fork/seams"] },
    { number: 22, title: "Pin the render", files: ["src/mods/render_tests/fork_asks.rs", "astrolabe/tests/x.rs", "crates/herdr-shell/tests/a.rs"] },
    { number: 23, title: "Stacked change", files: ["src/x.rs"], base: "claude/other" },
    { number: 24, title: "Never merged", files: ["src/x.rs"], merged: false },
    { number: 25, title: "docs(readme): name the app", files: ["README.md"] },
  ]);
  const r = run();
  expect(r.code).toBe(0);
  expect(r.out).toContain("### New\n- No visible changes: build, test and docs work only.\n");
  expect(r.out).not.toMatch(/#2\d\)/);
});

test.skipIf(skip)("a Release note line replaces the title or drops the PR; tracker ids and markup go", () => {
  feed();
  merged([
    { number: 30, title: "Write every panic to a crash log", body: "Part of CAM-2700.\n\nRelease note: A crash now leaves a log in the app home\n", files: ["src/fork/crash.rs"] },
    { number: 31, title: "Internal cleanup", body: "release note: none", files: ["src/x.rs"] },
    { number: 32, title: "CAM-1234: **Bold** <b>tag</b> title", files: ["defaults/x.js"] },
    { number: 33, title: "Merge upstream master b0e6d7d: system notifications", files: ["src/window.rs"] },
    { number: 34, title: "ci: tidy", body: "Release note: Faster updates", files: [".github/workflows/ci.yml"] },
  ]);
  const r = run();
  expect(r.code).toBe(0);
  expect(r.out).toContain("- A crash now leaves a log in the app home (#30)\n");
  expect(r.out).not.toContain("#31");
  expect(r.out).toContain("- Bold btag/b title (#32)\n");
  expect(r.out).toContain("- Upstream Herdr: system notifications (#33)\n");
  expect(r.out).toContain("- Faster updates (#34)\n");
  expect(r.out).not.toContain("CAM-");
});

test.skipIf(skip)("keeps the feed build's older sections below, never this version twice", () => {
  feed();
  merged([{ number: 40, title: "New thing", files: ["src/x.rs"] }]);
  const older = ["# Astrolabe changelog", "", `## [${V}] - 2026-12-01`, "", "### New", "- A stale copy of this version (#1)", ""];
  for (let n = 399; n >= 360; n--) older.push(`## [0.1.21-fork-000${n}] - 2026-12-01`, "", "### New", `- Item ${n} (#${n})`, "");
  rel(`browser-${FEED}`, "changelog.md", older.join("\n"));
  const r = run();
  expect(r.code).toBe(0);
  const heads = r.out.match(/^## \[[^\]]+\]/gm)!;
  expect(heads.length).toBe(30);
  expect(heads[0]).toBe(`## [${V}]`);
  expect(heads[1]).toBe("## [0.1.21-fork-000399]");
  expect(r.out).not.toContain("stale copy");
});

test.skipIf(skip)("with no feed, only the commit's own PR; a given since overrides the feed", () => {
  api(`repos/${REPO}/commits/${HEAD}/pulls`, [{ number: 50, merge_commit_sha: HEAD }]);
  api(`repos/${REPO}/pulls/50`, { number: 50, base: { ref: "master" }, merged_at: "x", title: "Only this", body: null });
  api(`repos/${REPO}/pulls/50/files`, [{ filename: "src/x.rs" }]);
  expect(run().out).toContain("- Only this (#50)\n");
  merged([{ number: 51, title: "From since", files: ["src/y.rs"] }]);
  const r = run([V, HEAD, FEED]);
  expect(r.out).toContain("- From since (#51)\n");
  expect(r.out).not.toContain("#50");
});

test.skipIf(skip)("a build not ahead of the feed's lists nothing new", () => {
  feed();
  merged([{ number: 60, title: "Old news", files: ["src/x.rs"] }], "behind");
  const r = run();
  expect(r.code).toBe(0);
  expect(r.out).toContain("No visible changes");
  expect(r.out).not.toContain("#60");
});

test.skipIf(skip)("refuses bad input and fails on a GitHub error", () => {
  for (const args of [["0.1.21", HEAD], [V, "abc"], [V, HEAD, "nope"]]) expect(run(args).code).toBe(2);
  feed();
  // No compare answer: the API "fails".
  expect(run().code).toBe(1);
});

// What's new's name for a fork build (defaults/frame/whatsnew/fork.js).
test("What's new names a fork build by its number and keeps upstream's", async () => {
  const { versionLabel, APP_NAME } = await import("../../defaults/frame/whatsnew/fork.js");
  expect(APP_NAME).toBe("Astrolabe");
  expect(versionLabel("0.1.21-fork-000412")).toEqual({ name: "Astrolabe build 412", base: "on Herdr 0.1.21" });
  expect(versionLabel("0.1.21-fork-000007")).toEqual({ name: "Astrolabe build 7", base: "on Herdr 0.1.21" });
  expect(versionLabel("0.1.21")).toEqual({ name: "Herdr 0.1.21", base: "" });
  expect(versionLabel("0.1.21-fork-12")).toEqual({ name: "Herdr 0.1.21-fork-12", base: "" });
});
