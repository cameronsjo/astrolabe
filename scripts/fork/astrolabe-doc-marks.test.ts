// FORK(astrolabe-doc): what changed in a doc since it was last read (CAM-3217): which words are
// marked, what counts as read, and that a reload never waits on, or is lost to, the compare.
import { test, expect } from "bun:test";
import { loadMarks } from "./astrolabe-doc-marks-load.ts";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const { changedIn, withOwnEdit, inFolded, withDoc, parseDocs, docsText, asRead, print, DOC_CHARS, FILE_CHARS } = await import(new URL("changed.js", mods).href);
const { fold } = await import(new URL("fold.js", mods).href);

const DOC = "# Retry\n\nTry three times, then stop and tell a person.\n\n- Store it.\n- Show it.\n\n## Out\n\nThe format stays.\n";
const marked = (a: string, b: string) => changedIn(a, b).ranges.map((r: any) => b.slice(r.start, r.end));
const lineAt = (text: string, o: number) => text.slice(o).split("\n")[0];

test("a small edit marks its new words, a reworded line all of them", () => {
  expect(marked(DOC, DOC.replace("three", "six"))).toEqual(["six"]);
  expect(marked(DOC, DOC.replace("The format stays.", "Nothing else moves here."))).toEqual(["Nothing else moves here."]);
  expect(marked(DOC, DOC.replace("- Show it.", "- Show it.\n- Send an id."))).toEqual(["- Send an id."]);
  // Neighboring new words are one mark; a code span is one word.
  expect(marked("Wait a bit, then go on with `a b`.", "Wait one full hour, then go on with `a c`.")).toEqual(["one full hour,", "`a c`"]);
});

test("removed text counts, at the line after it", () => {
  const now = DOC.replace("- Store it.\n", ""), d = changedIn(DOC, now);
  expect([d.places.map((p: number) => lineAt(now, p)), d.ranges]).toEqual([["- Show it."], []]);
  const end = changedIn("a\n\nb\n", "a\n");
  expect(end.places.length).toBe(1);
  expect(end.places[0]).toBeLessThanOrEqual(2);
});

test("blank lines and line endings are no change", () => {
  expect(changedIn(DOC, DOC.replace("\n\n- Store", "\n\n\n- Store")).places).toEqual([]);
  expect(changedIn(DOC, DOC.replaceAll("\n", "\r\n")).places).toEqual([]);
  const crlf = DOC.replace("three", "six").replaceAll("\n", "\r\n");
  expect(marked(DOC, crlf)).toEqual(["six"]);
});

test("a rewrite is said, not marked, and text added to a short doc is no rewrite", () => {
  const other = "# Bus\n\nPublish it.\n\n- One.\n- Two.\n\n## Risk\n\nSeven days.\n";
  expect(changedIn(DOC, other)).toMatchObject({ rewritten: true, ranges: [], tooBig: false });
  expect(changedIn(DOC, DOC + "\nMore.\n".repeat(60)).rewritten).toBe(false);
  expect(changedIn("x\n".repeat(2001), "y\n".repeat(2001)).tooBig).toBe(true);
});

test("a drawn diagram that changed counts without a mark", () => {
  const img = (x: string) => `Text.\n\n![Mermaid diagram](data:image/svg+xml,${x})\n`;
  expect(changedIn(img("a"), img("b"))).toMatchObject({ ranges: [] });
  expect(changedIn(img("a"), img("b")).places.length).toBe(1);
});

test("the person's own edit is read; what an agent changed around it is not", () => {
  const agent = DOC.replace("three", "six").replace("- Show it.", "- Show it.\n- Send an id."); // unread
  const mine = agent.replace("The format stays.", "The format may move.").replace("- Store it.\n", "");
  const read = withOwnEdit(DOC, agent, mine);
  expect(marked(read, mine)).toEqual(["six", "- Send an id."]);
  // A line they rewrote is read, whoever touched it before.
  const over = agent.replace("six times", "nine times");
  expect(marked(withOwnEdit(DOC, agent, over), over)).toEqual(["- Send an id."]);
  // What an agent removed stays a change.
  const cut = DOC.replace("- Store it.\n", ""), after = cut.replace("The format stays.", "Mine.");
  expect(changedIn(withOwnEdit(DOC, cut, after), after).places.length).toBe(1);
  expect(withOwnEdit(DOC, DOC, "x")).toBe("x");
});

test("marks follow the words into a zoom level, and stay off words it leaves out", () => {
  const was = "# A\n\nOne two. Three four.\n\nFive six. Seven eight.\n", now = was.replace("two", "2").replace("eight", "8");
  const folded = fold(now, 3), { ranges } = changedIn(was, now);
  expect(ranges.length).toBe(2);
  expect(inFolded(ranges, now, folded).map((r: any) => folded.text.slice(r.start, r.end))).toEqual(["2."]);
});

test("the kept texts stay under their size, oldest out first, and a long doc keeps only its print", () => {
  let docs: any[] = [];
  for (let i = 0; i < 8; i++) docs = withDoc(docs, `k${i}`, asRead(`${i}`.repeat(60000)));
  expect(docsText(docs).length).toBeLessThanOrEqual(FILE_CHARS);
  expect(docs.at(-1).key).toBe("k7");
  expect(parseDocs(docsText(docs))).toEqual(docs);
  expect(parseDocs("nonsense")).toEqual([]);
  const long = "x".repeat(DOC_CHARS + 1);
  expect(asRead(long)).toEqual({ print: print(long) });
});

