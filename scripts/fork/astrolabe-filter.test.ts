// FORK(filter): the shared filter box (rowfilter.js), and what the Files tree's looks through (files/everyfile.js).
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const mods = new URL("../../defaults/mods/", import.meta.url);
const canonical = await readFile(new URL("../shared/rowfilter.js", mods), "utf8");
const bare = (text: string) => text.replace(/^import .*;\n/gm, "").replace(/^export /gm, "");
let safe = true, run: (...a: any[]) => Promise<any>;
const { gitFiles, parseFiles, plain, search, SHOWN } = new Function("exec", "READ", "safeConfig", `${bare(await readFile(new URL("files/everyfile.js", mods), "utf8"))}; return { gitFiles, parseFiles, plain, search, SHOWN };`)((...a: any[]) => run(...a), ["-r"], async () => safe);

function world(on: any = {}) {
  let now = 5_000, at: string | null = "p1";
  const fired: any = {}, timers: any[] = [], log: string[] = [];
  const box: any = { text: "", on: (k: string, f: any) => { fired[k] = f; }, value: () => box.text, set_value: (s: string) => { box.text = s; }, focus: () => log.push("focus"), set_selected_range: (r: any) => log.push(`${r.start}-${r.end}`) };
  const Filter = new Function("div", "h_flex", "Input", "InputState", "RADIUS", "TEXT", "liftText", "sink", "focused", "panes", "Date", `${bare(canonical)}; return Filter;`)(null, null, null, { new: () => box }, {}, {}, null, null, () => ({ pane: at }), () => [{ pane: "p1", mod: "files", terminal: null }, { pane: "p2", mod: null, terminal: "t1" }, { pane: "p3", mod: "astrolabe-diff", terminal: null }], { now: () => now });
  const list: any = { at: null, shown: false, heard: [], picked: 0, letGo: () => { const had = list.picked > 0; list.picked = 0; return had; }, hear: (text: string) => list.heard.push(text) };
  const cx: any = { notify() {}, timer: { after: (_ms: number, f: any) => timers.push(f) } };
  const filter = new Filter({ mod: "files", list, can: () => true, top: () => log.push("top"), back: () => log.push("back"), ...on });
  const letter = (c: string, late = 0) => filter.hear(`filter-${c.codePointAt(0)!.toString(16)}:${now - late}`, cx);
  return { timers, go: (pane: string | null) => { at = pane; }, filter, list, cx, log, box, letter, find: () => filter.hear(`find:${now}`, cx), type: (s: string) => { box.text = s; fired.change(null, cx); }, enter: () => fired.submit({}, cx), run: () => timers.splice(0).forEach((f) => f(cx)) };
}

