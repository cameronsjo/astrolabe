// FORK(astrolabe-home): the home view under a theme that names the look: the dial's runs and arcs
// (dial.js), and what the view draws and runs (homelook.js) on a stand-in element.
import { fileURLToPath } from "node:url";
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import * as D from "../../defaults/mods/astrolabe-projects/dial.js";
import { mix, polar, quarters, strokes } from "../../defaults/mods/astrolabe-projects/draw.js";

const mods = new URL("../../defaults/mods/", import.meta.url);
const at = (h: number, m = 0, s = 0) => new Date(2026, 11, 23, h, m, s).getTime();
const agent = (address: string, status: string, since: number | null, space = "s1") => ({ address, status, since, space });

test("dial: a run opens when an agent works, turns gold when it waits, and closes when it stops", () => {
  const one = D.nextDay(null, [agent("a", "working", at(9))], at(9, 5))!;
  expect(one).toEqual({ day: at(0), at: at(9, 5), runs: [{ a: "a", s: "s1", held: false, from: at(9), to: null }] });
  expect(D.nextDay(one, [agent("a", "working", at(9))], at(9, 5, 40))).toBeNull(); // nothing new: no write
  const two = D.nextDay({ ...one, at: at(10) }, [agent("a", "blocked", at(10))], at(10, 0, 2))!;
  expect(two.runs).toEqual([{ a: "a", s: "s1", held: false, from: at(9), to: at(10) }, { a: "a", s: "s1", held: true, from: at(10), to: null }]);
  const three = D.nextDay({ ...two, at: at(11) }, [agent("a", "idle", at(11))], at(11, 0, 2))!;
  expect(three.runs[1].to).toBe(at(11));
  expect(D.nextDay(three, [agent("a", "idle", at(11))], at(11, 0, 40))).toBeNull();
});

test("dial: a short pause is the same run, a blink isn't kept, and an agent that left stops now", () => {
  const worked = { day: at(0), runs: [{ a: "a", s: "s1", held: false, from: at(9), to: at(9, 30) }] };
  expect(D.nextDay(worked, [agent("a", "working", at(9, 31))], at(9, 31))!.runs).toEqual([{ a: "a", s: "s1", held: false, from: at(9), to: null }]);
  expect(D.nextDay(worked, [agent("a", "working", at(9, 40))], at(9, 40))!.runs.length).toBe(2);
  const open = { day: at(0), runs: [{ a: "a", s: "s1", held: false, from: at(9), to: null }] };
  expect(D.nextDay(open, [agent("a", "done", at(9, 0, 10))], at(9, 0, 10))!.runs[0].to).toBe(at(9, 0, 10)); // kept while it could go on, and not drawn
  expect(D.arcs([{ a: "a", s: "s1", held: false, from: at(9), to: at(9, 0, 10) }], at(9, 1))).toEqual([]);
  expect(D.nextDay({ day: at(0), runs: [{ a: "a", s: "s1", held: false, from: at(9), to: at(9, 0, 10) }] }, [], at(9, 5))!.runs).toEqual([]);
  expect(D.nextDay(open, [], at(9, 20))!.runs[0].to).toBe(at(9, 20));
});

test("dial: a new day starts at midnight, and odd shared state is dropped", () => {
  const eve = { day: at(0) - 86400000, runs: [{ a: "a", s: "s1", held: false, from: at(0) - 3600000, to: null }, { a: "b", s: "s1", held: false, from: at(0) - 7200000, to: at(0) - 3600000 }] };
  expect(D.nextDay(eve, [agent("a", "working", at(0) - 3600000)], at(0, 5))).toEqual({ day: at(0), at: at(0, 5), runs: [{ a: "a", s: "s1", held: false, from: at(0), to: null }] });
  for (const odd of [null, 7, { runs: "x" }, { runs: [null, {}, { a: 1, held: false, from: 1, to: null }, { a: "a", held: false, from: "x", to: null }] }]) expect(D.runsOf(odd, at(9))).toEqual([]);
});

