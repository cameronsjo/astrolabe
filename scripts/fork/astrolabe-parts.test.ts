// FORK(astrolabe-parts): the marks the Astrolabe screens share (parts.js). Every copy is the same
// bytes, no mod reads a theme's name, and a theme that doesn't name the look's colors draws as before.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";
import { PALETTE } from "../../defaults/mods/astrolabe-agents/tree.js";

const mods = new URL("../../defaults/mods/", import.meta.url);
const theme = async (name: string) => JSON.parse(await readFile(new URL(`../themes/${name}.json`, mods), "utf8")).colors;

// A stand-in element: records its calls, and runs `when` branches that apply.
function el(kind: string): any {
  const node: any = { kind, calls: [] as any[] };
  const self: any = new Proxy(node, { get: (_t, name) => {
    if (name === "node") return node;
    return (...args: any[]) => {
      if (name === "when") { if (args[0]) args[1](self); } else node.calls.push([name, ...args.map((a) => a?.node ?? a)]);
      return self;
    };
  } });
  return self;
}
const { look, projectHue, namedSteps, statusMark, stepLine } = new Function("div", "svg", `${inlineTokens('import { look, projectHue, namedSteps, statusMark, stepLine } from "./parts.js";\n')}return { look, projectHue, namedSteps, statusMark, stepLine };`)(
  () => el("div"), (path: string) => el(path));
const flat = (node: any): any[] => [node, ...node.calls.filter((c: any[]) => c[0] === "child").flatMap((c: any[]) => (c[1]?.calls ? flat(c[1]) : [c[1]]))];
const drawn = (mark: any) => flat(mark.node);
const colorOf = (node: any) => node.calls.find((c: any[]) => c[0] === "text_color")?.[1];

// FORK(astrolabe-head): the mark where upstream's top row holds the search field.
test("look: the app's mark opens Home beside upstream's search field, only on a theme with the look and a layout with a Home", async () => {
  const src = inlineTokens(await readFile(new URL("sheet-side/look-fork.js", mods), "utf8")).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  const ran: string[] = [];
  let shown: any = { terminal_menu: "astrolabe-menu" };
  let sidebar: any;
  const { homeMark, withView } = new Function("div", "svg", "image", "run", "layout", "shared", `${src}\nreturn { homeMark, withView };`)(() => el("div"), (p: string) => el(p), (p: string) => el(p), (c: string) => { ran.push(c); }, () => shown, (k: string) => (k === "astrolabe.sidebar" ? sidebar : undefined));
  expect(homeMark({ foreground: "#fff" })).toBeNull();
  const skin = { foreground: "#fff", needs: "#1", needs_fill: "#2", needs_ink: "#3", hue1: "#4", hue2: "#5", hue3: "#6" };
  for (shown of [null, {}]) expect(homeMark(skin)).toBeNull(); // the Default layout
  shown = { terminal_menu: "astrolabe-menu" };
  const mark = homeMark(skin);
  const node = mark.node ?? mark;
  node.calls.find((c: any[]) => c[0] === "on_click")![1]();
  expect(ran).toEqual(["astrolabe-projects.home"]);
  // The footer's Settings button gets the view button beside it on the look only.
  const settings = el("settings");
  expect(withView(skin, settings)).not.toBe(settings);
  // FORK(pane-rows): so do the panes' button and, by state, the project names'. Each runs one command, in this order.
  const press = () => { ran.length = 0; for (const c of flat((withView(skin, settings) as any).node).flatMap((n: any) => n.calls ?? [])) if (c[0] === "on_click") c[1](); return ran.map((c) => c.replace("astrolabe-agents.", "")); };
  expect(press()).toEqual(["panes", "view"]);
  sidebar = { view: "projects", names: true, panes: true };
  expect(press()).toEqual(["panes", "view"]);
  sidebar = { view: "state", names: false, panes: false };
  expect(press()).toEqual(["panes", "names", "view"]);
  shown = null;
  expect(withView(skin, settings)).toBe(settings);
});