// ---- the pane's side ----

function el(): any {
  const node: any = { key: null, kids: [], click: null };
  const proxy: any = new Proxy(node, { get(_t, name: string) {
    if (name in node) return node[name];
    if (name === "toJSON" || name === "then") return undefined;
    return (...a: any[]) => {
      if (name === "id") node.key = a[0]; else if (name === "when") { if (a[0]) a[1](proxy); }
      else if (name === "child") node.kids.push(a[0]); else if (name === "children") node.kids.push(...a[0]);
      else if (name === "on_click") node.click = a[0];
      return proxy;
    };
  } });
  return proxy;
}
const words = (r: any): string => (typeof r === "string" ? r : (r?.kids ?? []).map(words).filter(Boolean).join(" | "));
const find = (r: any, id: string): any => (r && typeof r === "object" ? (r.key === id ? r : (r.kids ?? []).map((k: any) => find(k, id)).find(Boolean)) : undefined);
const T = { accent: "#a", done: "#d", ansi1: "#1", ansi2: "#2" };

async function pane(disk: { text: string | null }, text: string, extra: any = {}) {
  const env = {
    div: el, v_flex: el, h_flex: el, appHome: () => "/app",
    readTextFile: async () => disk.text,
    writeTextFile: async (_p: string, next: string, was: string | null) => { if (was !== disk.text) throw new Error("stale"); disk.text = next; },
  };
  const { Marks } = await loadMarks(env);
  const tasks: Promise<any>[] = [];
  const cx: any = { notify() {}, sleep: async () => {}, spawn: (f: any) => { tasks.push(f(cx)); } };
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  const view: any = { on: null, layout: "wide", folded: null, mode: "Read", jumps: [], shownMode() { return this.mode; }, jumpTo(o: number) { this.jumps.push(o); }, drawnFrom: (s: string) => ({ text: s.replace(/^---\n[\s\S]*?---\n/, ""), props: /^---\n([\s\S]*?)---\n/.exec(s)?.slice(1) ?? [] }), ...extra };
  const marks = new Marks(view, "/d/a.md");
  const show = async (next: string) => { const d = view.drawnFrom(next); view.text = view.previewed = next; view.whole = d.text; view.props = d.props; marks.drew(cx); await settle(); };
  const press = async (id: string) => { find(marks.strip(T), id).click(null, cx); await settle(); };
  await show(text);
  return { marks, view, cx, show, press, settle, strip: () => { const s = marks.strip(T); return s && words(s); } };
}

test("the first open is read; changes pile up over reopening until Mark read", async () => {
  const disk = { text: null as string | null };
  const p = await pane(disk, DOC);
  expect(p.strip()).toBeNull();
  await p.show(DOC.replace("three", "six"));
  expect(p.strip()).toBe("1 change | since you last read | ↑ | ↓ | Show changes | Mark read");
  const next = DOC.replace("three", "six").replace("- Show it.\n", "");
  const q = await pane(disk, next);
  expect(q.strip()).toStartWith("2 changes");
  await q.press("doc-marks-next"); await q.press("doc-marks-next");
  expect(q.strip()).toContain("2 of 2");
  await q.press("doc-marks-next");
  expect(q.view.jumps.map((o: number) => lineAt(next, o))).toEqual(["Try six times, then stop and tell a person.", "## Out", "Try six times, then stop and tell a person."]);
  await q.press("doc-marks-show");
  expect(words(q.marks.changes(T))).toContain("Try three times, then stop and tell a person. | Try six times");
  await q.press("doc-marks-read");
  expect([q.strip(), q.marks.changes(T)]).toEqual([null, null]);
  expect((await pane(disk, next)).strip()).toBeNull();
});

test("a save from the pane is never marked, and doesn't count an agent's change as read", async () => {
  const p = await pane({ text: null }, DOC), agent = DOC.replace("three", "six"), mine = agent.replace("- Store it.", "- Keep it.");
  await p.show(agent);
  p.marks.saved(agent, mine, p.cx);
  await p.show(mine);
  expect(p.strip()).toStartWith("1 change |");
  expect(p.marks.diff.ranges.map((r: any) => mine.slice(r.start, r.end))).toEqual(["six"]);
});

test("nothing is marked over a text that isn't the one compared, or outside Read", async () => {
  const p = await pane({ text: null }, DOC);
  await p.show(DOC.replace("three", "six"));
  p.view.mode = "Split";
  expect(p.strip()).toBeNull();
  p.view.mode = "Read"; p.view.text = p.view.whole = "Newer.";
  const text = { highlight_range() { throw new Error("marked"); } };
  expect([p.strip(), p.marks.mark(text, T)]).toEqual([null, text]);
});

test("front matter, a long doc and a store that can't be used still say something changed", async () => {
  const p = await pane({ text: null }, "---\na: 1\n---\n# Go\n");
  await p.show("---\na: 2\n---\n# Go\n");
  expect(p.strip()).toBe("1 change | in its front matter | Show changes | Mark read");
  const long = await pane({ text: null }, "x ".repeat(DOC_CHARS));
  await long.show("y ".repeat(DOC_CHARS));
  expect(long.strip()).toBe("Changed | since you last read, too long to mark | Mark read");
  await long.press("doc-marks-read");
  expect(long.strip()).toBeNull();
  const broken = await pane({ get text() { throw new Error("no"); } } as any, DOC);
  await broken.show(DOC.replace("three", "six"));
  expect(broken.strip()).toStartWith("1 change");
});
