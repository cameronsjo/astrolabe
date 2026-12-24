// FORK(astrolabe-doc): what changed in a doc since it was last read (CAM-3217): which words are
// marked, what counts as read, and that a reload never waits on, or is lost to, the compare.
import { test, expect } from "bun:test";
import { loadMarks } from "./astrolabe-doc-marks-load.ts";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const { unread, RANGES_MAX, inDiagrams, placeInDiagrams, changedIn, withOwnEdit, inFolded, withDoc, parseDocs, docsText, asRead, print, DOC_CHARS, FILE_CHARS } = await import(new URL("changed.js", mods).href);
const { withDiagrams, diagramSwaps } = await import(new URL("doc.js", mods).href);
const { fold } = await import(new URL("fold.js", mods).href);
const { parsePicks } = await import(new URL("picks.js", mods).href);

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

test("a drawn diagram moves the marks after it, and has none of its own", () => {
  const doc = (edges: number, tail: string) => `Text.\n\n\`\`\`mermaid\ngraph TD\n${"a --> b\n".repeat(edges)}\`\`\`\n\n${tail}\n`;
  const was = doc(12, "The end is near."), now = doc(13, "The end is here."), d = changedIn(was, now);
  expect(d).toMatchObject({ rewritten: false });
  for (const drawing of [{ url: `data:image/svg+xml,${"x".repeat(400)}` }, { url: "d:x" }, { error: "bad" }]) {
    const drawn = () => drawing, whole = withDiagrams(now, drawn), swaps = diagramSwaps(now, drawn);
    const words = inDiagrams(d.ranges, swaps).map((r: any) => whole.slice(r.start, r.end));
    expect(words.at(-1)).toBe("here.");
    expect(words.length).toBe("url" in drawing ? 1 : 2);
    expect(lineAt(whole, placeInDiagrams(d.places.at(-1), swaps))).toBe("The end is here.");
    if ("url" in drawing) expect(lineAt(whole, placeInDiagrams(d.places[0], swaps))).toStartWith("![Mermaid diagram]");
  }
  // One run of new lines with a drawing inside: the words on both sides.
  const added = "Text.\n\nNew one.\n```mermaid\ngraph TD\n```\nNew two.\n", drawn = () => ({ url: "d:x" });
  const whole = withDiagrams(added, drawn);
  expect(inDiagrams(changedIn("Text.\n", added).ranges, diagramSwaps(added, drawn)).map((r: any) => whole.slice(r.start, r.end).trim())).toEqual(["New one.", "New two."]);
  // The same with one that didn't draw: its text is marked, the app's note under it is not.
  const bad = () => ({ error: "bad" }), noted = withDiagrams(added, bad);
  const pieces = inDiagrams(changedIn("Text.\n", added).ranges, diagramSwaps(added, bad)).map((r: any) => noted.slice(r.start, r.end));
  expect(pieces[0]).toStartWith("New one.\n```mermaid");
  expect(pieces.map((p: string) => p.trim()).at(-1)).toBe("New two.");
  expect(pieces.join("")).not.toContain("didn't draw");
});

