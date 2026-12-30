// FORK(astrolabe-home): the home view under a theme that names the look: where each project's
// constellation goes (constellations.js), and what the view draws and runs (homelook.js) on a stand-in element.
import { fileURLToPath } from "node:url";
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import * as D from "../../defaults/mods/astrolabe-asks/constellations.js";
import { quarters } from "../../defaults/shared/draw.js";

const mods = new URL("../../defaults/mods/", import.meta.url);
const shared = new URL("../../defaults/shared/", import.meta.url);
const star = (key: string, status = "working") => ({ key, name: key, status, needs: status === "blocked", click: null });
const many = (n: number, status = "working") => Array.from({ length: n }, (_v, i) => star(`a${String(i).padStart(2, "0")}`, status));

test("draw: Home's shared firstopen.js and draw.js live in defaults/shared with no per-mod copies", async () => {
  for (const m of ["astrolabe-asks", "astrolabe-projects"]) expect(await readFile(new URL(`${m}/firstopen.js`, mods), "utf8").catch(() => null)).toBeNull();
  for (const m of ["astrolabe-projects", "astrolabe-asks", "astrolabe-cost", "astrolabe-timeline"]) expect(await readFile(new URL(`${m}/draw.js`, mods), "utf8").catch(() => null)).toBeNull();
  const ours = await readFile(new URL("draw.js", shared), "utf8");
  expect(ours).not.toMatch(/\bimport\b/);
  expect((await readFile(new URL("firstopen.js", shared), "utf8")).length).toBeGreaterThan(0);
});

test("draw: an arc is drawn a quarter circle at a time at most", () => {
  expect(quarters(0, 360)).toEqual([90, 180, 270, 360]);
  expect(quarters(0, 180)).toEqual([90, 180]);
  expect(quarters(-45, -30)).toEqual([-30]);
  expect(quarters(10, 10)).toEqual([10]);
  expect(quarters(0, 1e12)).toEqual([90, 180, 270, 360]); // a run that says it ends years from now
});

test("sky: the headline and how the view splits its room", () => {
  expect([0, 1, 2, 12, 13, -1, NaN].map(D.headline)).toEqual(["Nothing needs you", "One needs you", "Two need you", "Twelve need you", "13 need you", "Nothing needs you", "Nothing needs you"]);
  expect(D.split(1172, 844)).toEqual({ list: 612, sky: 560 });
  expect(D.split(600, 800)).toEqual({ list: 600, sky: 0 }); // a narrow window has the list only
  expect(D.split(1172, 300).sky).toBe(0); // and a low one
});

test("sky: a shape for every count, each star on a line, and no two in one place", () => {
  for (let n = 1; n <= 40; n++) {
    const { at, lines } = D.shape(n);
    expect(at.length).toBe(Math.min(n, D.STARS_MAX));
    expect(new Set(at.map(String)).size).toBe(at.length);
    if (n > 1) expect(new Set(lines.flat()).size).toBe(at.length);
    for (const [x, y] of at) expect(x >= 0 && x <= 1 && y >= 0 && y <= 1).toBe(true);
  }
});

test("sky: everything stays inside, and nothing overlaps, whatever the window and the projects", () => {
  for (const [width, height] of [[540, 650], [560, 460], [420, 800], [900, 700], [1600, 1100], [540, 200]])
    for (const sizes of [[1], [4, 10], [1, 1, 1], [12, 12, 12], [3, 30, 2, 7, 1, 5, 9, 2]]) {
      const out = D.place(sizes.map((n, i) => ({ id: i, rows: many(n, i % 2 ? "blocked" : "working") })), width, height);
      expect(out.length).toBeGreaterThan(0);
      const boxes = out.map((g: any) => {
        const xs = g.stars.map((s: any) => s.x), ys = g.stars.map((s: any) => s.y);
        expect(Math.min(...xs)).toBeGreaterThanOrEqual(20);
        expect(Math.max(...xs)).toBeLessThanOrEqual(width - 20);
        expect(Math.min(...ys)).toBeGreaterThanOrEqual(0);
        expect(g.words + 40).toBeLessThanOrEqual(height + 1);
        return [Math.min(...xs) - 14, Math.min(...ys), Math.max(...xs) + 14, g.words + 40];
      });
      boxes.forEach((a: number[], i: number) => boxes.slice(i + 1).forEach((b: number[]) => expect(a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3], `${width}x${height} ${sizes}`).toBe(false)));
    }
  expect(D.place([{ id: 1, rows: many(3) }], 200, 600)).toEqual([]);
  expect(D.place([{ id: 1, rows: [] }], 540, 600)).toEqual([]);
});

