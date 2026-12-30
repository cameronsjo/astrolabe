// FORK(astrolabe-tokens): the Astrolabe design tokens (Linear CAM-2798). Each astrolabe-* mod
// that draws carries a byte-for-byte copy of tokens.js, and a migrated mod names a text size or
// a corner radius only through it, and times a move only through MOTION.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";
import { readFileSync } from "node:fs";

// tokens.js imports `shared` from the app's "herdr" module, which bun can't resolve: load its
// body with that line stripped (and no `shared`, so calm() reads false).
const TOKENS_SRC = readFileSync(new URL("../../defaults/mods/astrolabe-asks/tokens.js", import.meta.url), "utf8");
const TOKENS_BODY = TOKENS_SRC.replace(/^import [^\n]*\n/gm, "").replace(/^export /gm, "");
const { TEXT, RADIUS, WIDTH, reaches, widthFits, widthClass, MOTION, RISE_PX, rise, fade, riseSoon, PRESS, STATE, lift, liftText, brighten, sink, dim, dimMore } = new Function(`${TOKENS_BODY}; return { TEXT, RADIUS, WIDTH, reaches, widthFits, widthClass, MOTION, RISE_PX, rise, fade, riseSoon, PRESS, STATE, lift, liftText, brighten, sink, dim, dimMore };`)();
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const mods = new URL("../../defaults/mods/", import.meta.url);

// The mods moved onto the tokens so far. Every astrolabe-* mod joins as it moves.
const MIGRATED = ["astrolabe-asks", "astrolabe-capture", "astrolabe-doc", "astrolabe-menu", "astrolabe-needs-you", "astrolabe-projects", "astrolabe-status", "astrolabe-toast", "astrolabe-trouble", "astrolabe-agents", "astrolabe-tabs", "astrolabe-cost", "astrolabe-queue", "astrolabe-diff", "astrolabe-timeline", "astrolabe-tab-batch", "astrolabe-studio", "astrolabe-guide", "astrolabe-folio", "browser-profiles", "browser-prototype", "browser-zoom", "astrolabe-range", "astrolabe-xray", "decisions", "move-pane", "astrolabe-starter", "astrolabe-phone"];

// Made of the kit (`from "astrolabe"`), so they carry no copy of tokens.js.
const KIT = ["astrolabe-starter", "astrolabe-phone"];

// Files that are byte-for-byte copies of another mod's file, checked by that file's own test.
// astrolabe-agents/fork.js is agents/fork.js byte for byte, and the main layout draws that one.
const COPIES = new Set(["cost.js", "tokens.js", "astrolabe-agents/fork.js"]);

test("tokens: the set is the design's, and every copy is the same bytes", async () => {
  expect(TEXT).toEqual({ title: 18, body: 13, meta: 12, mono: 12, display: 32, wordmark: 64 });
  expect(RADIUS).toEqual({ mark: 2, control: 6, card: 9, pill: 999 });
  expect(MOTION).toEqual({ quick: 120, base: 180, slow: 240 });
  expect(RISE_PX).toBe(4);
  const canonical = await readFile(new URL("astrolabe-asks/tokens.js", mods), "utf8");
  for (const m of await readdir(mods)) { // sheet-pane has one too, for its copy of parts.js
    const copy = await readFile(new URL(`${m}/tokens.js`, mods), "utf8").catch(() => null);
    if (copy !== null) expect(copy, `${m}/tokens.js`).toBe(canonical);
  }
});

