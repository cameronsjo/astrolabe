// FORK(files-look): the Files pane under a theme with the look's colors (defaults/mods/files/
// fileslook.js, branch.js). branch.js runs here on real git; the drawing is checked on stand-ins.
import { test, expect } from "bun:test";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inlineForkImports } from "./inline-fork-imports.ts";
let terminals: any[] = [], pinned = true, focusedOn: any = null, at: any = {}; // panes(), props().folder, focused(), props()
const chosen: any[] = []; // what an editor was told to select

const dir = new URL("../../defaults/mods/files/", import.meta.url);
const branch = await import(new URL("branch.js", dir).href);

function repo() {
  const root = mkdtempSync(join(tmpdir(), "files-look-"));
  const raw = (args: string[]) => {
    const p = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", ...args], { cwd: root });
    return { code: p.exitCode, stdout: p.stdout.toString() };
  };
  const calls: string[][] = [];
  return { root, raw, calls, git: async (args: string[]) => { calls.push(args); return raw([...branch.READ, ...args]); }, write: (path: string, text: string) => writeFileSync(join(root, path), text) };
}

test("files look: what a branch changed, committed or not, by real git", async () => {
  const r = repo();
  try {
    r.raw(["init", "-q", "-b", "main"]);
    mkdirSync(join(r.root, "src"));
    r.write("src/a.js", "one\ntwo\nthree\nfour\n"); r.write("gone.js", "x\n"); r.write("same.js", "x\n");
    r.raw(["add", "."]); r.raw(["commit", "-qm", "first"]);
    r.raw(["switch", "-qc", "work"]);
    // Nothing yet: a branch with no commit of its own has changed nothing.
    expect([...(await branch.branchFiles(r.git)).files]).toEqual([]);
    r.write("src/a.js", "one\nTWO\nthree\nfour\n"); r.write("src/new name.js", "n\n");
    r.raw(["rm", "-q", "gone.js"]); r.raw(["add", "."]); r.raw(["commit", "-qm", "second"]);
    const found = await branch.branchFiles(r.git);
    expect(Object.fromEntries(found.files)).toEqual({ "gone.js": "M", "src/a.js": "M", "src/new name.js": "A" });
    // Asked again with nothing moved: the same answer, without another diff.
    r.calls.length = 0;
    expect(await branch.branchFiles(r.git, found)).toBe(found);
    expect(r.calls.some((c) => c[0] === "diff")).toBe(false);
    // The lines go by the file on disk: the commit's edit and one not committed yet, and a removal.
    r.write("src/a.js", "one\nTWO\nthree\nfive\nsix\n");
    expect(await branch.changedLines(r.git, found.base, "src/a.js")).toEqual([[2, 1], [4, 2]]);
    r.write("src/a.js", "one\nthree\nfour\n");
    expect(await branch.changedLines(r.git, found.base, "src/a.js")).toEqual([[1, 0]]);
    expect(await branch.changedLines(r.git, null, "src/a.js")).toEqual([[1, 0]]);
    // No main branch, or no commit at all: no answer.
    r.raw(["branch", "-m", "main", "trunk"]);
    expect(await branch.branchFiles(r.git)).toBeNull();
  } finally { rmSync(r.root, { recursive: true, force: true }); }
});

