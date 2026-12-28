// FORK(astrolabe-doc): the Doc pane's layout: long names, more tabs than the row holds, Split's drawing side.
// The app's Popover takes no styles and is as wide as its trigger, so a file name inside one shrinks
// only when a box around the popover can. The stand-in elements here keep what each was given.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";
import { loadMarks } from "./astrolabe-doc-marks-load.ts";

type El = { kind: string; key: string | null; calls: [string, any[]][]; kids: any[] };

function el(kind: string, id: string | null = null): any {
  const node: El = { kind, key: id, calls: [], kids: [] };
  const proxy: any = new Proxy(node, {
    get(_t, name: string) {
      if (name in node) return (node as any)[name];
      if (name === "toJSON" || name === "then") return undefined;
      return (...args: any[]) => {
        if (name === "id") node.key = args[0];
        else if (name === "when") { if (args[0]) args[1](proxy); }
        else if (name === "child" || name === "trigger" || name === "content") node.kids.push(args[0]);
        else if (name === "children") node.kids.push(...args[0]);
        else node.calls.push([name, args]);
        return proxy;
      };
    },
  });
  return proxy;
}

const has = (n: El, name: string, ...args: any[]) => n.calls.some(([c, a]) => c === name && args.every((x, i) => a[i] === x));
// The elements from `root` down to the first one with this id.
function trail(root: any, id: string): El[] | null {
  if (!root || typeof root !== "object") return null;
  if (root.key === id) return [root];
  for (const kid of root.kids ?? []) { const rest = trail(kid, id); if (rest) return [root, ...rest]; }
  return null;
}