test("dial: noon is on top, midnight at the foot, one track per agent and one project's side by side", () => {
  expect([D.angleOf(at(12)), D.angleOf(at(18)), D.angleOf(at(6)), D.angleOf(at(0))]).toEqual([0, 90, -90, -180]);
  expect(polar(100, 100, 50, 0).map(Math.round)).toEqual([100, 50]);
  const run = (a: string, s: string, from: number, to: number | null, held = false) => ({ a, s, held, from, to });
  const out = D.arcs([run("a", "s1", at(9), at(10)), run("b", "s2", at(11), null), run("c", "s1", at(12), null, true)], at(15));
  expect(out.map((x: any) => [x.track, x.over, x.held, x.a0, x.a1])).toEqual([[0, true, false, -45, -30], [2, false, false, -15, 45], [1, false, true, 0, 45]]);
  // More agents than tracks: the ones that moved last.
  const many = D.arcs(Array.from({ length: 20 }, (_v, i) => run(`x${i}`, "s1", at(8), at(9, i))), at(15));
  expect(new Set(many.map((x: any) => x.track)).size).toBe(D.TRACKS);
  expect(many.every((x: any) => x.a1 >= D.angleOf(at(9, 9)))).toBe(true);
});

test("draw: the copies of Home's shared files are the same bytes", async () => {
  for (const f of ["dial.js", "firstopen.js"]) expect(await readFile(new URL(`astrolabe-asks/${f}`, mods), "utf8"), f).toBe(await readFile(new URL(`astrolabe-projects/${f}`, mods), "utf8"));
  const [ours, ...copies] = await Promise.all(["astrolabe-projects", "astrolabe-asks", "astrolabe-cost", "astrolabe-timeline"].map((m) => readFile(new URL(`${m}/draw.js`, mods), "utf8")));
  for (const copy of copies) expect(copy).toBe(ours);
  expect(ours).not.toMatch(/\bimport\b/);
});

test("dial: an arc is drawn a quarter circle at a time at most", () => {
  expect(quarters(0, 360)).toEqual([90, 180, 270, 360]);
  expect(quarters(0, 180)).toEqual([90, 180]);
  expect(quarters(-45, -30)).toEqual([-30]);
  expect(quarters(10, 10)).toEqual([10]);
  expect(quarters(0, 1e12)).toEqual([90, 180, 270, 360]); // a run that says it ends years from now
});

test("dial: the headline and how the view splits its room", () => {
  expect([0, 1, 2, 12, 13, -1, NaN].map(D.headline)).toEqual(["Nothing needs you", "One needs you", "Two need you", "Twelve need you", "13 need you", "Nothing needs you", "Nothing needs you"]);
  expect(D.split(1172, 844)).toEqual({ list: 612, dial: 480 });
  expect(D.split(1004, 766).list + D.split(1004, 766).dial).toBeLessThan(1004);
  expect(D.split(600, 800)).toEqual({ list: 600, dial: 0 }); // a narrow window has the list only
});

// ---- homelook.js ----

function kit() {
  const el = (kind: string): any => {
    const calls: any[][] = [];
    const self: any = new Proxy({}, { get: (_t, k: string) => k === "calls" ? calls : k === "kind" ? kind : (...a: any[]) => { if (k === "when") { if (a[0]) a[1](self); return self; } calls.push([k, ...a]); return self; } });
    return self;
  };
  const path = (): any => new Proxy({}, { get: (_t, _k, r) => () => r });
  return { el, path };
}
const { el, path } = kit();
const strip = (s: string) => s.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
const read = (f: string) => readFile(new URL(`astrolabe-asks/${f}`, mods), "utf8");
const source = strip(await read("tokens.js")) + strip(await read("parts.js")).replace(/const (star|mix) = /g, "var $1 = ") + strip(await read("homelook.js"));
const { homeLook } = new Function("div", "h_flex", "v_flex", "image", "svg", "shared", "PathBuilder", "Background", "mix", "polar", "strokes", ...Object.keys(D), `${source}\nreturn { homeLook };`)(
  () => el("div"), () => el("div"), () => el("div"), (p: string) => el(p), (p: string) => el(p), () => null, { fill: path, stroke: path }, { linear_gradient: () => "gradient" }, mix, polar, strokes, ...Object.values(D));
