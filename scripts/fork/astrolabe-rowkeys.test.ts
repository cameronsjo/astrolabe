// FORK(text-menu): the shared rows (rowkeys.js): what a menu item and its key do, and when a key is dropped.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const mods = new URL("../../defaults/mods/", import.meta.url);
const canonical = await readFile(new URL("astrolabe-guide/rowkeys.js", mods), "utf8");

function world() {
  let now = 5_000;
  const ran: any[] = [], copied: string[] = [], timers: any[] = [];
  const names = "rows, LINE, item, open, copy, tidy";
  const el = (): any => { const self: any = new Proxy(() => {}, { get: () => () => self }); return self; };
  const body = canonical.replace(/^import .*;\n/gm, "").replace(/^export /gm, "");
  const lib = new Function("div", "copyId", "run", "rowSpot", "RADIUS", "Date", `${body}; return { ${names} };`)(el, () => 4, (c: string, a: any) => ran.push([c, a]), el, { control: 6 }, { now: () => now });
  const cx = { notify() {}, focus_handle: () => ({}), write_to_clipboard: (s: string) => copied.push(s), timer: { after: (_ms: number, f: any) => timers.push(f) } };
  return { ...lib, cx, ran, copied, timers, el, pass: (ms: number) => { now += ms; }, key: (list: any, key: string, late = 0) => list.hear(`row-${key}:${now - late}`, cx) };
}

test("rows: every copy is the same bytes, and its mod reads its keys", async () => {
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/rowkeys.js`, mods), "utf8").catch(() => null);
    if (copy === null) continue;
    expect(copy, `${m}/rowkeys.js`).toBe(canonical);
    if (m === "astrolabe-guide") continue;
    const all = await Promise.all((await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js") && f !== "rowkeys.js").map((f) => readFile(new URL(`${m}/${f}`, mods), "utf8")));
    expect(all.some((s) => /\.hear\(/.test(s)), `${m} never calls hear()`).toBe(true);
  }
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