test("many new lines are one range, and a doc full of small edits stays under the cap", () => {
  expect(changedIn(DOC, DOC + "\nMore.\n".repeat(700)).ranges.length).toBe(1);
  const rows = (w: string) => Array.from({ length: 900 }, (_x, i) => `Line ${i} has the ${w} in it.\nSame ${i}.\n`).join("");
  const d = changedIn(rows("old"), rows("new"));
  expect([d.places.length, d.ranges.length]).toEqual([900, RANGES_MAX]);
  // A long rewrite sharing common words with the old text is weighed within a budget.
  const long = (w: string) => Array.from({ length: 1900 }, (_x, i) => `the ${w}${i} of a ${w} and the ${w}${i * 7} is in it`).join("\n");
  const began = performance.now();
  expect(changedIn(long("old"), long("new"))).toMatchObject({ rewritten: true, ranges: [] });
  withOwnEdit(long("old"), long("new"), long("new") + "\nmine");
  expect(performance.now() - began).toBeLessThan(2000);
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
  // An agent's deletion next to a line both changed stays unread.
  const base = "Intro\n\nNever delete the backups.\nRetry three times a day.\n\nEnd\n", theirs = base.replace("Never delete the backups.\n", "").replace("three", "nine"), own = theirs.replace("nine", "ten");
  expect(withOwnEdit(base, theirs, own).split("\n")).toEqual(["Intro", "", "Never delete the backups.", "Retry ten times a day.", "", "End"]);
  // List markers, check boxes and table bars don't make two lines alike.
  for (const [gone, old] of [["- [ ] Never delete the backups", "- [ ] Retry three times"], ["| backups | keep |", "| retries | three times |"], ["- backups", "- three logs"], ["1. backups", "2. three logs"]]) {
    const agent = old.replace("three", "nine");
    expect(withOwnEdit(`${gone}\n${old}\n`, `${agent}\n`, `${agent.replace("nine", "ten")}\n`)).toBe(`${gone}\n${old.replace("three", "ten")}`);
  }
  // The likest line is the pair, not the first one that would do.
  expect(withOwnEdit("Delete the backups\nKeep the backups nightly\n", "Keep the backups weekly\n", "Keep the backups hourly\n")).toBe("Delete the backups\nKeep the backups hourly");
});

test("marks follow the words into a zoom level, and stay off words it leaves out", () => {
  const was = "# A\n\nOne two. Three four.\n\nFive six. Seven eight.\n", now = was.replace("two", "2").replace("eight", "8");
  const folded = fold(now, 3), { ranges } = changedIn(was, now);
  expect(ranges.length).toBe(2);
  expect(inFolded(ranges, now, folded).map((r: any) => folded.text.slice(r.start, r.end))).toEqual(["2."]);
  // At Outline a section's first table has a second spot, for its link: the table's own is used.
  const table = (w: string) => `# A\n\n| Name | Is |\n| --- | --- |\n| one | ${w} |\n\nMore text. And more.\n`, t2 = table("blue"), top = fold(t2, 4);
  expect(inFolded(changedIn(table("red"), t2).ranges, t2, top).map((r: any) => top.text.slice(r.start, r.end))).toEqual(["blue"]);
  // Several new paragraphs are one range of the doc, and each is marked at every level.
  const start = "# A\n\nOld one. Old two.\n", more = `${start}\nNew first. And more.\n\nNew second. And more.\n`, brief = fold(more, 3);
  expect(inFolded(changedIn(start, more).ranges, more, brief).map((r: any) => brief.text.slice(r.start, r.end).trim())).toEqual(["New first.", "New second."]);
  // Claude's picks can start a paragraph with a later sentence, which may open like the one left out.
  const plan = (w: string) => `The ${w} plan stands. The new queue is full. The end.`;
  const tints = (reply: string, level: number, doc = plan) => {
    const text = doc("new"), f = fold(text, level, new Set(), parsePicks(reply, text));
    return inFolded(changedIn(doc("old"), text).ranges, text, f).map((r: any) => f.text.slice(r.start, r.end).trim());
  };
  expect([tints("1: 2", 3), tints("1: 1", 3), tints("1: 1 3", 2), tints("1: 2", 3, (w) => `> ${plan(w)}`), tints("1*: 2", 4, (w) => `# A\n\n${plan(w)}`)]).toEqual([[], ["new"], ["new"], [], []]);
  expect(tints("1: 1", 4, (w) => `# A\n\n> All ${w} here.`)).toEqual(["new"]); // a quote drawn whole keeps its tint
});

