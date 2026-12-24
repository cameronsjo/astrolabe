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
const { look, projectHue, statusMark } = new Function("div", "svg", `${inlineTokens('import { look, projectHue, statusMark } from "./parts.js";\n')}return { look, projectHue, statusMark };`)(
  () => el("div"), (path: string) => el(path));
const flat = (node: any): any[] => [node, ...node.calls.filter((c: any[]) => c[0] === "child").flatMap((c: any[]) => (c[1]?.calls ? flat(c[1]) : [c[1]]))];
const drawn = (mark: any) => flat(mark.node);
const colorOf = (node: any) => node.calls.find((c: any[]) => c[0] === "text_color")?.[1];

test("parts: every copy is the same bytes", async () => {
  const canonical = await readFile(new URL("astrolabe-agents/parts.js", mods), "utf8");
  let copies = 0;
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/parts.js`, mods), "utf8").catch(() => null);
    if (copy === null) continue;
    copies += 1;
    expect(copy, `${m}/parts.js`).toBe(canonical);
  }
  expect(copies).toBeGreaterThan(1);
});

test("parts: the file only draws: it imports gpui-kit and the tokens, and reaches nothing else", async () => {
  const src = await readFile(new URL("astrolabe-agents/parts.js", mods), "utf8");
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

test("parts: with any other theme the marks are the words, ring and dot they were", async () => {
  const t = await theme("artificer-dark");
  expect(drawn(statusMark(t, { status: "blocked", address: "a" }))).toContain("Needs you");
  expect(drawn(statusMark(t, { status: "blocked" }, { compact: true }))).toContain("!");
  expect(colorOf(statusMark(t, { status: "working" }, { hue: "#ffffff" }).node)).toBe(t.working);
  expect(statusMark(t, { status: "done" }).node.calls).toContainEqual(["bg", t.done]);
  expect(statusMark(t, { status: "idle" }).node.calls).toContainEqual(["border", 1.5]);
});
