// FORK(text-menu): the shared rows (rowkeys.js): what a menu item and its key do, and when a key is dropped.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const mods = new URL("../../defaults/mods/", import.meta.url);
const canonical = await readFile(new URL("../shared/rowkeys.js", mods), "utf8");

function world() {
  let now = 5_000;
  const ran: any[] = [], copied: string[] = [], timers: any[] = [];
  const names = "rows, LINE, item, open, copy, copyPaths, tidy";
  const el = (): any => { const self: any = new Proxy(() => {}, { get: () => () => self }); return self; };
  const body = canonical.replace(/^import .*;\n/gm, "").replace(/^export /gm, "");
  const lib = new Function("div", "copyId", "run", "rowSpot", "RADIUS", "sink", "Date", `${body}; return { ${names} };`)(el, () => 4, (c: string, a: any) => ran.push([c, a]), el, { control: 6 }, null, { now: () => now });
  const cx = { notify() {}, focus_handle: () => ({}), write_to_clipboard: (s: string) => copied.push(s), timer: { after: (_ms: number, f: any) => timers.push(f) } };
  return { ...lib, cx, ran, copied, timers, el, pass: (ms: number) => { now += ms; }, key: (list: any, key: string, late = 0) => list.hear(`row-${key}:${now - late}`, cx) };
}