test("the kept texts stay under their size, the oldest down to a print, and a long doc keeps only its print", () => {
  let docs: any[] = [];
  for (let i = 0; i < 8; i++) docs = withDoc(docs, `k${i}`, asRead(`${i}`.repeat(60000)));
  expect(docsText(docs).length).toBeLessThanOrEqual(FILE_CHARS);
  expect(docs.map((d) => d.text === undefined)).toEqual([true, true, true, true, false, false, false, false]);
  expect(docs[0]).toEqual({ key: "k0", print: print("0".repeat(60000)) }); // it can still say that it changed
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
const kept: Record<string, any> = {}; // the app's shared values
const T = { accent: "#a", done: "#d", ansi1: "#1", ansi2: "#2" };

async function pane(disk: { text: string | null }, text: string, extra: any = {}) {
  const env = {
    div: el, v_flex: el, h_flex: el, shared: (k: string) => kept[k], setShared: (k: string, v: any) => { kept[k] = v; }, appHome: () => "/app",
    readTextFile: async () => disk.text,
    writeTextFile: async (_p: string, next: string, was: string | null) => { if (was !== disk.text) throw new Error("stale"); disk.text = next; },
  };
  const { Marks } = await loadMarks(env);
  const tasks: Promise<any>[] = [];
  const cx: any = { notify() {}, sleep: async () => {}, spawn: (f: any) => { tasks.push(f(cx)); } };
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  const view: any = { look: () => ({ size: 13 }), on: null, layout: "wide", folded: null, mode: "Read", jumps: [], shownMode() { return this.mode; }, jumpTo(o: number) { this.jumps.push(o); }, swaps: [], drawnFrom: (s: string) => ({ plain: s.replace(/^---\n[\s\S]*?---\n/, ""), props: /^---\n([\s\S]*?)---\n/.exec(s)?.slice(1) ?? [] }), ...extra };
  const marks = view.marks = new Marks(view, "/d/a.md");
  const show = async (next: string) => { const d = view.drawnFrom(next); view.text = view.previewed = next; view.whole = view.plain = d.plain; view.props = d.props; marks.drew(cx); await settle(); };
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
  p.marks.saved(agent, mine);
  await p.show(mine);
  expect(p.strip()).toStartWith("1 change |");
  expect(p.marks.diff.ranges.map((r: any) => mine.slice(r.start, r.end))).toEqual(["six"]);
});

test("two panes on one doc agree on what was read", async () => {
  const disk = { text: null as string | null }, agent = DOC.replace("three", "six"), mine = agent.replace("- Store it.", "- Keep it.");
  const a = await pane(disk, DOC), b = await pane(disk, DOC);
  await a.show(agent); await b.show(agent);
  await a.press("doc-marks-read");
  b.marks.again(b.cx); await b.settle();
  expect(b.strip()).toBeNull();
  // A save in one is no change in the other, and the other's next save keeps it read.
  a.marks.saved(agent, mine); await a.show(mine);
  await b.show(mine);
  expect(b.strip()).toBeNull();
  b.marks.saved(mine, mine + "Last.\n"); await b.show(mine + "Last.\n");
  expect([b.strip(), (await pane(disk, mine + "Last.\n")).strip()]).toEqual([null, null]);
});

test("a doc left before its first look writes nothing down", async () => {
  const disk = { text: null as string | null }, p = await pane(disk, DOC), had = disk.text;
  const Marks = p.marks.constructor;
  const left = new Marks(p.view, "/d/b.md"); // the view shows a.md
  left.drew(p.cx); await p.settle();
  expect([disk.text, left.read]).toEqual([had, null]);
});

test("nothing is marked over a text that isn't the one compared, or outside Read", async () => {
  const p = await pane({ text: null }, DOC);
  await p.show(DOC.replace("three", "six"));
  p.view.mode = "Split";
  expect(p.strip()).toBeNull();
  p.view.mode = "Read"; p.view.text = p.view.plain = "Newer.";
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

test("the other tabs are compared with what was read of each", async () => {
  const files: Record<string, string | null> = { "/app/astrolabe/docs-read.json": docsText([{ key: ":/a", text: "One." }, { key: ":/b", text: "One. Two." }, { key: ":/c", print: print("Three.") }, { key: ":/f", text: "---\ntags:\n  - draft\n---\nOne." }, { key: ":/g", text: "---\nstatus: draft\n---\nOne." }, { key: ":/gone", text: "x" }, { key: ":/lost", text: "x" }]),
    "/a": "One. More.", "/b": "One. Two.  \n\n", "/c": "Three", "/new": "Never opened.", "/gone": null, "/f": "---\ntags:\n  - final\n---\nOne.", "/g": "---\nstatus: done\n---\nOne." };
  const { forReading } = await import(new URL("../../defaults/mods/astrolabe-doc/doc.js", import.meta.url).href);
  const says = (s: string) => { const r = forReading(s); return { plain: r.text, props: r.props }; };
  const read: string[] = [], tasks: Promise<any>[] = [];
  let drawn = 0;
  const cx: any = { notify() { drawn++; }, sleep: async () => {}, spawn: (f: any) => { tasks.push(f(cx)); } };
  const { OtherTabs } = await loadMarks({ div: el, appHome: () => "/app", readTextFile: async (p: string) => { read.push(p); if (!(p in files)) throw new Error("no answer"); return files[p]; } });
  const names = ["/a", "/b", "/c", "/new", "/gone", "/lost", "/f", "/g"];
  const others = new OtherTabs({ on: null, file: "/shown", tabs: [...names, "/shown"] });
  const look = async () => { others.look(names, (s: string) => s, says, cx); while (tasks.length) await tasks.shift(); };
  await look();
  expect([[...others.changed], others.any(), read.includes("/new")]).toEqual([["/a", "/c", "/g"], true, false]); // f's change is one Read doesn't draw: the strip has nothing to say either
  await look();
  expect(drawn).toBe(3); // nothing new, nothing drawn
  delete files["/a"]; files["/c"] = "Three."; files["/g"] = null; // one can't be reached: it stays as it was
  await look();
  expect([...others.changed]).toEqual(["/a"]);
  files["/a"] = "One.\0"; await look();
  expect(others.any()).toBe(false); // binary by now: opening it shows no strip
  files["/a"] = "One. More."; await look();
  expect(others.any()).toBe(true);
  others.view.file = "/a";
  expect([others.has("/a"), others.any()]).toEqual([false, false]);
  expect(unread([], ":/a", "x", says)).toBe(false);
  // A compare the app cuts off (it throws here) isn't tried again on the same text.
  let tries = 0;
  const dies = () => { tries++; throw new Error("cut off"); };
  files["/b"] = "One. Slow.";
  for (let i = 0; i < 2; i++) { others.look(["/b"], (s: string) => s, dies, cx); while (tasks.length) await tasks.shift(); }
  expect([tries, others.changed.has("/b")]).toEqual([1, false]);
  others.view.tabs = ["/a", "/b"]; others.view.file = "/shown"; await look(); // the first thing a look does is let closed tabs go
  others.look([], (s: string) => s, says, cx); while (tasks.length) await tasks.shift();
  expect([...others.last.keys()].sort()).toEqual(["/a", "/b"]);
  // On a slow machine a newer look takes over mid-way: it goes on with the tabs not yet asked.
  read.length = 0; others.asked.clear();
  const slow = [...["/b", "/c", "/f"]];
  others.look(slow, (s: string) => s, says, { ...cx, notify() {}, spawn: (f: any) => { tasks.push(f({ sleep: async () => {} })); } });
  while (!read.includes("/b")) await Promise.resolve();
  others.look(slow, (s: string) => s, says, cx); while (tasks.length) await tasks.shift();
  expect(read.filter((p) => !p.startsWith("/app"))).toEqual(["/b", "/c", "/f", "/b"]);
});