test("toolbar: shared toolbar.js has no per-mod duplicates, and every OWN_HEAD pane imports it", async () => {
  const canonical = await readFile(new URL("../shared/toolbar.js", mods), "utf8"), own: string[] = [];
  expect(canonical.length).toBeGreaterThan(0);
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/toolbar.js`, mods), "utf8").catch(() => null);
    expect(copy, `${m}/toolbar.js`).toBeNull();
    if (m === "astrolabe-kit") continue; // a mod that imports the kit is found by that (src/fork/kit.rs)
    const files = (await readdir(new URL(`${m}/`, mods)).catch(() => [])).filter((f) => f.endsWith(".js"));
    const srcs = await Promise.all(files.map((f) => readFile(new URL(`${m}/${f}`, mods), "utf8")));
    if (srcs.some((s) => /from "astrolabe\/toolbar(?:\.js)?"/.test(s))) own.push(m);
  }
  const rust = await readFile(new URL("../../src/window/fork_browser.rs", mods), "utf8");
  expect([...rust.match(/const OWN_HEAD[^=]*= \[([^\]]*)\]/)![1].matchAll(/"([^"]+)"/g)].map((m) => m[1]).sort()).toEqual(own.sort());
});

test("parts: shared parts.js has no per-mod duplicates", async () => {
  const canonical = await readFile(new URL("../shared/parts.js", mods), "utf8");
  expect(canonical.length).toBeGreaterThan(0);
  let users = 0;
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/parts.js`, mods), "utf8").catch(() => null);
    expect(copy, `${m}/parts.js`).toBeNull();
    const files = (await readdir(new URL(`${m}/`, mods)).catch(() => [])).filter((f) => f.endsWith(".js"));
    const srcs = await Promise.all(files.map((f) => readFile(new URL(`${m}/${f}`, mods), "utf8")));
    if (srcs.some((s) => /from "astrolabe\/parts(?:\.js)?"/.test(s))) users += 1;
  }
  expect(users).toBeGreaterThan(1);
});