async function pane(tabs: string[], active: number, layout: string, working: any[] = [], live = false) {
  const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
  const source = inlineTokens(await readFile(new URL("main.js", mods), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/export default class (\w+)/, "class $1");
  const revealed: number[] = [], hints: string[] = [], drew: string[] = [];
  const icons = new Function("svg", `${inlineTokens(await readFile(new URL("icons.js", mods), "utf8")).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "")}; return { icon, spot };`)(() => el("svg"));
  const env = {
    View: class {}, div: () => el("div"), svg: () => el("svg"), ...icons, h_flex: () => el("h_flex"), v_flex: () => el("v_flex"),
    Popover: { new: (id: string) => el("Popover", id) }, Editor: { new: () => el("Editor") }, EditorState: {},
    TextView: { markdown: (id: string) => el("TextView", id) }, Input: { new: () => el("Input") },
    InputState: { new: () => ({ on() {}, set_placeholder(text: string) { hints.push(text); } }) }, ScrollHandle: { new: () => ({ scroll_to_item: (i: number) => { revealed.push(i); } }) },
    props: () => ({}), home: () => "/h", agents: () => working, spaces: () => [], terminals: () => [], theme: () => ({}), settings: () => ({}), checking: () => !live, run() {},
    localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
    ...(await import(new URL("doc.js", mods).href)), ...(await import(new URL("epub.js", mods).href)), ...(await import(new URL("html.js", mods).href)),
    ...(await import(new URL("look.js", mods).href)), ...(await import(new URL("phrases.js", mods).href)), ...(await import(new URL("fold.js", mods).href)), ...(await import(new URL("picks.js", mods).href)), shared: () => null, setShared() {},
    mermaidSvg: async (source: string) => { drew.push(source); return "<svg/>"; },
    Picker: class { start() {} focus() {} },
    Find: class { hear() { return false; } changed() {} area(shown: any) { return shown; } mark(view: any) { return view; } },
    OtherTabs: (await loadMarks({ div: () => el("div") })).OtherTabs,
  };
  const Doc = new Function(...Object.keys(env), `${source}; return Doc;`)(...Object.values(env));
  const view = new Doc();
  if (live) for (const name of ["load", "locate", "follow", "findJournal", "sizeKeys", "newMarks"]) view[name] = () => null;
  let tick = (_cx: any) => {};
  view.init({}, { spawn() {}, notify() {}, timer: { every(_ms: number, f: any) { tick = f; } } });
  Object.assign(view, { tabs, active, file: tabs[active], text: "# A", view: "# A", heads: [], props: [], picking: false, layout });
  return { view, drew, revealed, hints, tick: () => tick({ notify() {} }), head: () => view.header({}) };
}

const LONG = "/r/review_notes_3b7d20c4-8e15-4f6a-a2d9-6c01e5f8b394.md";

test("astrolabe-doc: a long name shrinks inside its tab, so the close mark stays", async () => {
  const { head } = await pane([LONG], 0, "wide");
  const path = trail(head(), "doc-tab-open-0")!;
  const pop = path.findIndex((n) => n.kind === "Popover");
  const box = path[pop - 1];
  expect(box.kind).toBe("div");
  expect(has(box, "min_w", 0) && has(box, "flex_shrink", 1)).toBe(true);
  expect(path[pop - 2].key).toBe("doc-tab-0");
  // The close mark is the box's neighbor and keeps its size.
  const close = trail(head(), "doc-tab-close-0")!;
  expect(close.at(-2)!.key).toBe("doc-tab-0");
  expect(has(close.at(-1)!, "flex_none")).toBe(true);
});

test("astrolabe-doc: narrow, a long name shrinks in its row, and ⋯ is in the second", async () => {
  const { head, view } = await pane([LONG], 0, "narrow");
  const row = head();
  const path = trail(row, "doc-tab-switch")!;
  const box = path[path.findIndex((n) => n.kind === "Popover") - 1];
  expect(has(box, "min_w", 0) && has(box, "flex_shrink", 1)).toBe(true);
  expect(row.kids).toContain(box);
  const bar = trail(view.render({}), "doc-bar")!.at(-1)!;
  expect(["doc-more", "doc-more-mode-Edit", "doc-rail"].every((id) => trail(bar, id))).toBe(true);
  expect(trail(bar, "doc-modes")).toBeNull();
});

test("astrolabe-doc: the tab row scrolls, and the shown tab comes into view once per change", async () => {
  const { view, revealed, head } = await pane(["/r/a.md", "/r/b.md", "/r/c.md"], 2, "wide");
  const row = () => trail(head(), "doc-tabs")!.at(-1)!;
  expect(has(row(), "overflow_x_scroll") && has(row(), "track_scroll", view.tabScroll)).toBe(true);
  expect(revealed).toEqual([2]);
  // A redraw alone leaves the person's own scroll where it is.
  head();
  expect(revealed).toEqual([2]);
  view.active = 0; head();
  view.tabs = ["/r/a.md", "/r/b.md"]; view.active = 1; head();
  expect(revealed).toEqual([2, 0, 1]);
  // A narrower row can push the shown tab out: it comes back.
  row().calls.find(([c]) => c === "on_size_change")![1][0]({ width: 200, height: 26 }, { notify() {} });
  head();
  expect(revealed).toEqual([2, 0, 1, 1]);
});

// h_flex centers its children, so each side needs its own full height; the drawing side had none and drew nothing.
test("astrolabe-doc: Split gives the editor and the drawing the pane's full height", async () => {
  for (const layout of ["medium", "wide"]) {
    const { view } = await pane(["/r/a.md"], 0, layout);
    Object.assign(view, { mode: "Split", editor: {} });
    const root = view.render({});
    const edit = trail(root, "doc-edit")!, read = trail(root, "doc-read")!;
    const row = edit.at(-2)!;
    const side = read[read.indexOf(row) + 1];
    expect(row.kind).toBe("h_flex");
    expect(has(edit.at(-1)!, "h_full"), layout).toBe(true);
    expect(side && has(side, "h_full"), layout).toBe(true);
  }
});

test("astrolabe-doc: the narrow outline menu scrolls inside its box, so the box keeps its bottom edge", async () => {
  const { view } = await pane([LONG], 0, "narrow");
  const path = trail(view.render({}), "doc-outline")!;
  expect(has(path.at(-1)!, "overflow_y_scrollbar")).toBe(true);
  expect(path.at(-2)!.key).toBe("doc-outline-box");
  expect(has(path.at(-2)!, "overflow_y_scrollbar")).toBe(false);
});

test("astrolabe-doc: the zoom levels are in the second row in Read, in every width, and it says who picked the words once some are left out", async () => {
  for (const layout of ["wide", "medium", "narrow"]) {
    const { view } = await pane(["/r/a.md"], 0, layout);
    const bar = () => { const at = trail(view.render({}), "doc-bar"); return at && at.at(-1)!; };
    const find = (id: string) => trail(bar(), id);
    expect(["Full", "Brief", "Points", "Outline"].every((name) => find(`doc-level-${name}`)), layout).toBe(true);
    expect([find("doc-picks-claude"), find("doc-fold")]).toEqual([null, null]);
    const at = view.render({}).kids; // over the row that holds the text, never inside it
    expect(at.findIndex((k: any) => k.key === "doc-bar")).toBe(at.length - 2);
    Object.assign(view, { folded: { shown: 40, total: 200, level: 3 }, level: 3 });
    expect(find("doc-fold")!.at(-1)!.kids[0]).toStartWith("40 of 200");
    expect(Boolean(find("doc-picks-claude"))).toBe(true);
    // The menu beside it: the models with the one in use marked, and Pick again only once there are picks.
    const rows = () => { const pop: any[] = []; (function walk(n: any) { if (!n || typeof n !== "object") return; if (n.kind === "Popover" && n.key === "doc-picks-pop") pop.push(n); for (const k of n.kids ?? []) walk(k); })(bar()); return pop[0].kids.at(-1).kids.map((k: any) => k.key); };
    const models = ["haiku", "sonnet", "opus"].map((m) => `doc-picks-model-${m}`);
    expect(rows(), layout).toEqual(models);
    view.using = { by: "opus", get: () => undefined, has: () => true };
    expect(rows(), layout).toEqual([...models, "doc-picks-rule", "doc-picks-again-item"]);
    expect(find("doc-picks-claude")!.at(-1)!.calls.find(([c]) => c === "tooltip")![1][0]).toStartWith("Opus picked");
    expect(find("doc-picks-again")).toBeNull();
    view.uncovered = true;
    expect(Boolean(find("doc-picks-again")), layout).toBe(true);
    Object.assign(view, { mode: "Edit", editor: {}, folded: null });
    expect([find("doc-levels"), find("doc-fold"), find("doc-picks-claude")]).toEqual([null, null, null]);
  }
});

test("astrolabe-doc: word colors show at every level, stock phrases only at Full", async () => {
  const { view } = await pane(["/r/a.md"], 0, "wide"), look = view.look();
  view.look = () => ({ ...look, words: true, kinds: ["verb"], stock: true });
  const drawn = () => trail(view.reader({ ansi1: "#f00", ansi4: "#00f" }), "doc-text")!.at(-1)!.calls.map((c: any[]) => c[0]).filter((n: string) => n === "word_color" || n === "mark_phrases");
  expect(new Set(drawn())).toEqual(new Set(["word_color", "mark_phrases"]));
  view.folded = { shown: 40, total: 200, level: 2 };
  expect(drawn()).toEqual(["word_color"]);
});

// FORK(page-track)
test("astrolabe-doc: the text runs along a line only on a theme with the look", async () => {
  const { view } = await pane(["/r/a.md"], 0, "wide");
  const plain = { foreground: "#fff", dim: "#888", chrome: "#000", solid: "#fff", border: "#333" };
  const skin = { ...plain, working: "#b8cad4", needs: "#e6c778", needs_fill: "#e6c778", needs_ink: "#000", hue1: "#d79aa3", hue2: "#b9a0e8", hue3: "#8fbf9b" };
  const text = (t: any) => trail(view.reader(t), "doc-text")!.at(-1)!;
  expect(text(plain).calls.some((c: any[]) => c[0] === "page_track")).toBe(false);
  expect(has(text(skin), "page_track", "#d79aa3", "#fff", "#000", "Astrolabe Title", "#b8cad4", 13)).toBe(true);
  // Big headings scale the track's own titles, which no fixed size then replaces.
  const chosen = view.look();
  view.look = () => ({ ...chosen, head: "Big" });
  const sizes = (t: any) => text(t).calls.filter(([name, args]) => name === "text_part" && args[1] === "size").map(([, args]) => args[0]);
  expect(sizes(plain)).toEqual(["code", "heading1", "heading2", "heading3"]);
  expect(sizes(skin)).toEqual(["code", "heading3"]);
  expect(text(skin).calls.find(([name]) => name === "page_track")![1].at(-1)).toBeCloseTo(13 * 1.2);
  view.look = () => chosen;
  // One filled row for the comment, and the plain box elsewhere.
  expect(trail(view.foot(plain), "doc-foot")!.at(-1)!.kind).toBe("h_flex");
  expect(trail(view.foot(skin), "doc-foot")!.at(-1)!.kind).toBe("v_flex");
  expect(trail(view.foot(skin), "doc-send")).not.toBeNull();
});

test("astrolabe-doc: the comment box names its agent with the look, and lets the name go", async () => {
  const working = [{ address: "t2", pane_name: "Retry", app: "claude", status: "idle" }];
  const { view, hints } = await pane(["/r/a.md"], 0, "wide", working);
  view.agent = "t2";
  const plain = { foreground: "#fff", chrome: "#000" };
  const skin = { ...plain, working: "#b8cad4", needs: "#1", needs_fill: "#2", needs_ink: "#3", hue1: "#4", hue2: "#5", hue3: "#6" };
  view.foot(plain); view.foot(skin); view.foot(skin); view.foot(plain); view.foot(skin);
  // An agent that can't take a message now: the box says why Send is off.
  working[0].status = "working";
  view.foot(skin);
  working.length = 0;
  view.foot(skin);
  expect(hints).toEqual(["Comment to Retry", "Comment to the agent", "Comment to Retry", "Retry is working. Send when it stops.", "Comment to the agent"]);
});

test("astrolabe-doc: a tab whose doc changed has a dot, but not the one on screen", async () => {
  const tabs = ["/r/a.md", "/r/b.md", "/r/c.md"], wide = await pane(tabs, 0, "wide");
  wide.view.others.changed = new Set(["/r/a.md", "/r/c.md"]);
  expect([0, 1, 2].map((i) => Boolean(trail(wide.head(), `doc-tab-dot-${i}`)))).toEqual([false, false, true]);
  // Narrow, the switcher says so before its menu is open.
  const narrow = await pane(tabs, 0, "narrow");
  expect(trail(narrow.view.tabSwitcher({}), "doc-tabs-dot")).toBeNull();
  narrow.view.others.changed = new Set(["/r/c.md"]);
  expect(trail(narrow.view.tabSwitcher({}), "doc-tabs-dot")).not.toBeNull();
});

test("astrolabe-doc: the timer and a newly shown doc have the other tabs looked at", async () => {
  const { view, tick } = await pane(["/r/a.md", "/r/b.md", "/r/log.md", "/r/book.epub", "/r/x.pdf", "/r/item.md"], 0, "wide", [], true);
  Object.assign(view, { journal: "/r/log.md", review: { holds: (f: string) => f === "/r/item.md" } });
  const looks: string[][] = [];
  view.others.look = (files: string[]) => { looks.push(files); };
  tick(); expect(looks).toEqual([]);
  tick(); expect(looks).toEqual([["/r/b.md"]]); // not the doc on screen, the journal, a book, a PDF or a review item
  view.show("/r/b.md", { notify() {} }, "new");
  expect(looks[1]).toEqual(["/r/a.md"]);
});

test("astrolabe-doc: a diagram still drawing when a Folio piece comes up draws nothing of the piece, on screen or in a copy", async () => {
  const text = (name: string) => `# ${name}\n\n\`\`\`mermaid\ngraph TD; ${name}-->B\n\`\`\`\n`;
  const { view, drew } = await pane(["/r/a.md"], 0, "wide"), copied: string[] = [];
  const work: Promise<void>[] = [], cx: any = { notify() {}, sleep: async () => {}, spawn: (f: any) => { work.push(f(cx)); }, write_to_clipboard: (s: string) => { copied.push(s); } };
  view.previewed = view.text = text("Mine"); view.drawDiagrams(cx);
  Object.assign(view, { file: "/h/.local/state/astrolabe/folio/p.md", previewed: text("Piece"), text: text("Piece") }); // while the first one draws
  await Promise.all(work);
  expect(view.untrusted).toBe(true);
  expect(drew.map((s) => /(\w+)-->/.exec(s)![1])).toEqual(["Mine"]);
  view.diagrams.set(view.diagramKey() + "graph TD; Piece-->B", { url: "data:image/svg+xml,x" });
  view.copy("html", cx);
  expect(copied[0]).not.toContain("Mermaid diagram");
  view.file = "/r/a.md"; expect(view.untrusted).toBe(false);
  view.copy("html", cx); expect(copied[1]).toContain("Mermaid diagram"); // the same text in a doc of the person's own
  // Back to an ordinary doc: nothing of the piece is left to draw while that one loads.
  Object.assign(view, { file: "/h/.local/state/astrolabe/folio/p.md", load() {}, newMarks: () => null });
  view.show("/r/b.md", cx); view.drawDiagrams(cx); await Promise.all(work);
  view.preview(view.previewed, cx); expect(drew.length).toBe(1);
});

test("astrolabe-doc: closing the last tab, a Folio piece, leaves nothing of it for a diagram still drawing", async () => {
  const text = (name: string) => `# ${name}\n\n\`\`\`mermaid\ngraph TD; ${name}-->B\n\`\`\`\n`;
  const { view, drew } = await pane(["/h/.local/state/astrolabe/folio/p.md"], 0, "wide");
  const work: Promise<void>[] = [], cx: any = { notify() {}, sleep: async () => {}, spawn: (f: any) => { work.push(f(cx)); } };
  const piece = view.file;
  Object.assign(view, { file: "/r/a.md", previewed: text("Mine"), pick() {} }); view.drawDiagrams(cx);
  Object.assign(view, { file: piece, previewed: text("Piece") }); // while the first one draws
  view.closeTab(0, cx); await Promise.all(work);
  expect([view.file, view.untrusted]).toEqual([null, false]);
  expect(drew.map((s) => /(\w+)-->/.exec(s)![1])).toEqual(["Mine"]);
});