test("sky: a star keeps its place when its state changes, and what needs you is never the one left out", () => {
  const before = D.place([{ id: 1, rows: many(5) }], 540, 600)[0].stars;
  const after = D.place([{ id: 1, rows: [star("a03", "blocked"), ...many(5).filter((r) => r.key !== "a03")] }], 540, 600)[0].stars;
  expect(after.map((s: any) => [s.row.key, s.x, s.y])).toEqual(before.map((s: any) => [s.row.key, s.x, s.y]));
  expect(D.starsOf([...many(30), star("z", "blocked")]).some((r: any) => r.key === "z")).toBe(true);
  // More projects than fit: the one that needs you is there.
  const crowd = Array.from({ length: 9 }, (_v, i) => ({ id: i, rows: many(1, i === 8 ? "blocked" : "idle") }));
  expect(D.place(crowd, 540, 460).map((g: any) => g.id)).toContain(8);
});

test("sky: a name shows for a star that needs you, unless it would lie on another", () => {
  const [one] = D.place([{ id: 1, rows: [star("a", "blocked"), star("b"), star("c")] }], 540, 600);
  expect(one.stars.map((s: any) => s.name !== null)).toEqual([true, false, false]);
  // A line down from the star would run through the words, so they go over it.
  const down = D.place([{ id: 1, rows: [star("a", "blocked"), ...["b", "c", "d", "e"].map((k) => star(k))] }], 540, 600)[0].stars[0];
  expect(down.name).toBeLessThan(down.y);
  // In the narrowest sky the two ends of a shape still have theirs.
  expect(D.place([{ id: 1, rows: many(2, "blocked") }], 340, 600)[0].stars.every((s: any) => s.name !== null)).toBe(true);
  const crowd = D.place([{ id: 1, rows: many(12, "blocked") }], 540, 460)[0].stars.filter((s: any) => s.name !== null);
  expect(crowd.length).toBeGreaterThan(0);
  crowd.forEach((a: any, i: number) => crowd.slice(i + 1).forEach((b: any) => expect(Math.abs(a.x - b.x) >= D.NAME_W || Math.abs(a.name - b.name) >= 18).toBe(true)));
});

test("sky: in two columns, a name and a label stay in their own", () => {
  const rows = [...many(6), star("z", "blocked")];
  const [a, b] = D.place([{ id: 1, rows }, { id: 2, rows }], 896, 650);
  const names = [a, b].flatMap((g: any) => g.stars.filter((s: any) => s.name !== null).map((s: any) => [s.x, s.name]));
  names.forEach((p, i) => names.slice(i + 1).forEach((q) => expect(Math.abs(p[0] - q[0]) >= D.NAME_W || Math.abs(p[1] - q[1]) >= 18).toBe(true)));
  expect(a.left + a.room).toBeLessThanOrEqual(Math.min(...b.stars.map((s: any) => s.x)) - 14);
});