(globalThis as any).window = { ...(globalThis as any).window, paint_path: () => el("path") };
const all = (node: any): any[] => [node, ...node.calls.flatMap((c: any[]) => (c[0] === "child" ? [c[1]] : c[0] === "children" ? c[1] : []).flatMap((x: any) => (x?.calls ? all(x) : [])))];
const words = (node: any) => all(node).flatMap((n) => n.calls.filter((c: any[]) => c[0] === "child" && typeof c[1] === "string").map((c: any[]) => c[1]));
const byId = (node: any, id: string) => all(node).find((n) => n.calls.some((c: any[]) => c[0] === "id" && c[1] === id));
const click = (node: any) => node.calls.find((c: any[]) => c[0] === "on_click")[1]({}, { stop_propagation() {} });

const row = (key: string, name: string, status: string, over = {}) => ({ key: `agent-${key}`, name, status, needs: status === "blocked", why: "", meta: "3m", click: { command: "pane.focus", args: { pane: key } }, ...over });
const card = (rows: any[], over = {}) => ({ project: { position: 1, name: "app", openable: true, ...over }, space: { id: "s1" }, rows, more: 0, last: null, actions: [{ id: "new", label: "New agent", run: { command: "start" } }, { id: "diff", label: "Diff", run: { command: "diff" } }] });
async function draw(over: Record<string, unknown> = {}) {
  const t = JSON.parse(await readFile(new URL("../themes/astrolabe-dark.json", mods), "utf8")).colors;
  const ran: any[] = [];
  const act = Object.fromEntries(["go", "openProject", "action", "other", "reopen", "start"].map((k) => [k, (...a: any[]) => ran.push([k, ...a])]));
  const view = homeLook(t, {
    width: 1172, height: 844, needs: { n: 1, unsure: "", els: [el("div").child("the lists")] }, scroll: {}, focus: {}, onKey: () => {}, runs: [{ a: "p1", s: "s1", held: true, from: at(9), to: null }], now: at(10), usage: 38, stats: { agents: "2 agents", spend: "$1.00", limit: "38%" },
    list: [card([row("p1", "Fix login", "blocked", { why: "Approval" }), row("p2", "Docs", "working")])], steps: { p2: [{ name: "A", state: "done" }, { name: "B", state: "now" }] },
    colors: { s1: "ansi6" }, waits: () => "4m", message: "", last: null, act, hovered: null, onHover: () => {}, ...over,
  });
  return { view, ran };
}

test("home look: what needs you leads, then each agent with its steps and the dial", async () => {
  const { view, ran } = await draw();
  const text = words(view);
  for (const w of ["One needs you", "Stopped until you answer.", "the lists", "Fix login", "waits 4m", "Docs", "3m", "38%", "usage", "New agent"]) expect(text).toContain(w);
  expect(text.indexOf("the lists")).toBeLessThan(text.indexOf("Fix login"));
  expect(all(view).some((n) => n.kind.endsWith("dial.svg")) && all(view).some((n) => n.kind.endsWith("corgi.svg"))).toBe(true);
  expect(all(view).flatMap((n) => n.calls).some((c: any[]) => c[0] === "tooltip" && c[1] === "1 of 2 steps done · On: B")).toBe(true);
  click(byId(view, "home-row-1-agent-p1"));
  expect(ran).toEqual([["go", { command: "pane.focus", args: { pane: "p1" } }]]);
  expect(text).not.toContain("Diff"); // a project's buttons come up under the pointer
  // Never "Nothing needs you" while that isn't known.
  const unsure = words((await draw({ needs: { n: 0, unsure: "Checking what needs you", els: [] } })).view);
  expect(unsure).toContain("Checking what needs you");
  expect(unsure).not.toContain("Stopped until you answer.");
});