test("parts: the file only draws: it imports gpui-kit and the tokens, and reaches nothing else", async () => {
  const src = await readFile(new URL("../shared/parts.js", mods), "utf8");
  expect(src.match(/^[ \t]*(import\b|export\b.*\bfrom\b)[^\n]*$/gm)).toEqual(['import { div, svg } from "gpui-kit";', 'import { TEXT, RADIUS } from "./tokens.js";']);
  expect(src).not.toMatch(/\bimport\s*\(|\b(run|setShared|shared|exec|openOverlay)\s*\(/);
});

test("parts: no Astrolabe mod draws by a theme's name", async () => {
  for (const m of (await readdir(mods)).filter((d) => d.startsWith("astrolabe-"))) {
    for (const f of (await readdir(new URL(`${m}/`, mods))).filter((x) => x.endsWith(".js"))) {
      const code = (await readFile(new URL(`${m}/${f}`, mods), "utf8")).replace(/^\s*\/\/.*$/gm, "")
        .replace(/^.*"app\.theme".*$/gm, ""); // a menu entry that sets a theme may name it
      expect(code, `${m}/${f}`).not.toMatch(/["'`](astrolabe|artificer)-(dark|light)["'`]/);
    }
  }
});

test("parts: the Astrolabe pair names the look; a theme that names part of it, or none, doesn't", async () => {
  for (const name of ["astrolabe-dark", "astrolabe-light"]) expect(look(await theme(name))).not.toBeNull();
  for (const name of ["artificer-dark", "artificer-light"]) expect(look(await theme(name))).toBeNull();
  const { hue2, ...partial } = await theme("astrolabe-dark");
  expect(look(partial)).toBeNull();
  expect(projectHue(partial, "ansi6")).toBeNull();
});

test("parts: the first three projects take three hues, in the order spaces take colors", async () => {
  const t = await theme("astrolabe-dark");
  expect(PALETTE.map(([token]: string[]) => projectHue(t, token))).toEqual([t.hue1, t.hue2, t.hue3, t.hue1, t.hue2, t.hue3]);
  expect(projectHue(t, "#123456")).toBeNull(); // picked by hand: keeps its square
});

test("parts: needs you is a gold star that takes the click; working takes its project's hue; done is a check", async () => {
  const t = await theme("astrolabe-dark");
  let clicks = 0, stopped = 0;
  const needs = statusMark(t, { status: "blocked", address: "a" }, { onNeeds: () => clicks++ });
  expect(colorOf(drawn(needs).find((n) => n.kind?.endsWith("star.svg")))).toBe(t.needs);
  expect(needs.node.calls).toContainEqual(["id", "needs-a"]);
  expect(needs.node.calls).toContainEqual(["tooltip", "Needs you"]);
  needs.node.calls.find((c: any[]) => c[0] === "on_click")[1]({}, { stop_propagation: () => stopped++ });
  expect([clicks, stopped]).toEqual([1, 1]);
  expect(colorOf(statusMark(t, { status: "working" }, { hue: t.hue2 }).node)).toBe(t.hue2);
  expect(drawn(statusMark(t, { status: "done" })).some((n) => n.kind?.endsWith("check.svg"))).toBe(true);
});

test("parts: an agent that stopped unexpectedly is the needs-you star as an outline, in the blocked color", async () => {
  for (const name of ["astrolabe-dark", "astrolabe-light"]) {
    const t = await theme(name);
    for (const compact of [true, false]) {
      const nodes = drawn(statusMark(t, { status: "crashed" }, { compact }));
      expect(colorOf(nodes.find((n) => n.kind?.endsWith("star-outline.svg")))).toBe(t.blocked);
      expect(nodes).not.toContain("!");
    }
  }
  const svg = await readFile(new URL("astrolabe-agents/star-outline.svg", mods), "utf8");
  expect(svg).toContain('stroke="currentColor"');
});

test("parts: with any other theme the marks are the words, ring and dot they were", async () => {
  const t = await theme("artificer-dark");
  expect(drawn(statusMark(t, { status: "blocked", address: "a" }))).toContain("Needs you");
  expect(drawn(statusMark(t, { status: "blocked" }, { compact: true }))).toContain("!");
  expect(drawn(statusMark(t, { status: "crashed" }, { compact: true }))).toContain("!");
  expect(colorOf(statusMark(t, { status: "working" }, { hue: "#ffffff" }).node)).toBe(t.working);
  expect(statusMark(t, { status: "done" }).node.calls).toContainEqual(["bg", t.done]);
  expect(statusMark(t, { status: "idle" }).node.calls).toContainEqual(["border", 1.5]);
});

// FORK(astrolabe-steps): the step line.
const plan = (...states: string[]) => states.map((state, i) => ({ name: `Step ${i + 1}`, state }));
const all = (line: any) => {
  const out: any[] = [];
  const walk = (n: any) => { if (!n?.calls) return; out.push(n); for (const [name, arg] of n.calls) for (const c of name === "child" ? [arg] : name === "children" ? arg : []) walk(c?.node ?? c); };
  walk(line.node);
  return out;
};
const has = (line: any, name: string, value: unknown) => all(line).filter((n) => n.calls.some((c: any[]) => c[0] === name && c[1] === value)).length;

test("parts: a step line has a dot per step, filled up to the one it is on", async () => {
  const t = await theme("astrolabe-dark");
  const line = stepLine(t, plan("done", "done", "now", "todo", "todo"), { hue: t.hue2 });
  // Two done dots and the filled line; two still to do; the one it is on is a ring.
  expect([has(line, "bg", t.hue2), has(line, "bg", t.dim + "80"), has(line, "border_color", t.hue2)]).toEqual([3, 2, 1]);
  expect(line.node.calls).toContainEqual(["tooltip", "2 of 5 steps done · On: Step 3"]);
  // Evenly along the 40 px line, first dot at its start and last ending at its end; the ring is centered on its step.
  const lefts = all(line).filter((n) => n.calls.some((c: any[]) => c[0] === "size" && c[1] === 4)).map((n) => n.calls.find((c: any[]) => c[0] === "left")[1]);
  expect(lefts).toEqual([0, 9, 27, 36]);
  expect(all(line).find((n) => n.calls.some((c: any[]) => c[0] === "border")).calls).toContainEqual(["left", 17]);
  // An idle agent's line has no hue, and its done steps still stand out.
  const idle = stepLine(t, plan("done", "todo", "todo"), {});
  expect([has(idle, "bg", t.muted), has(idle, "bg", t.dim + "80")]).toEqual([2, 1]);
  // Finished: every dot filled, no ring. Not started: the ring is on the first.
  const done = stepLine(t, plan("done", "done"), { hue: t.hue2 });
  expect([has(done, "bg", t.hue2), has(done, "border_color", t.hue2)]).toEqual([3, 0]);
  expect(stepLine(t, plan("todo", "todo"), {}).node.calls).toContainEqual(["tooltip", "0 of 2 steps done · Next: Step 1"]);
  // A long list is a plain line with the ring.
  const long = stepLine(t, plan(...Array(12).fill("done"), "now", ...Array(12).fill("todo")), { hue: t.hue2 });
  expect([has(long, "bg", t.hue2), has(long, "bg", t.dim + "80"), has(long, "border_color", t.hue2)]).toEqual([1, 0, 1]);
});

test("parts: in a header the step it waits on is the star, with the step's name", async () => {
  const t = await theme("astrolabe-dark");
  const line = stepLine(t, plan("done", "now", "todo"), { hue: t.hue1, waiting: true, words: true });
  expect(all(line).some((n) => n.kind.endsWith?.("star.svg"))).toBe(true);
  expect(has(line, "child", "Step 2")).toBe(1);
  // No wider than the line (46), its name and the padding, so the folder keeps the rest.
  expect(line.node.calls).toContainEqual(["max_w", 46 + 16 + 42]);
  expect(has(stepLine(t, plan("done", "done"), { words: true }), "child", "All done")).toBe(1);
});

test("parts: no step line without the look, or for fewer than two steps", async () => {
  expect(stepLine(await theme("artificer-dark"), plan("done", "now"))).toBeNull();
  const t = await theme("astrolabe-dark");
  for (const steps of [undefined, null, {}, [], plan("now")]) expect(stepLine(t, steps)).toBeNull();
});

test("parts: named steps show as many as fit, around the one it is on", async () => {
  const t = await theme("astrolabe-dark");
  const names = (line: any) => all(line).flatMap((n) => n.calls.filter((c: any[]) => c[0] === "child" && typeof c[1] === "string").map((c: any[]) => c[1]));
  expect(names(namedSteps(t, plan("done", "done", "done", "now", "todo", "todo"), 3))).toEqual(["Step 3", "Step 4", "Step 5"]);
  // Out of order: the one it is on still shows.
  expect(names(namedSteps(t, plan("todo", "done", "done", "done", "now", "todo"), 2))).toEqual(["Step 5", "Step 6"]);
  expect(names(namedSteps(t, plan("done", "now"), 5))).toEqual(["Step 1", "Step 2"]);
  expect(names(namedSteps(t, plan("done", "done", "done"), 2))).toEqual(["Step 2", "Step 3"]);
  const waiting = namedSteps(t, plan("done", "now", "todo"), 3, { hue: t.hue2, waiting: true });
  expect(all(waiting).find((n) => n.kind?.endsWith("star.svg"))).toBeDefined();
  expect(has(waiting, "text_color", t.needs)).toBe(2); // the star and the step's name
  expect(namedSteps(t, plan("now"), 5)).toBeNull();
  expect(namedSteps(await theme("artificer-dark"), plan("done", "now"), 5)).toBeNull();
});