test("filter: shared rowfilter.js has no per-mod duplicates, and every mod importing it uses all of it", async () => {
  let users = 0;
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/rowfilter.js`, mods), "utf8").catch(() => null);
    expect(copy, `${m}/rowfilter.js`).toBeNull();
    if (m === "astrolabe-kit") continue; // hands it on (astrolabe-kit.test.ts)
    const all = await Promise.all((await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js")).map((f) => readFile(new URL(`${m}/${f}`, mods), "utf8")));
    if (!all.some((s) => /from "astrolabe\/rowfilter(?:\.js)?"/.test(s))) continue;
    users++;
    for (const call of ["hear", "keep", "settle", "bar", "area", "none"]) expect(all.some((s) => new RegExp(`filter\\.${call}\\(`).test(s)), `${m} never calls filter.${call}`).toBe(true);
  }
  expect(users).toBe(3);
});

test("filter: letters typed before the box has the keyboard are all kept", () => {
  const w = world();
  expect(w.letter("R")).toBe(true); w.letter("é");
  expect([w.filter.shown, w.filter.words, w.box.text]).toEqual([true, "ré", "Ré"]);
  w.run();
  expect(w.log).toEqual(["focus", "2-2", "focus", "2-2"]);
  expect(w.filter.has("aRÉb")).toBe(true);
  expect(w.filter.hear("row-down:5000", w.cx)).toBe(false);
});

test("filter: a late letter, and one with no list on screen, do nothing", () => {
  const w = world(); w.letter("r", 500); expect(w.filter.shown).toBe(false);
  const off = world({ can: () => false }); off.letter("r"); expect(off.filter.shown).toBe(false);
});

test("filter: ⌘F opens it empty, or is left to Find", () => {
  const w = world(); expect(w.find()).toBe(true); expect([w.filter.shown, w.filter.words]).toEqual([true, ""]);
  w.type("re"); w.find(); w.log.length = 0; w.run(); expect(w.log.at(-1)).toBe("0-2"); // picked, to type others
  const other = world({ finds: () => false }); expect(other.find()).toBe(false); expect(other.filter.shown).toBe(false);
});

test("filter: new words pick the first row; the same words keep the row picked while it is there", () => {
  const w = world();
  w.filter.settle(["a"]); expect(w.list.at).toBe(null); // no words, nothing picked
  w.letter("r"); w.filter.settle(["a", "b"]); expect([w.list.at, w.list.shown]).toEqual(["a", true]);
  w.list.at = "b"; w.filter.settle(["a", "b"]); expect(w.list.at).toBe("b");
  w.type("x"); w.filter.settle([]); expect(w.list.at).toBe(null);
  w.enter(); expect(w.list.heard).toEqual(["row-open:5000"]);
});

test("filter: rows that come later for the same words are led by their best, unless the person moved or pressed elsewhere", () => {
  const w = world();
  w.letter("r"); w.filter.settle(["m"]); w.filter.settle(["b", "m"]); expect(w.list.at).toBe("b");
  w.list.at = "m"; w.filter.settle(["a", "m"]); expect(w.list.at).toBe("m");
  w.list.at = "line 4"; w.filter.settle(["a", "m"]); expect(w.list.at).toBe("line 4"); // a row of the pane's other list
  expect(w.log.filter((x) => x === "top").length).toBe(2);
});

test("filter: the same words typed again pick the first row again", () => {
  const w = world();
  w.letter("r"); w.filter.settle(["a", "b"]); w.type(""); w.list.at = null; w.type("r"); w.filter.settle(["a", "b"]);
  expect(w.list.at).toBe("a");
  w.type("re"); w.filter.settle(["z"], "r"); expect(w.list.at).toBe("a"); // the last words' rows, still on screen
});

test("filter: in a side panel, whatever pane is focused beside it, no box opens", () => {
  for (const pane of ["p2", "p3", null]) { // null: a terminal that is a block of the layout
    const w = world(); w.go(pane);
    expect([w.letter("r"), w.find(), w.filter.shown]).toEqual([true, true, false]);
  }
});

test("filter: Return before the box has the keyboard waits for the rows too", () => {
  const w = world(); w.letter("r"); w.list.at = "old";
  expect(w.filter.hear("row-open:4000", w.cx)).toBe(true); expect(w.timers.length).toBe(1); // too late
  expect(w.filter.hear("row-open:5000", w.cx)).toBe(true); expect(w.list.heard).toEqual([]);
  w.filter.settle(["a"]); w.run(); expect([w.list.at, w.list.heard]).toEqual(["a", ["row-open:5000"]]);
  expect(w.filter.hear("row-open:5000", w.cx)).toBe(false);
});

test("filter: Return waits for the rows of the words in the box, and not for ever", () => {
  const w = world();
  w.letter("r"); w.filter.settle(["a"]); w.type("re"); w.run(); w.enter();
  expect(w.list.heard).toEqual([]);
  w.filter.settle(["b"], "re"); w.run(); expect(w.list.heard).toEqual(["row-open:5000"]);
  w.type("rex"); w.enter(); for (let i = 0; i < 20; i++) w.run(); w.filter.settle([], "rex"); w.run();
  expect(w.list.heard.length).toBe(1);
});

test("filter: the box doesn't take the keyboard from a pane the person has gone to", () => {
  const w = world(); w.letter("r"); w.go("p2"); w.run(); expect(w.log).toEqual([]);
});

test("filter: Escape and another folder turn it off, and it starts empty again", () => {
  const w = world();
  w.filter.keep("one"); w.letter("r"); w.filter.keep("one"); expect(w.filter.shown).toBe(true);
  w.filter.close(w.cx); expect([w.filter.shown, w.filter.words, w.log.at(-1)]).toEqual([false, "", "back"]);
  w.letter("q"); expect(w.box.text).toBe("q");
  w.filter.keep("two"); expect([w.filter.shown, w.filter.words]).toEqual([false, ""]);
});

test("files: git's list keeps odd names, drops nested repos and twins, and a name cut short", () => {
  const s = (path: string, mode = "100644") => `${mode} ${"a".repeat(40)} 1\t${path}\0`;
  expect(parseFiles(s("lib/x.rs") + s("lib/x.rs") + s("vendor/g", "160000") + s("t\tb") + "100644 aa 0\thalf", "a b\n.md\0sub/\0")).toEqual({ paths: ["a b\n.md", "lib/x.rs", "t\tb"], more: true });
  expect(parseFiles("", "a\0")).toEqual({ paths: ["a"], more: false });
  expect(parseFiles("", "")).toEqual({ paths: [], more: false });
  expect(plain("a\u202eb\nc\u200bé 中.md")).toBe("a\\u{202e}b\\u{a}c\\u{200b}é 中.md");
});

test("files: git is asked with the read-only flags, never in a repo whose config could fetch, and says why it can't", async () => {
  const asked: string[] = [];
  const git = (over: any = {}) => async (_c: string, args: string[]) => { asked.push(args.join(" ")); return { code: 0, stdout: args.includes("--others") ? "new.md\0" : args.includes("--stage") ? "100644 a 0\told.md\0" : "true\n", stderr: "", ...(over[args[1]] ?? {}) }; };
  run = git(); expect(await gitFiles("/r", null)).toEqual({ paths: ["new.md", "old.md"], more: false });
  expect(asked.every((a) => a.startsWith("-r "))).toBe(true);
  asked.length = 0; safe = false; expect((await gitFiles("/r", null)).why).toContain("download"); safe = true;
  expect(asked.some((a) => a.includes("ls-files"))).toBe(false);
  run = git({ "rev-parse": { code: 128, stderr: "fatal: not a git repository" } }); expect((await gitFiles("/r", null)).why).toBe("this isn't a git repository");
  run = git({ "ls-files": { code: 128 } }); expect((await gitFiles("/r", null)).why).toBe("git couldn't list the rest");
});

test("files: a match in the name goes before one in a folder", async () => {
  const paths = ["retry/z.rs", "src/RETRY.rs", "docs/retries.md", "README.md", "a/retry/b/c.rs"], go = async () => true;
  expect(await search(paths, "retr", go)).toEqual({ paths: ["docs/retries.md", "src/RETRY.rs", "a/retry/b/c.rs", "retry/z.rs"], count: 4 });
  expect((await search(paths, "docs/ret", go)).paths).toEqual(["docs/retries.md"]);
  expect((await search(paths, "nope", go))).toEqual({ paths: [], count: 0 });
});

test("files: a big folder is looked through in turns, and stops when the words change", async () => {
  const paths = Array.from({ length: 12_000 }, (_, i) => `f${i}.rs`);
  let turns = 0;
  const all = await search(paths, "f", async () => { turns++; return true; });
  expect([turns, all.count, all.paths.length]).toEqual([2, 12_000, SHOWN]);
  expect(await search(paths, "f", async () => false)).toBe(null);
});

test("filter: Escape lets go of the rows picked first, and new words do too", () => {
  const w = world(); let key: any; w.filter.area({ on_key_down: (f: any) => { key = f; } });
  const esc = () => { let stopped = false; key({ key: "escape" }, { ...w.cx, stop_propagation() { stopped = true; } }); return stopped; };
  expect(esc()).toBe(false); // nothing to let go of: the pane's own
  w.letter("r"); w.list.picked = 2;
  expect([esc(), w.filter.shown]).toEqual([true, true]); expect([esc(), w.filter.shown]).toEqual([true, false]);
  w.letter("r"); w.list.picked = 2; w.type("re"); expect(w.list.picked).toBe(0);
});