test("rows: shared rowkeys.js has no per-mod duplicates, and every mod importing it reads its keys", async () => {
  let users = 0;
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/rowkeys.js`, mods), "utf8").catch(() => null);
    expect(copy, `${m}/rowkeys.js`).toBeNull();
    if (m === "astrolabe-guide" || m === "astrolabe-kit") continue;
    const all = await Promise.all((await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js")).map((f) => readFile(new URL(`${m}/${f}`, mods), "utf8")));
    if (!all.some((s) => /from "astrolabe\/rowkeys(?:\.js)?"/.test(s))) continue;
    users++;
    expect(all.some((s) => /\.hear\(/.test(s)), `${m} never calls hear()`).toBe(true);
  }
  expect(users).toBeGreaterThan(2);
});

test("rows: rowplaces.js is shared across files and astrolabe-diff, and offers a pane only when it is clear which", async () => {
  const shared = await readFile(new URL("../shared/rowplaces.js", mods), "utf8");
  for (const [m, f] of [["files", "filerows.js"], ["astrolabe-diff", "diffrows.js"]] as const) {
    expect(await readFile(new URL(`${m}/rowplaces.js`, mods), "utf8").catch(() => null)).toBeNull();
    expect(await readFile(new URL(`${m}/${f}`, mods), "utf8")).toContain('from "astrolabe/rowplaces.js"');
  }
  let all: any[] = []; const ran: any[] = [];
  const { note, places } = new Function("focused", "panes", "run", "item", `${shared.replace(/^import .*;\n/gm, "").replace(/^export /gm, "")}; return { note, places };`)(() => ({ tab: "t" }), () => all, (c: string, a: any) => ran.push([c, a]), (label: string, run: any) => ({ label, run }));
  const pane = (pane: string, more: any) => ({ pane, tab: "t", terminal: null, ...more }), chat = (id: string, more = {}) => pane(id, { mod: "astrolabe-session", ...more });
  const labels = (view: any, files = ["/r/a", "/r/b"]) => places(view, files).filter(Boolean).map((x: any) => x.label);
  all = [chat("c1"), pane("p1", { terminal: "t1" }), pane("p2", { terminal: "box/t1" })];
  expect(labels({})).toEqual(["Mention 2 in Chat", "Put 2 paths in the terminal"]);
  expect(labels({}, ["/r/a"])).toEqual(["Mention in Chat", "Put path in the terminal"]);
  places({ on: "box" }, ["/r/a"]).filter(Boolean).forEach((x: any) => x.run());
  expect(ran).toEqual([["terminal.put_path", { path: "/r/a", pane: "p2", on: "box" }]]); // Chat's agent isn't there
  all = [chat("c1"), chat("c2", { focused: true })];
  const view = {}; expect(labels(view)).toEqual([]); // two, none used
  note(view); all[1].focused = false; places(view, ["/r/a"])[0].run(); expect(ran.at(-1)[1].pane).toBe("c2");
  all = [chat("c1"), pane("f", { mod: "files", zoomed: true })]; expect(labels({})).toEqual([]);
});

test("rows: a line never stands first, last or twice, whatever is left out around it", () => {
  const w = world(), a = w.item("A", () => {}), b = w.item("B", () => {});
  expect(w.tidy([w.LINE, a, w.LINE, false, w.LINE, b, undefined, w.LINE])).toEqual([a, w.LINE, b]);
  expect(w.tidy([w.LINE, false])).toEqual([]);
});

test("rows: a copy drops what a terminal would run, and keeps lines only where they belong", () => {
  const w = world();
  w.copy("Copy path", "a\nrm -rf\x1b[0m b").run(w.cx);
  w.copy("Copy question", "one\ntwo\r", { lines: true }).run(w.cx);
  expect(w.copied).toEqual(["arm -rf[0m b", "one\ntwo"]);
  expect(w.copy("Copy link", "").off).toBe(true);
  expect(w.copy("Copy path", "a\nb", { exact: true }).off).toBe(true); // "ab" is another file
});

test("rows: the keys go round the rows as drawn, and act on the one they are on", () => {
  const w = world(), opened: string[] = [], moved: any[] = [];
  const list = w.rows(w.cx, (id: string) => [w.open(() => opened.push(id)), w.LINE, w.copy("Copy", id), w.copy("Copy all", null, { long: true })], { moved: (id: string, i: number) => moved.push([id, i]) });
  const draw = (...ids: string[]) => { list.start("one"); for (const id of ids) list.row({}, id, w.el()); };
  draw("a", "b", "b", "c"); // built twice, listed once
  w.key(list, "up"); expect(list.at).toBe("c");
  w.key(list, "down"); w.key(list, "down"); expect(moved).toEqual([["c", 2], ["a", 0], ["b", 1]]);
  w.key(list, "open"); w.pass(500); w.key(list, "open"); w.pass(30); w.key(list, "open");
  expect(opened).toEqual(["b"]); // held down
  w.pass(800); w.key(list, "open"); expect(opened).toEqual(["b", "b"]);
  w.key(list, "up"); w.key(list, "down"); w.key(list, "open"); expect(opened).toEqual(["b", "b", "b"]); // let go between
  w.key(list, "copy"); w.key(list, "long"); expect(w.copied).toEqual(["b"]); // nothing longer to copy
  w.key(list, "down", 500); expect(list.at).toBe("b"); // pressed for something else by now
  draw("a", "c"); w.key(list, "copy"); expect(w.copied).toEqual(["b"]); // its row has gone
  w.key(list, "down"); expect(list.at).toBe("a");
  w.key(list, "menu"); expect(w.ran).toEqual([]);
  w.timers.shift()(); expect(w.ran[0][1]).toMatchObject({ copy: 4, row: true, items: [{ label: "Open", key: "open" }, null, { key: "copy" }, { off: true }] });
});

test("rows: rows that aren't drawn, or are of something else now, take no key and no choice", () => {
  const w = world(), opened: string[] = [];
  const list = w.rows(w.cx, (id: string) => [w.open(() => opened.push(id))]);
  const draw = (source: string, ...ids: string[]) => { list.start(source); for (const id of ids) list.row({}, id, w.el()); };
  draw("one", "a"); w.key(list, "down");
  draw("one"); w.key(list, "open"); w.key(list, "down"); expect(opened).toEqual([]);
  draw("one", "a"); list.show(false);
  const token = w.ran[0][1].token;
  draw("two", "a"); list.hear(`row-pick:${token}00`, w.cx); w.key(list, "open"); w.key(list, "copy"); expect(opened).toEqual([]);
  draw("two", "a"); w.key(list, "down"); list.show(false);
  list.hear(`row-pick:${token}00`, w.cx); expect(opened).toEqual([]); // an older menu's
  list.hear(`row-pick:${token + 1}00`, w.cx); expect(opened).toEqual(["a"]);
});

// A list of several kinds: "a1" is of the list "a"; "x" is never picked with others.
function picking(more: any = {}) {
  const w = world(), done: string[] = [];
  const list = w.rows(w.cx, (id: string) => [w.open(() => done.push(`open ${id}`)), w.copy("Copy", id)], { group: (ids: string[]) => [w.copy(`Copy ${ids.length}`, ids.join())], kin: (id: string) => (id[0] === "x" ? null : id[0]), refuse: (id: string) => done.push(`no ${id}`), focus: () => done.push("focus"), ...more });
  const draw = (...ids: string[]) => { list.start("one"); for (const id of ids) list.row({}, id, w.el()); };
  draw("x", "a1", "a2", "a3", "a4", "b1", "b2");
  const click = (id: string, modifiers: any = {}) => { const e = { modifiers }; if (!list.taker(e)) list.pressed(id); list.click(id, () => done.push(`go ${id}`))(e, w.cx); };
  return { ...w, list, done, draw, click, one: (id: string) => click(id, { platform: true }), to: (id: string) => click(id, { shift: true }) };
}

test("rows: ⌘-click takes rows in and out, with the one the keys are on first; a plain click lets go", () => {
  const w = picking();
  w.click("a1"); w.one("a3"); expect(w.list.picks()).toEqual(["a1", "a3"]);
  w.one("a1"); w.one("a3"); expect(w.list.picks()).toEqual([]);
  w.one("a3"); expect(w.list.picks()).toEqual(["a3"]); // the ones taken out stay out
  w.one("a1"); w.one("a4"); w.one("a4"); expect([w.list.picks(), w.list.at]).toEqual([["a1", "a3"], "a3"]); // the keys go to one still picked
  w.list.letGo(w.cx); w.one("a2"); expect(w.list.picks()).toEqual(["a2"]); // after Escape too
  w.one("b1"); expect(w.list.picks()).toEqual(["b1"]); // of another list
  w.one("x"); expect([w.list.picks(), w.done]).toEqual([["b1"], ["go a1", "no x"]]);
  w.click("a2"); expect([w.list.picks(), w.done.at(-1), w.list.at]).toEqual([[], "go a2", "a2"]);
  const plain = picking({ group: null }); plain.one("a1"); expect([plain.list.picks(), plain.done]).toEqual([[], ["go a1"]]);
});

test("rows: a picked one that can no longer be picked with others is let go at the next draw", () => {
  let asks = "";
  const w = picking({ kin: (id: string) => (id === asks ? null : "a") });
  w.one("a1"); w.one("a2"); w.one("a3"); asks = "a2"; w.draw("a1", "a2", "a3");
  expect([w.list.picks(), w.list.taking, w.list.itemsOf("a1")[0].label]).toEqual([["a1", "a3"], ["a1", "a3"], "Copy 2"]);
});

test("rows: ⇧ takes all between from the same place, by click and by key, within one list", () => {
  const w = picking();
  w.click("a3"); w.to("a1"); expect(w.list.picks()).toEqual(["a1", "a2", "a3"]);
  w.to("a4"); expect(w.list.picks()).toEqual(["a3", "a4"]);
  w.to("b2"); expect(w.list.picks()).toEqual(["b2"]);
  w.click("a2"); w.key(w.list, "grow-down"); w.key(w.list, "grow-down"); expect(w.list.picks()).toEqual(["a2", "a3", "a4"]);
  w.key(w.list, "grow-down"); expect([w.list.picks(), w.list.at]).toEqual([["a2", "a3", "a4"], "a4"]); // the list ends there
  w.key(w.list, "grow-up"); expect([w.list.picks(), w.done.at(-1)]).toEqual([["a2", "a3"], "focus"]);
  w.key(w.list, "all"); expect(w.list.picks()).toEqual(["a1", "a2", "a3", "a4"]);
  w.key(w.list, "down"); expect([w.list.picks(), w.list.at]).toEqual([[], "a4"]);
  w.list.at = null; w.key(w.list, "all"); expect([w.list.picks().length, w.list.at]).toEqual([4, "a1"]);
  expect([w.list.letGo(w.cx), w.list.letGo(w.cx)]).toEqual([true, false]);
  // On a row beside these ones, ⇧ and an arrow take nothing.
  w.list.hold(["line"]); w.list.at = "line"; w.key(w.list, "grow-down"); w.list.at = null; w.key(w.list, "grow-up"); expect(w.list.picks()).toEqual([]);
  w.list.start("one"); w.key(w.list, "all"); expect(w.list.picks()).toEqual([]);
});

test("rows: the menu and the keys are for all the picked rows still there, or the one pressed beside them", () => {
  const w = picking(); w.click("a1"); w.to("a3");
  w.key(w.list, "copy"); expect(w.copied).toEqual(["a1,a2,a3"]);
  w.key(w.list, "open"); expect(w.done.at(-1)).toBe("open a3"); // no item of theirs is on Return
  w.draw("a1", "a3", "a4"); w.list.press("a1", w.cx); expect(w.ran.at(-1)[1].items.map((x: any) => x.label)).toEqual(["Copy 2"]);
  w.draw("a1", "a3", "a4"); expect([w.list.dragged("a1"), w.list.dragged("a4")]).toEqual([["a1", "a3"], ["a4"]]);
  w.list.press("a4", w.cx); expect([w.list.picks(), w.ran.at(-1)[1].items.length]).toEqual([[], 2]);
  const many = Array.from({ length: 51 }, (_, i) => `a${i}`);
  w.draw(...many); w.key(w.list, "all"); w.draw(...many); expect(w.list.dragged("a7")).toEqual([]);
  const drags: any[] = [], el = { drag_paths: (paths: string[], on: any) => (drags.push(paths, on), "drags") };
  expect([w.list.drag("a7", el, (id: string) => `/${id}`), w.list.drag("z", el, (id: string) => `/${id}`), drags]).toEqual([el, "drags", [["/z"], { on: null }]]);
  w.draw("a1", "a2"); w.draw("a1", "a2"); w.draw(...many); expect(w.list.picks()).toEqual(["a1", "a2"]); // out of sight, it is let go
  w.list.start("two"); expect(w.list.picks()).toEqual([]);
});

test("rows: several paths are copied a line each, and none when one can't be exact", () => {
  const w = world();
  w.copyPaths("Copy", ["a b", "c"]).run(w.cx); expect(w.copied).toEqual(["a b\nc"]);
  expect([w.copyPaths("Copy", ["a", "c"]).off, w.copyPaths("Copy", ["a", "b\nc"]).off]).toEqual([false, true]);
});