test("files look: git reads start no program of the repo's and fetch nothing", async () => {
  expect(branch.READ).toContain("core.fsmonitor=false");
  expect(branch.READ).toContain("protocol.allow=never");
  const src = await readFile(new URL("branch.js", dir), "utf8");
  for (const flag of ["--no-ext-diff", "--no-textconv"]) expect(src).toContain(flag);
  const look = await readFile(new URL("fileslook.js", dir), "utf8");
  // Every program it starts is that git; every command only moves the person around.
  expect([...look.matchAll(/\bexec\(([^,]+),/g)].map((m) => m[1])).toEqual(['"git"']);
  expect(new Set([...look.matchAll(/\brun\("([\w.]+)"/g)].map((m) => m[1]))).toEqual(new Set(["pane.split", "tab.new"]));
});

test("files look: the folders that hold a change, down from the pane's own", () => {
  const out = branch.foldersOf(["/r/app/src/deep/a.js", "/r/app/src/b.js", "/r/app/top.js", "/r/other/c.js", "/r/apple/d.js"], "/r/app");
  expect([...out].sort()).toEqual(["/r/app/src", "/r/app/src/deep"]);
  expect([...branch.foldersOf(["/etc/hosts"], "/")]).toEqual(["/etc"]);
});

const THEME = { background: "#000", foreground: "#fff", dim: "#888", muted: "#999", border: "#333", raised: "#222", hover: "#444", ansi1: "#f00", ansi2: "#0f0", ansi6: "#0ff" };
const LOOK = { needs: "#fc0", needs_fill: "#fc1", needs_ink: "#100", hue1: "#d79aa3", hue2: "#b9a0e8", hue3: "#8fbf9b" };

// The whole mod on stand-ins that keep what is drawn: every text, and each click by its element id.
const THEMES: { now: any } = { now: null };
let layoutName: string | null = null;
// What setShared kept, for the next pane too, when a test wants it; the folder's files, or the usual ones; the tree's scroll.
let disk: Map<string, any> | null = null, onDisk: Record<string, string | Error> | null = null, down = { y: 0, height: 100 };
const names = (root: string) => { // "d\0name\0f\0name\0" of a folder of onDisk
  const here = new Map<string, string>();
  for (const path of Object.keys(onDisk!)) if (path.startsWith(root + "/")) { const [name, ...rest] = path.slice(root.length + 1).split("/"); here.set(name, rest.length ? "d" : "f"); }
  return [...here].map(([name, kind]) => `${kind}\0${name}\0`).join("");
};
async function pane(theme: any, answers: (args: string[]) => string = () => "", terminal: string | null = "p1", sleep: ((ms: number) => Promise<void>) | null = null) {
  const source = (await inlineForkImports(await readFile(new URL("main.js", dir), "utf8"), dir)).replace(/^import .*;.*$/gm, "").replace("export default class", "class");
  const words: string[] = [], ids: string[] = [], clicks = new Map<string, any>(), ran: any[] = [], git: string[][] = [], dirs: string[] = [], marked: any[] = [], scrolled: number[] = [], copied: string[] = [], went: number[] = [], ticks: any[] = [];
  let drawing = false; // the host refuses to change an editor inside a draw
  const el = (): any => {
    let id = "";
    const self: any = new Proxy(() => {}, { get: (_t, k) => {
      if (k === "then" || typeof k !== "string") return undefined;
      if (k === "when") return (c: unknown, f: (e: any) => any) => { if (c) f(self); return self; };
      if (k === "id") return (x: string) => { id = x; ids.push(x); return self; };
      if (k === "child") return (x: unknown) => { if (typeof x === "string") words.push(x); return self; };
      if (k === "on_click") return (f: any) => { clicks.set(id, f); return self; };
      return () => self;
    } });
    return self;
  };
  const tasks: Promise<unknown>[] = [];
  // A wait moves the clock, as the app's do: a list read in the millisecond it was asked for is asked for again.
  const cx: any = { notify() {}, focus_handle: () => ({}), write_to_clipboard: (s: string) => copied.push(s), sleep: sleep ?? (() => Bun.sleep(2)), spawn: (f: any) => { let done = false; tasks.push(f(cx).finally(() => { done = true; })); return { is_done: () => done, cancel() {} }; }, timer: { every: (_ms: number, f: any) => { ticks.push(f); } } };
  const env: Record<string, unknown> = {
    View: class {}, div: el, svg: el, v_flex: el, h_flex: el, Editor: { new: el }, ScrollHandle: { new: () => ({ scroll_to_item: (i: number) => scrolled.push(i), offset: () => ({ x: 0, y: down.y }), viewport_size: () => ({ width: 0, height: down.height }) }) }, rowSpot: el, TextView: { markdown: el }, EditorState: { new: (o: any) => ({ value: () => o.value, scroll_y: (y?: number) => { if (y !== undefined) went.push(y); return went.at(-1) ?? 0; }, set_selected_range: (r: any) => chosen.push(r), release() {}, mark_lines: (l: any, c: string) => { if (drawing) throw new Error("mark_lines cannot run during render"); marked.push([l, c]); } }) },
    spaces: () => [{ id: "s1", active: true, folder: "/r" }], panes: () => terminals, focused: () => focusedOn ?? ({ tab: "t1", pane: terminal, terminal: "1", space: "s1" }), watchFolder: async () => { throw new Error("no watch here"); },
    exec: async (cmd: string, args: string[], opts: any) => {
      if (cmd === "sh") return { code: 0, stdout: onDisk ? names(args[3]) : args[3] === "/r" ? "d\0src\0f\0new.js\0" : "f\0a.js\0f\0b.js\0", stderr: "" };
      const plain = args.slice(args.findIndex((a, i) => i > 0 && !a.startsWith("-") && args[i - 1] !== "-c"));
      const rest = args[0] === "rev-parse" ? args : plain;
      git.push(rest); if (rest[0] === "diff") dirs.push(opts.cwd);
      return { code: 0, stdout: answers(rest), stderr: "" };
    },
    readTextFile: async (path: string) => { if (onDisk?.[path] instanceof Error) throw onDisk[path]; return onDisk ? onDisk[path] ?? null : "one\ntwo\n"; }, theme: () => THEMES.now ?? theme, settings: () => ({ zoom: 1 }), window: () => ({ active: true, platform: "macos" }), props: () => (pinned ? { bare: true, folder: "/r", ...at } : { bare: true }),
    run: (c: string, a: any) => ran.push([c, a]), shared: (k: string) => (k === "layout" ? layoutName : disk?.get(k) ?? null), setShared: (k: string, v: any) => { disk?.set(k, structuredClone(v)); }, now: Date.now, copyId: () => 1, nextCommand: () => new Promise(() => {}),
  };
  const Files = new Function(...Object.keys(env), `${source}; return Files;`)(...Object.values(env));
  const view = new Files();
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  const draw = () => { words.length = 0; ids.length = 0; clicks.clear(); drawing = true; try { view.render(cx); } finally { drawing = false; } };
  view.init({}, cx);
  tasks.shift(); // the one that waits for keys, for as long as the pane is open
  if (!sleep) await settle();
  return { view, cx, draw, settle, words, ids, clicks, ran, git, dirs, marked, scrolled, copied, env, went, tick: () => ticks[0](cx) };
}

const HEAD = "b".repeat(40), BASE = "a".repeat(40);
const answers = (args: string[]) => args.includes("--show-toplevel") ? "/r\n" : args[0] === "status" || args.includes("status") ? "?? new.js\0"
  : args[0] === "rev-parse" ? `${HEAD}\n` : args[0] === "merge-base" ? `${BASE}\n` : args.includes("--name-status") ? "M\0src/a.js\0" : "@@ -2,1 +2,1 @@\n-x\n+two\n";

test("files look: a changed file is named, marked and opens its diff", async () => {
  const p = await pane({ ...THEME, ...LOOK }, answers);
  p.draw(); await p.settle(); p.draw();
  expect(p.words).toContain("new");
  expect(p.words).toContain("Changed on this branch");
  p.clicks.get("file-src")({}, p.cx); await p.settle(); p.draw();
  p.clicks.get("file-src/a.js")({}, p.cx); await p.settle(); p.draw(); await p.settle(); p.draw(); await p.settle();
  expect(p.marked).toEqual([[[[2, 1]], LOOK.hue1]]);
  // Another project color: the same bars again, in it.
  THEMES.now = { ...THEME, ...LOOK, hue1: "#123456" }; p.draw(); await p.settle();
  expect(p.marked.slice(1)).toEqual([[[[2, 1]], "#123456"]]);
  THEMES.now = null;
  p.clicks.get("files-see-change")({}, p.cx);
  expect(p.ran).toEqual([["pane.split", { direction: "down", mod: "astrolabe-diff", props: { bare: true, folder: "/r", on: null, file: "src/a.js" } }]]);
  // Narrow, the file takes the tree's place; wide, they stand side by side.
  expect([p.ids.includes("files-tree"), p.ids.includes("files-back")]).toEqual([false, true]);
  p.view.width = 800; p.draw();
  expect([p.ids.includes("files-tree"), p.ids.includes("files-back")]).toEqual([true, false]);
  // A divider dragged back and forth at the cut (480) doesn't flip them.
  for (const [width, tree] of [[474, true], [471, false], [486, false], [488, true]] as const) {
    p.view.width = width; p.draw();
    expect([width, p.ids.includes("files-tree")]).toEqual([width, tree]);
  }
  // A file with nothing committed has no diff to see there.
  p.clicks.get("file-src/b.js")({}, p.cx); await p.settle(); p.draw(); await p.settle();
  expect(p.ids).not.toContain("files-see-change");
  expect(p.marked.length).toBe(2);
});

test("files look: a refused config reads nothing, and the bars are read where the config was", async () => {
  const no = await pane({ ...THEME, ...LOOK }, (args) => args[0] === "config" ? "local\0remote.o.vcs\nx/h\0" : answers(args));
  no.draw(); await no.settle();
  no.view.show("src/a.js", no.cx); await no.settle();
  no.view.marks = { "/r/src/a.js": "M" };
  for (let i = 0; i < 3; i++) { no.draw(); await no.settle(); }
  expect(no.git.filter(([c]) => c === "diff" || c === "merge-base")).toEqual([]);
  expect(no.marked).toEqual([]);
  // git may call another folder the top of this repo: that one's config was checked.
  const p = await pane({ ...THEME, ...LOOK }, (args) => args.includes("--show-toplevel") ? "/r/src\n" : args.includes("--name-status") ? "M\0a.js\0" : answers(args));
  p.draw(); await p.settle();
  p.view.show("src/a.js", p.cx); await p.settle(); p.draw(); await p.settle();
  expect(p.dirs).toEqual(["/r/src", "/r/src"]);
  expect(p.git.findLast(([c]) => c === "diff")!.at(-1)).toBe("a.js");
});

test("files look: an edit git has not reported yet gets its bars when it is", async () => {
  let edited = false;
  const p = await pane({ ...THEME, ...LOOK }, (args) => args.includes("--name-status") ? "" : args.includes("status") && edited ? " M src/a.js\0" : args.includes("status") ? "" : answers(args));
  p.draw(); await p.settle();
  p.view.show("src/a.js", p.cx); await p.settle(); p.draw(); await p.settle();
  expect(p.marked).toEqual([]);
  p.view.marks = { "/r/src/a.js": "M" };
  for (let i = 0; i < 3; i++) { p.draw(); await p.settle(); }
  expect(p.marked.length).toBe(1);
  // The file changed on disk since it was opened: its new numbers don't fit the text on screen.
  p.view.show("src/b.js", p.cx); await p.settle();
  p.view.code.value = () => "older text";
  p.view.marks = { "/r/src/b.js": "M" };
  for (let i = 0; i < 3; i++) { p.draw(); await p.settle(); }
  expect(p.marked.length).toBe(1);
});

test("files look: with a terminal that can't split in front, the diff opens in a tab", async () => {
  const p = await pane({ ...THEME, ...LOOK }, answers, null);
  p.draw(); await p.settle();
  p.view.show("src/a.js", p.cx); await p.settle(); p.draw();
  p.clicks.get("files-see-change")({}, p.cx);
  expect(p.ran.map(([c]: any) => c)).toEqual(["tab.new"]);
});

test.skipIf(process.platform === "win32")("files look: a config that names a transport the flags don't is refused", async () => {
  const review = await import(new URL("../astrolabe-diff/review.js", dir).href);
  expect(branch.RISKY_CONFIG).toBe(review.RISKY_CONFIG);
  const r = repo();
  try {
    r.raw(["init", "-q", "-b", "main"]);
    expect(await branch.safeConfig(r.git)).toBe(true);
    for (const [key, value, ok] of [["protocol.https.allow", "never", true], ["protocol.x/h.allow", "always", false], ["remote.o.vcs", "x/h", false], ["remote.o.promisor", "true", false], ["remote.o.partialCloneFilter", "blob:none", false], ["extensions.partialClone", "o", false]] as const) {
      r.raw(["config", key, value]);
      expect(`${key} ${await branch.safeConfig(r.git)}`).toBe(`${key} ${ok}`);
      r.raw(["config", "--unset", key]);
    }
    expect(await branch.safeConfig(async () => ({ code: 3, stdout: "" }))).toBe(false);
  } finally { rmSync(r.root, { recursive: true, force: true }); }
});

test("files look: a file's own text can't pass for a hunk header, and the ranges end", () => {
  expect(branch.parseHunks("@@ -1 +1 @@\n+x\r@@ -1 +1,9999 @@\u2028@@ -1 +7 @@\n@@ -4,2 +3,0 @@\n")).toEqual([[1, 1], [3, 0]]);
  expect(branch.parseHunks("@@ -1 +1 @@\n".repeat(9000)).length).toBe(5000);
});

test("files look: any other theme draws upstream's pane and never reads the branch", async () => {
  const p = await pane(THEME, answers);
  p.draw(); await p.settle(); p.draw();
  expect(p.git.some((a) => a[0] === "merge-base" || a.includes("--name-status"))).toBe(false);
  expect(p.words).toContain("A");
  expect(p.words).not.toContain("Changed on this branch");
});

test("files: a folder or a file that can't be read says so in plain words, with Try again", async () => {
  for (const theme of [THEME, { ...THEME, ...LOOK }]) {
    const p = await pane(theme, answers);
    const has = (...words: string[]) => expect(p.words).toEqual(expect.arrayContaining(words));
    p.view.entries = new Map(); p.view.error = "Error: herdr.exec: timed out"; p.draw();
    has("Couldn't read this folder.", "Try again", "Details");
    expect(p.words.join()).not.toContain("herdr.exec");
    p.clicks.get("files-read-again")({}, p.cx);
    // It reads: nothing at first, then what it does, then for how long.
    p.draw();
    expect(p.words).not.toContain("Couldn't read this folder.");
    const { since } = p.view.reading;
    since.set("folder", Date.now() - 6000); p.draw();
    has("Still reading the folder");
    await p.settle(); p.draw();
    expect([p.view.error, p.ids.includes("file-new.js"), p.words.includes("Try again")]).toEqual([null, true, false]);
    // The file.
    p.view.show("new.js", p.cx); p.draw();
    since.set("open:new.js", Date.now() - 1000); p.draw();
    has("Opening the file");
    await p.settle(); p.view.code = null; p.view.fileError = "Cannot preview this file"; p.draw();
    p.clicks.get("files-open-again")({}, p.cx);
    expect(p.view.fileError).toBeNull();
    await p.settle();
    p.view.code = null; p.view.fileError = "Binary file · no text preview"; p.draw();
    expect(p.ids).not.toContain("files-open-again");
  }
});

test("files: a refresh says nothing over an empty folder, and another folder starts its own clock", async () => {
  const p = await pane({ ...THEME, ...LOOK }, answers);
  p.view.entries = new Map([["", []]]); p.view.loading = true; p.draw();
  expect(p.words).toContain("Nothing in this folder.");
  p.view.show("slow.js", p.cx); p.draw();
  expect(p.view.reading.since.has("open:slow.js")).toBe(true);
  p.view.reading.since.set("open:slow.js", 0);
  p.view.context = { ...p.view.context }; p.draw();
  expect(p.view.reading.since.get("open:slow.js")).toBeGreaterThan(0);
  await p.settle();
  // A failure slower than the pane's own pace still shows, though the next read starts at once.
  const v = p.view;
  v.show(null); v.entries = new Map(); v.error = "Error: timed out"; v.loading = false; v.reading.again = true; v.context.pollAt = 0;
  v.refreshIfDue = () => { v.loading = true; }; p.draw();
  expect(p.words).toContain("Couldn't read this folder.");
});

test("files look: an open folder says that it is empty, or that it reads", async () => {
  const p = await pane({ ...THEME, ...LOOK }, answers);
  p.view.folders.add("src"); p.view.entries.set("src", []); p.draw();
  expect(p.words).toContain("Empty");
  p.view.entries.delete("src"); p.view.pending.add("src"); p.draw();
  expect(p.words).not.toContain("Reading");
  p.view.reading.since.set("in:src", Date.now() - 400); p.draw();
  expect(p.words).toContain("Reading");
});

test("files rows: the keys move over the tree, open what they are on and copy its path", async () => {
  const p = await pane({ ...THEME, ...LOOK }, answers);
  const press = async (key: string) => { p.view.list.hear(`row-${key}:${Date.now()}`, p.cx); await p.settle(); p.draw(); await p.settle(); };
  p.draw(); await p.settle(); p.draw();
  await press("copy"); await press("open"); // nothing is picked yet
  expect([p.copied, p.view.file]).toEqual([[], null]);
  await press("down"); await press("open");
  expect([p.view.list.at, p.view.folders.has("src")]).toEqual(["src", true]);
  await press("down"); await press("copy"); await press("long");
  expect(p.copied).toEqual(["src/a.js", "/r/src/a.js"]);
  expect(p.scrolled).toEqual([0, 1]);
  p.view.list.opened = 0;
  await press("open");
  expect(p.view.file).toBe("src/a.js");
  expect(p.ran).toEqual([]);
});

test("files rows: the menu says what a file or a folder can do here, in the guide's order", async () => {
  const p = await pane({ ...THEME, ...LOOK }, answers);
  const run: any[] = [];
  const names = async (path: string) => {
    p.ran.length = 0;
    p.view.list.at = path; p.view.list.show(false);
    const [[command, args]] = p.ran as any;
    expect([command, args.copy, args.row]).toEqual(["pane.menu", 1, false]);
    run.push(args.token);
    return args.items.map((x: any) => (x === null ? "-" : x.label));
  };
  p.draw(); await p.settle(); p.draw(); await p.settle();
  p.clicks.get("file-src")({}, p.cx); await p.settle(); p.draw();
  expect(await names("src")).toEqual(["Close folder", "-", "Copy path", "Copy full path", "-", "Show in Finder"]);
  expect(await names("src/a.js")).toEqual(["Open", "See the change", "-", "Copy path", "Copy full path", "-", "Show in Finder"]);
  // The choice comes back by the menu's own number; an older menu's is dropped.
  p.ran.length = 0;
  p.view.list.hear(`row-pick:${run.at(-1)}01`, p.cx);
  expect(p.ran).toEqual([["pane.split", { direction: "down", mod: "astrolabe-diff", props: { bare: true, folder: "/r", on: null, file: "src/a.js" } }]]);
  p.view.list.at = "src/a.js"; p.view.list.show(false); p.ran.length = 0;
  p.view.list.hear(`row-pick:${run.at(-1)}01`, p.cx);
  expect(p.ran).toEqual([]);
  expect(p.view.list.hear("stop:1", p.cx)).toBe(false);
});

test("files: Open on a Markdown file goes to Doc on the astrolabe layout, and to the plain viewer on another", async () => {
  try {
    for (const [layout, mod] of [["astrolabe", "astrolabe-doc"], ["main", "markdown"]]) {
      layoutName = layout;
      for (const theme of [{ ...THEME, ...LOOK }, THEME]) {
        const p = await pane(theme, answers);
        p.view.show("docs/a.md", p.cx); await p.settle(); p.draw(); await p.settle(); p.draw();
        p.ran.length = 0;
        p.clicks.get("files-open-markdown")({}, p.cx);
        expect(p.ran).toEqual([["pane.split", { direction: "right", mod, props: { file: "/r/docs/a.md", on: null } }]]);
      }
    }
    // A layout terminal can't split, so it is a tab.
    const p = await pane({ ...THEME, ...LOOK }, answers);
    focusedOn = { tab: "t1", pane: null, terminal: "1", space: "s1" };
    p.view.list.at = "a.md"; p.view.list.show(false); p.ran.length = 0;
    p.view.show("a.md", p.cx); await p.settle(); p.draw(); await p.settle(); p.draw();
    p.clicks.get("files-open-markdown")({}, p.cx);
    expect(p.ran).toEqual([["tab.new", { mod: "markdown", props: { file: "/r/a.md", on: null } }]]);
  } finally { layoutName = null; focusedOn = null; }
});

test("files: the settings lines at the top of a Markdown file are drawn as code, never as a heading", async () => {
  const source = (await readFile(new URL("filerows.js", dir), "utf8")).match(/const FRONT = .*;\nexport function withFrontMatter[\s\S]*?\n}/)![0].replace("export ", "");
  const drawn = new Function(`${source}; return withFrontMatter;`)() as (text: string) => string;
  expect(drawn("---\nname: a\ndescription: b\n---\n\n# Title\n")).toBe("```yaml\nname: a\ndescription: b\n```\n\n# Title\n");
  expect(drawn("---\r\nname: a\r\n---\r\ntext")).toBe("```yaml\nname: a\n```\r\ntext");
  expect(drawn("---\nnote: ```x```\n---")).toBe("````yaml\nnote: ```x```\n````");
  expect(drawn("\uFEFF---\nLast updated: today\ntags:\n  - a\n\nid: 1\n---\n")).toBe("```yaml\nLast updated: today\ntags:\n  - a\n\nid: 1\n```\n");
  expect(drawn("---\n# who\nname: a\n---\n")).toBe("```yaml\n# who\nname: a\n```\n");
  for (const plain of ["---\n\n# Release 2\n\nNote: breaking\n\n---\n\nrest", "---\n---\n\n# T\n\nwarning: x\n\n---", "---\n## Part one: a\n\nwords\n\n---\nmore", "---\n#tag\ntext\n---\n", "# Title\n\n---\nname: a\n---\n", "---\n\nJust words\n\n---\nmore", "---\nname: never closed\n", ""]) expect(drawn(plain)).toBe(plain);
});

test("files rows: a path goes to the terminal used last, never to a guess between two", async () => {
  const p = await pane({ ...THEME, ...LOOK }, answers);
  const goes = () => {
    p.ran.length = 0; p.view.list.at = "src"; p.view.list.show(false);
    const at = (p.ran as any)[0][1].items.findIndex((x: any) => x?.label === "Put path in the terminal");
    p.ran.length = 0;
    if (at >= 0) p.view.list.menu.items[at].run(p.cx);
    return (p.ran as any).map(([c, a]: any) => [c, a.pane, a.on]);
  };
  p.draw(); await p.settle(); p.draw();
  terminals = [{ tab: "t1", pane: "p1", terminal: "agent" }, { tab: "t1", pane: "p2", terminal: "shell" }, { tab: "t2", pane: "p3", terminal: "far", focused: true }];
  p.draw(); expect(goes()).toEqual([]);
  terminals[2].focused = false; terminals[1].focused = true; p.draw();
  terminals[1].focused = false; p.draw(); // Files has the keyboard now
  expect(goes()).toEqual([["terminal.put_path", "p2", null]]);
  terminals = [...terminals, { tab: "t1", pane: "p9", terminal: null, mod: "files", zoomed: true }]; p.draw(); expect(goes()).toEqual([]); // the terminal is out of sight
  terminals = [{ tab: "t1", pane: "p1", terminal: "box/1" }]; p.draw(); expect(goes()).toEqual([]); // another machine's
  terminals = [];
});

test("files rows: focusing Files itself keeps the folder it shows, so a row's menu stays about it", async () => {
  pinned = false;
  terminals = [{ tab: "t1", pane: "p1", terminal: "1", cwd: "/r/deep" }, { tab: "t1", pane: "p2", terminal: null, mod: "files" }];
  focusedOn = { tab: "t1", pane: "p1", terminal: "1", space: "s1" };
  const p = await pane({ ...THEME, ...LOOK }, answers);
  p.draw(); expect(p.view.root).toBe("/r/deep");
  focusedOn = { tab: "t1", pane: "p2", terminal: null, space: "s1" }; p.draw(); expect(p.view.root).toBe("/r/deep");
  focusedOn = { tab: "t1", pane: "p3", terminal: "9", cwd: "/r/other", space: "s1" }; p.view.context.watch = null; p.draw(); expect(p.view.root).toBe("/r/other");
  pinned = true; terminals = []; focusedOn = null;
});

test("files: opened on a line, it shows the file there, once", async () => {
  at = { file: "src/a.js", line: 2 };
  const p = await pane({ ...THEME, ...LOOK }, answers);
  p.view.width = 800;
  for (let i = 0; i < 8; i++) { p.draw(); await p.settle(); }
  expect([p.view.file, chosen]).toEqual(["src/a.js", [{ start: 4, end: 7 }]]);
  p.view.show(null); p.draw(); await p.settle(); p.draw();
  expect(p.view.file).toBeNull();
  at = { file: "../secret" }; const out = await pane({ ...THEME, ...LOOK }, answers); out.draw(); await out.settle(); expect(out.view.file).toBeNull();
  at = {};
});

const HERE = JSON.stringify([null, "/r"]), DAY: Record<string, string> = { "/r/f1.js": "1\n", "/r/src/a.js": "a\n", "/r/src/deep/b.js": "b\n", "/r/notes.md": "# hi\n" };

test("files remember: a restart opens the folders and the file it had, where they were scrolled to", async () => {
  disk = new Map(); onDisk = { ...DAY }; down = { y: 0, height: 100 };
  try {
    const first = await pane({ ...THEME, ...LOOK }, answers);
    first.view.width = 800; first.draw();
    first.tick(); first.tick(); expect(disk.size).toBe(0); // nothing to say yet
    first.view.toggle("src", first.cx); await first.settle(); first.view.toggle("src/deep", first.cx); await first.settle();
    first.view.show("src/deep/b.js", first.cx); await first.settle(); first.draw(); await first.settle();
    first.went.push(120); down = { y: 60, height: 70 };
    first.tick(); expect(disk.size).toBe(0); // still moving, for all it knows
    first.tick();
    const kept = disk.get("files.places")[HERE];
    // Rows of 28 under 8 of padding: the second is at the top, partly cut off.
    expect({ ...kept, at: 0 }).toEqual({ folders: ["src", "src/deep"], file: "src/deep/b.js", top: 120, row: "src/deep", at: 0 });
    expect(JSON.stringify([...disk])).not.toContain("b\\n"); // names, not what is in them

    down = { y: 0, height: 70 };
    const next = await pane({ ...THEME, ...LOOK }, answers);
    next.view.width = 800;
    // Nothing is written over it while it comes back.
    next.tick(); next.tick();
    expect([[...next.view.folders], next.view.file, next.view.fileError]).toEqual([["src", "src/deep"], "src/deep/b.js", null]);
    for (let i = 0; i < 8; i++) { next.draw(); await next.settle(); }
    expect([next.scrolled, next.went]).toEqual([[3], [120]]); // three rows fit: the fourth in sight puts the second at the top
    expect(disk.get("files.places")[HERE].top).toBe(120);
  } finally { disk = null; onDisk = null; down = { y: 0, height: 100 }; }
});

test("files remember: what is gone is skipped, with no error", async () => {
  disk = new Map([["files.places", { [HERE]: { folders: ["src/deep", "src", "../etc", "old", "old/in"], file: "gone.js", top: 40, row: "gone.js" } }]]); onDisk = { "/r/src/a.js": "a\n", "/r/f1.js": "1\n" };
  try {
    const p = await pane({ ...THEME, ...LOOK }, answers);
    p.draw(); await p.settle(); p.draw(); await p.settle();
    expect([[...p.view.folders], p.view.file, p.view.error, p.scrolled]).toEqual([["src"], null, null, []]);
    // A folder deleted while it was open is closed too.
    onDisk = { "/r/f1.js": "1\n" }; p.view.context.watch = null; p.view.refresh(p.cx); await p.settle();
    expect([[...p.view.folders], p.view.error]).toEqual([[], null]);
  } finally { disk = null; onDisk = null; }
});

test("files remember: a pane opened on a file shows that one, and keeps nothing", async () => {
  disk = new Map([["files.places", { [HERE]: { folders: ["src"], file: "f1.js", top: 0, row: null } }]]); onDisk = { ...DAY }; at = { file: "src/a.js" };
  try {
    const p = await pane({ ...THEME, ...LOOK }, answers), was = JSON.stringify([...disk]);
    p.draw(); await p.settle(); p.tick(); p.tick();
    expect([p.view.file, [...p.view.folders], JSON.stringify([...disk])]).toEqual(["src/a.js", [], was]);
  } finally { disk = null; onDisk = null; at = {}; }
});

test("files remember: a file that can't be read yet is not forgotten, and comes back when it can", async () => {
  const kept = { folders: ["src"], file: "src/a.js", top: 40, row: null, at: 1 };
  disk = new Map([["files.places", { [HERE]: kept }]]); onDisk = { ...DAY, "/r/src/a.js": new Error("not reached") } as any;
  try {
    let wake = () => {};
    const p = await pane({ ...THEME, ...LOOK }, answers, "p1", (ms) => (ms >= 5000 ? new Promise<void>((r) => { wake = r; }) : Promise.resolve()));
    for (let i = 0; i < 20; i++) await Bun.sleep(0);
    p.draw(); p.tick(); p.tick();
    expect([p.view.file, disk.get("files.places")[HERE]]).toEqual([null, kept]);
    p.view.toggle("src", p.cx); p.tick(); p.tick(); // what is done meanwhile is kept with it
    expect(disk.get("files.places")[HERE]).toMatchObject({ folders: [], file: "src/a.js", top: 40 });
    onDisk = { ...DAY }; wake(); for (let i = 0; i < 20; i++) await Bun.sleep(0);
    expect([p.view.file, p.view.fileError]).toEqual(["src/a.js", null]);
  } finally { disk = null; onDisk = null; }
});

test("files remember: another folder's scroll is undone first, and a folder past the limit stays open", async () => {
  disk = new Map([["files.places", { [HERE]: { folders: ["src"], file: null, top: 0, row: "src/deep" } }]]); onDisk = { ...DAY }; down = { y: 300, height: 70 };
  try {
    const p = await pane({ ...THEME, ...LOOK }, answers);
    for (let i = 0; i < 8; i++) { p.draw(); await p.settle(); }
    expect(p.scrolled).toEqual([0, 3]);
    p.view.entries.set("", Array.from({ length: 500 }, (_, i) => ({ name: `a${i}`, dir: true })));
    expect([p.view.gone("src"), p.view.folders.has("src")]).toEqual([true, true]);
  } finally { disk = null; onDisk = null; down = { y: 0, height: 100 }; }
});