test("tokens: a migrated mod draws text sizes and radii only from the tokens", async () => {
  const bad: string[] = [];
  for (const m of MIGRATED) {
    const files = (await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js") && !COPIES.has(f) && !COPIES.has(`${m}/${f}`));
    let uses = false;
    for (const f of files) {
      const src = await readFile(new URL(`${m}/${f}`, mods), "utf8");
      if (/\b(TEXT|RADIUS|MOTION|STATE)\.|\b(rise|fade|riseSoon|calm|lift|liftText|brighten)\(|\.(active|hover)\((sink|dim|dimMore)\)/.test(src)) {
        uses = true;
        // Every file that names a token imports it, in the one form test loaders can inline.
        expect(src, `${m}/${f} uses tokens without importing them`).toMatch(/^import \{ [\w, ]+ \} from "(\.\/tokens\.js|astrolabe)";$/m);
      }
      src.split("\n").forEach((line, i) => {
        // A number literal, or a bare size variable defaulted to one, in a size or a radius.
        for (const hit of line.matchAll(/\b(text_size|rounded)\(\s*([0-9][0-9.]*)\s*\)/g)) bad.push(`${m}/${f}:${i + 1} ${hit[0]}`);
        for (const hit of line.matchAll(/\bsize = [0-9]/g)) bad.push(`${m}/${f}:${i + 1} ${hit[0]}`);
        // A press drawn any way but the two recipes, or a hover or press with its own number or color.
        for (const hit of line.matchAll(/\.active\((?!sink\)|dimMore\))[^)]*\)?/g)) bad.push(`${m}/${f}:${i + 1} ${hit[0]}`);
        for (const hit of line.matchAll(/\.hover\(\(?\w*\)? => [^;]*?\b\w+\((?:"#[0-9a-fA-F]{3,8}|0?\.[0-9])/g)) bad.push(`${m}/${f}:${i + 1} ${hit[0]}`);
        // A lift sinks; a dim or a brighten dims more.
        for (const hit of line.matchAll(/\.hover\((lift|liftText)\(t\)\)\.active\(dimMore\)|\.hover\((dim|brighten\(t\))\)\.active\(sink\)/g)) bad.push(`${m}/${f}:${i + 1} ${hit[0]}`);
        // A move timed by a number literal, bare or as a policy's duration.
        for (const hit of line.matchAll(/\.(transition|spring)\(\s*"\w+"\s*,\s*(\{[^}]*duration:\s*)?[0-9]/g)) bad.push(`${m}/${f}:${i + 1} ${hit[0]}`);
      });
    }
    if (uses && !KIT.includes(m)) expect(await readFile(new URL(`${m}/tokens.js`, mods), "utf8").catch(() => null), `${m} uses tokens but has no tokens.js`).not.toBeNull();
  }
  expect(bad).toEqual([]);
});

// A stand-in element that records the chain the helpers build.
const chain = () => {
  const calls: unknown[][] = [];
  const el: any = new Proxy({}, { get: (_t, name) => (...args: unknown[]) => (calls.push([name, ...args]), el) });
  return { el, calls };
};

test("tokens: rise and fade ease out over MOTION.base, from RISE_PX below and from clear", () => {
  const ease = { duration: MOTION.base, easing: "ease-out" };
  const a = chain();
  rise(a.el, false);
  expect(a.calls).toEqual([["relative"], ["top", RISE_PX], ["opacity", 0], ["transition", "top", ease], ["transition", "opacity", ease]]);
  const b = chain();
  rise(b.el, true, MOTION.quick);
  expect(b.calls).toEqual([["relative"], ["top", 0], ["opacity", 1], ["transition", "top", { duration: MOTION.quick, easing: "ease-out" }], ["transition", "opacity", { duration: MOTION.quick, easing: "ease-out" }]]);
  const c = chain();
  fade(c.el, false);
  expect(c.calls).toEqual([["opacity", 0], ["transition", "opacity", ease]]);
});

test("tokens: riseSoon turns risen true after the first frame, or at once with no timer", () => {
  const now: any = {};
  riseSoon(now, {});
  expect(now.risen).toBe(true);
  let later: ((cx: any) => void) | undefined, wait = 0, notified = 0;
  const view: any = {};
  riseSoon(view, { timer: { after: (ms: number, fn: (cx: any) => void) => { wait = ms; later = fn; } } });
  expect(view.risen).toBeUndefined();
  expect(wait).toBe(16);
  later!({ notify: () => notified++ });
  expect([view.risen, notified]).toEqual([true, 1]);
});

test("tokens: the test inliner binds the imported names, helpers included", () => {
  const src = inlineTokens('import { TEXT, rise } from "./tokens.js";\nreturn [TEXT.body, typeof rise, fade];\n');
  expect(new Function("fade", src)("mod's own")).toEqual([13, "function", "mod's own"]);
  expect(() => inlineTokens('import { Nope } from "./tokens.js";\n')).toThrow("tokens.js exports no Nope");
});

// tokens.js reads macOS Reduce motion through one shared value the app publishes (src/fork/a11y.rs).
test("tokens: Reduce motion turns a rise into a fade, and tokens.js reads only the values the app publishes", () => {
  const src = TOKENS_SRC;
  expect(src.match(/^import [^\n]*$/gm)).toEqual(['import { shared } from "herdr";']);
  expect([...src.matchAll(/\bshared\(([^)]*)\)/g)].map((m) => m[1])).toEqual(['key', '"a11y.reduceMotion"']);
  const body = TOKENS_BODY;
  const load = (shared: unknown) => new Function("shared", `${body}; return { rise, calm };`)(shared);
  for (const [value, still] of [[true, true], [false, false], [undefined, false], ["true", false]] as const) {
    const t = load(() => value);
    expect(t.calm()).toBe(still);
    const a = chain();
    t.rise(a.el, false);
    expect(a.calls[1]).toEqual(["top", still ? 0 : RISE_PX]);
    expect(a.calls[2]).toEqual(["opacity", 0]);
  }
  const sized = (values: Record<string, unknown>) => new Function("shared", `${body}; return [tall(30), corner(9)];`)((key: string) => values[key]);
  expect(sized({ "look.rows": 0.8, "look.corners": 0 })).toEqual([24, 0]);
  expect(sized({ "look.rows": "big" })).toEqual([30, 9]);
  // A host with no shared value at all (a stripped test source) moves as usual.
  expect(load(() => { throw new Error("no shared"); }).calm()).toBe(false);
  expect(new Function(`${body}; return calm();`)()).toBe(false);
});

test("tokens: the state recipe: lift and sink for quiet controls, dim for filled ones", () => {
  expect(PRESS).toBe("#00000033");
  expect(STATE).toEqual({ hover: 0.9, press: 0.75, disabled: 0.45 });
  const t = { hover: "#h", foreground: "#f" };
  const run = (style: (s: any) => any) => { const a = chain(); style(a.el); return a.calls; };
  expect(run(lift(t))).toEqual([["bg", "#h"]]);
  expect(run(liftText(t))).toEqual([["bg", "#h"], ["text_color", "#f"]]);
  expect(run(brighten(t))).toEqual([["text_color", "#f"]]);
  expect(run(sink)).toEqual([["bg", PRESS]]);
  expect(run(dim)).toEqual([["opacity", 0.9]]);
  expect(run(dimMore)).toEqual([["opacity", 0.75]]);
});

// Spacing moves onto the 4 px grid a few mods at a time (polish pass, item 7); every mod joins.
const SPACED = ["astrolabe-asks", "astrolabe-capture", "astrolabe-menu", "astrolabe-toast", "astrolabe-status", "astrolabe-timeline", "astrolabe-trouble", "astrolabe-queue", "astrolabe-tabs", "astrolabe-needs-you", "astrolabe-cost", "astrolabe-diff", "astrolabe-agents", "astrolabe-tab-batch", "astrolabe-studio", "astrolabe-guide", "astrolabe-folio", "browser-profiles", "browser-zoom", "astrolabe-range", "astrolabe-xray", "decisions", "move-pane", "astrolabe-starter", "astrolabe-phone"];

test("tokens: a spaced mod pads, spaces and gaps only on the grid", async () => {
  const SPACE = new Function(`${TOKENS_BODY}; return SPACE;`)();
  expect(SPACE).toEqual([0, 1, 2, 4, 8, 12, 16, 24, 32, 48]);
  const bad: string[] = [];
  for (const m of SPACED) {
    // Copies (`cost.js`, and `fork.js`, which must equal upstream's) follow their source.
    for (const f of (await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js") && !COPIES.has(f) && !COPIES.has(`${m}/${f}`))) {
      const src = await readFile(new URL(`${m}/${f}`, mods), "utf8");
      src.split("\n").forEach((line, i) => {
        // A value that pairs with a border or an upstream offset says why, on its line.
        if (line.includes("// grid-exempt: ")) return;
        // A literal, or either arm of a literal ternary, in a padding, margin or gap.
        for (const hit of line.matchAll(/\.(p|px|py|pt|pb|pl|pr|gap|gap_x|gap_y|m|mx|my|mt|mb|ml|mr)\(([^()]*)\)/g)) {
          for (const n of hit[2].matchAll(/(?<![\w.])(\d+)(?![\w.])/g)) if (!SPACE.includes(Number(n[1]))) bad.push(`${m}/${f}:${i + 1} ${hit[0]}`);
        }
      });
    }
  }
  expect(bad).toEqual([]);
});

// Widths (Linear CAM-3211, CAM-3226): one way for every pane to ask what fits.
test("widths: the class follows the pane's width, with a 16 px buffer at each cut", () => {
  expect(WIDTH).toEqual({ medium: 560, wide: 900 });
  // No width yet keeps the last class; wide at first, as the pane drew before.
  expect(widthClass(undefined, undefined)).toBe("wide");
  expect(widthClass(0, "narrow")).toBe("narrow");
  // The first answer goes by the cut itself.
  expect([559, 560, 899, 900].map((w) => widthClass(w))).toEqual(["narrow", "medium", "medium", "wide"]);
  // After that, a class holds until the width is 8 px past the cut either way.
  expect(widthClass(567, "narrow")).toBe("narrow");
  expect(widthClass(568, "narrow")).toBe("medium");
  expect(widthClass(552, "medium")).toBe("medium");
  expect(widthClass(551, "medium")).toBe("narrow");
  expect(widthClass(907, "medium")).toBe("medium");
  expect(widthClass(908, "medium")).toBe("wide");
  expect(widthClass(892, "wide")).toBe("wide");
  expect(widthClass(891, "wide")).toBe("medium");
  // A jump across both cuts lands where the width says.
  expect(widthClass(300, "wide")).toBe("narrow");
  expect(widthClass(1200, "narrow")).toBe("wide");
});

test("widths: a pane's own cuts hold the same buffer, each on its own", () => {
  expect(reaches(null, 400, null)).toBe(true);
  expect(reaches(NaN, 400, false)).toBe(false);
  expect([713, 711].map((w) => reaches(w, 720, true))).toEqual([true, false]);
  expect([727, 728].map((w) => reaches(w, 720, false))).toEqual([false, true]);
  const cuts = { a: 400, b: 700 };
  const first = widthFits(700, cuts);
  expect(first).toEqual({ a: true, b: true });
  expect(widthFits(695, cuts, first)).toEqual({ a: true, b: true });
  const under = widthFits(690, cuts, first);
  expect(under).toEqual({ a: true, b: false });
  // Dragging back and forth over the cut changes nothing until it is 8 px past.
  let held = under, flips = 0;
  for (const w of [699, 701, 698, 703, 707, 693, 706]) { const now = widthFits(w, cuts, held); if (now.b !== held.b) flips++; held = now; }
  expect(flips).toBe(0);
  expect(widthFits(708, cuts, held)).toEqual({ a: true, b: true });
});

test("widths: no pane compares its width with a cut by hand", async () => {
  const bad: string[] = [];
  for (const m of [...MIGRATED, "files", "sheet-pane"]) {
    // sidebar.js is upstream's rule for the rail, a fold the person sets, not a pane.
    for (const f of (await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js") && f !== "tokens.js" && f !== "sidebar.js")) {
      const src = await readFile(new URL(`${m}/${f}`, mods), "utf8");
      src.split("\n").forEach((line, i) => {
        const code = line.replace(/\/\/.*$/, "");
        for (const hit of code.matchAll(/\bwidth\)? (?:<|<=|>|>=) (?:[0-9]{3,}|[A-Z][A-Z_]+)\b/g)) bad.push(`${m}/${f}:${i + 1} ${hit[0]}`);
      });
    }
  }
  expect(bad).toEqual([]);
});