test("home look: a project's buttons show under the pointer, and stay while nothing runs there", async () => {
  expect(words((await draw({ hovered: 1 })).view)).toContain("Diff");
  const { view, ran } = await draw({ list: [card([])], needs: { n: 0, unsure: "", els: [] } });
  expect(words(view)).toContain("Diff");
  click(byId(view, "home-card-1-diff"));
  expect(ran[0][0]).toBe("action");
});

test("home look: no room for the dial shows the numbers in words; no project offers a folder; a bad one says why", async () => {
  const narrow = words((await draw({ width: 600 })).view);
  expect(narrow).toContain("2 agents · $1.00 today · 38% of limit");
  expect(narrow).not.toContain("usage");
  const empty = await draw({ list: [], needs: { n: 0, unsure: "", els: [] }, usage: null, message: "projects.json: not valid" });
  for (const w of ["Nothing needs you", "Open a folder…", "projects.json: not valid", "–"]) expect(words(empty.view)).toContain(w);
  expect(words((await draw({ list: [card([], { openable: false, exists: false })] })).view)).toContain("Folder not found");
});

test("dial: time nobody looked is not work, and an agent that worked through it is one run", () => {
  const eve = { day: at(0), at: at(9, 30), runs: [{ a: "a", s: "s1", held: false, from: at(9), to: null }] };
  // The app was closed from 9:30 to 17:00: gone, or started anew since, ends when last seen.
  expect(D.nextDay(eve, [], at(17))!.runs).toEqual([{ ...eve.runs[0], to: at(9, 30) }]);
  expect(D.nextDay(eve, [agent("a", "working", at(16))], at(17))!.runs.map((r: any) => [r.from, r.to])).toEqual([[at(9), at(9, 30)], [at(16), null]]);
  expect(D.nextDay(eve, [agent("a", "working", at(9))], at(17))!.runs).toEqual(eve.runs);
  // While it goes on, the last look is kept fresh.
  expect(D.nextDay(eve, [agent("a", "working", at(9))], at(9, 30, 40))).toBeNull();
  expect(D.nextDay(eve, [agent("a", "working", at(9))], at(9, 31))!.at).toBe(at(9, 31));
  // With everyone idle too, or on a day with no run yet, so the needle still moves.
  const idle = { ...eve, runs: [{ ...eve.runs[0], to: at(9, 30) }] };
  expect(D.nextDay(idle, [agent("a", "idle", at(9, 30))], at(9, 31))!.at).toBe(at(9, 31));
  expect(D.nextDay({ ...eve, runs: [] }, [agent("a", "idle", at(9))], at(9, 31))!.at).toBe(at(9, 31));
});

test("dial: short bursts with short pauses are one long run", () => {
  let day: any = null;
  for (let s = 0; s < 3600; s += 2) {
    const since = Math.floor(s / 22) * 22, busy = s - since < 20;
    day = D.nextDay(day, [agent("a", busy ? "working" : "idle", at(9, 0, busy ? since : since + 20))], at(9, 0, s)) ?? day;
  }
  expect(day.runs.length).toBe(1);
  expect(day.runs[0].from).toBe(at(9));
});

test("home look: a project's folder, its last session, and a last session no card shows keep their words", async () => {
  const text = words((await draw({
    list: [{ ...card([]), where: "~/code/app", ago: "last session 2h ago" }, { ...card([], { position: 2, name: "api" }), where: "box" }],
    last: { name: "old", program: "claude", ago: "3h ago", folder: "/x/old" },
  })).view);
  for (const w of ["~/code/app · last session 2h ago", "box · nothing running", "Reopen old · claude · 3h ago"]) expect(text).toContain(w);
});

// A bare number there is a multiple of the text size: 50 pushed the whole view out of the window.
test("mods give a line height in px as words, not as a bare number", async () => {
  const bad: string[] = [];
  for await (const file of new Bun.Glob("**/*.js").scan({ cwd: fileURLToPath(mods) }))
    for (const [, arg] of (await readFile(new URL(file, mods), "utf8")).matchAll(/\.line_height\(\s*([^)]*)/g))
      if (!/^["'`]/.test(arg) && !(Number(arg) < 4)) bad.push(`${file}: ${arg}`);
  expect(bad).toEqual([]);
});