test("sky: what a project is doing, in words", () => {
  expect(D.doing([star("a", "blocked"), star("b", "blocked"), star("c"), star("d", "idle")])).toBe("2 need you, 1 working");
  expect(D.doing([star("a", "blocked")])).toBe("1 needs you");
  expect(D.doing([star("a", "done"), star("b", "idle"), star("c", "idle")])).toBe("1 done, 2 idle");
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
const readShared = (f: string) => readFile(new URL(f, shared), "utf8");
const source = strip(await readShared("tokens.js")) + strip(await readShared("parts.js")).replace(/const (star|mix) = /g, "var $1 = ") + strip(await read("homelook.js"));
const { homeLook } = new Function("div", "h_flex", "v_flex", "image", "svg", "shared", "PathBuilder", "Background", ...Object.keys(D), `${source}\nreturn { homeLook };`)(
  () => el("div"), () => el("div"), () => el("div"), (p: string) => el(p), (p: string) => el(p), () => null, { fill: path, stroke: path }, { linear_gradient: () => "gradient" }, ...Object.values(D));
(globalThis as any).window = { ...(globalThis as any).window, paint_path: () => el("path") };
const all = (node: any): any[] => [node, ...node.calls.flatMap((c: any[]) => (c[0] === "child" ? [c[1]] : c[0] === "children" ? c[1] : []).flatMap((x: any) => (x?.calls ? all(x) : [])))];
const words = (node: any) => all(node).flatMap((n) => n.calls.filter((c: any[]) => c[0] === "child" && typeof c[1] === "string").map((c: any[]) => c[1]));
const byId = (node: any, id: string) => all(node).find((n) => n.calls.some((c: any[]) => c[0] === "id" && c[1] === id));
const click = (node: any) => node.calls.find((c: any[]) => c[0] === "on_click")[1]({}, { stop_propagation() {} });

const row = (key: string, name: string, status: string, over = {}) => ({ key: `agent-${key}`, name, status, needs: status === "blocked", why: "", meta: "3m", click: { command: "pane.focus", args: { pane: key } }, ...over });
const card = (rows: any[], over = {}) => ({ project: { position: 1, name: "app", openable: true, ...over }, space: { id: "s1" }, rows, agents: rows.map(({ key, name, status, needs, click }) => ({ key, name, status, needs, click })), more: 0, last: null, actions: [{ id: "new", label: "New agent", run: { command: "start" } }, { id: "diff", label: "Diff", run: { command: "diff" } }] });
async function draw(over: Record<string, unknown> = {}) {
  const t = JSON.parse(await readFile(new URL("../themes/astrolabe-dark.json", mods), "utf8")).colors;
  const ran: any[] = [];
  const act = Object.fromEntries(["go", "openProject", "action", "other", "reopen", "start"].map((k) => [k, (...a: any[]) => ran.push([k, ...a])]));
  const view = homeLook(t, {
    width: 1172, height: 844, needs: { n: 1, unsure: "", els: [el("div").child("the lists")] }, scroll: {}, focus: {}, onKey: () => {}, stats: { agents: "2 agents", spend: "$1.00", limit: "38%" },
    list: [card([row("p1", "Fix login", "blocked", { why: "Approval" }), row("p2", "Docs", "working")])], steps: { p2: [{ name: "A", state: "done" }, { name: "B", state: "now" }] },
    colors: { s1: "ansi6" }, waits: () => "4m", message: "", last: null, act, hovered: null, onHover: () => {}, ...over,
  });
  return { view, ran };
}

test("home look: what needs you leads, then each agent with its steps, and the sky", async () => {
  const { view, ran } = await draw();
  const text = words(view);
  for (const w of ["One needs you", "Stopped until you answer.", "the lists", "Fix login", "waits 4m", "Docs", "3m", "1 needs you, 1 working", "New agent"]) expect(text).toContain(w);
  expect(text.indexOf("the lists")).toBeLessThan(text.lastIndexOf("Fix login"));
  expect(all(view).some((n) => n.kind.endsWith("corgi.svg"))).toBe(true);
  expect(all(view).flatMap((n) => n.calls).some((c: any[]) => c[0] === "tooltip" && c[1] === "1 of 2 steps done · On: B")).toBe(true);
  click(byId(view, "home-row-1-agent-p1"));
  click(byId(view, "sky-1-agent-p1")); // its star goes to the same place
  expect(ran).toEqual([1, 2].map(() => ["go", { command: "pane.focus", args: { pane: "p1" } }]));
  click(byId(view, "sky-1-name"));
  expect(ran[2]).toEqual(["openProject", "app"]);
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

test("home look: no room for the sky shows the numbers in words; no project offers a folder; a bad one says why", async () => {
  const narrow = words((await draw({ width: 600 })).view);
  expect(narrow).toContain("2 agents · $1.00 today · 38% of limit");
  expect(narrow).not.toContain("1 needs you, 1 working");
  const empty = await draw({ list: [], needs: { n: 0, unsure: "", els: [] }, message: "projects.json: not valid" });
  for (const w of ["Nothing needs you", "Open a folder…", "projects.json: not valid"]) expect(words(empty.view)).toContain(w);
  expect(words((await draw({ list: [card([], { openable: false, exists: false })] })).view)).toContain("Folder not found");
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
