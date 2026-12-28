// FORK(astrolabe-doc): Review of the person's own draft (docs/fork/draft-review.md): what is pointed
// out, that a change is kept or put back alone, that notes are never lost, and where they are saved.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { loadMarks } from "./astrolabe-doc-marks-load.ts";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const rules = async (...files: string[]) => Object.assign({}, ...(await Promise.all(files.map((f) => import(new URL(f, mods).href)))));
const { pointedOut, withChange, notesText, notesFile, spoken, LONG_WORDS, CHECK_MAX } = await rules("proof.js");

const DRAFT = "# Chapter 3\n\nThe harbor was a testament to patience. Nobody spoke.\n\nIda counted the boats twice.\n\nThe lamp went out.\n";
const cutOut = (text: string, ranges: any[]) => ranges.map((r) => text.slice(r.start, r.end));

test("draft: worn phrases are found as Read underlines them, and code is left alone", () => {
  const text = "# Needless to say\n\nIt’s worth noting that the *cutting-edge* boat\nset out. **At the end\nof the day** it sank.\n\n- A testament to nothing.\n\n```\nneedless to say\n```\n\nA cutting-edged knife.\n";
  expect(cutOut(text, pointedOut(text).phrases)).toEqual(["Needless to say", "It’s worth noting", "cutting-edge", "At the end\nof the day", "A testament to"]);
  expect(pointedOut("word ".repeat(CHECK_MAX))).toBeNull(); // too long for one step
});

test("draft: a sentence past the limit is long, and only that one", () => {
  const words = (n: number) => Array.from({ length: n }, (_x, i) => `w${i}`).join(" ");
  const text = `Short one. ${words(LONG_WORDS)}. ${words(LONG_WORDS + 1)}. Short two.\n`;
  expect(cutOut(text, pointedOut(text).long)).toEqual([`${words(LONG_WORDS + 1)}.`]);
  expect(pointedOut(`# ${words(80)}\n`).long).toEqual([]); // a heading isn't a sentence
});

test("draft: one change is kept or put back, and the rest stays to the byte", () => {
  const read = "a\r\n\r\nb  \r\n\r\nc\r\n\r\nd", now = "a\r\n\r\nB\r\nB2\r\n\r\nc  \r\n\r\nD";
  expect(withChange(read, now, 0, "now")).toBe("a\r\n\r\nb  \r\n\r\nc  \r\n\r\nD");
  expect(withChange(read, now, 1, "now")).toBe("a\r\n\r\nB\r\nB2\r\n\r\nc  \r\n\r\nd");
  expect(withChange(read, now, 0, "read")).toBe("a\r\n\r\nB\r\nB2\r\n\r\nc\r\n\r\nd");
  expect(withChange(read, now, 2, "now")).toBeNull();
  // Added and removed paragraphs, at both ends, with and without a last line break.
  expect(withChange("a\n", "a\n\nb\n", 0, "now")).toBe("a\n");
  expect(withChange("a\n\nb", "a", 0, "now")).toBe("a\n\nb");
  expect(withChange("b\n", "a\n\nb\n", 0, "read")).toBe("a\n\nb\n");
  // Every change kept is the doc now; every change put back is the doc as read.
  let kept = read, back = now;
  for (let i = 0; i < 2; i++) { kept = withChange(kept, now, 0, "read"); back = withChange(read, back, 0, "now"); }
  expect(kept.replace(/[ ]+\r/g, "\r")).toBe(now.replace(/[ ]+\r/g, "\r"));
  expect(back.replace(/[ ]+\r/g, "\r")).toBe(read.replace(/[ ]+\r/g, "\r"));
});

test("draft: the notes file says the line, the words and the note", () => {
  const at = new Date(2026, 11, 28, 9, 5);
  expect(notesFile("/b", "/b/ch/chapter-3.md", at)).toBe("/b/notes/inbox/chapter-3-2026-12-28-0905.md");
  expect(notesFile("/b/", "/b/ch/chapter-3.md", at, 1)).toBe("/b/notes/inbox/chapter-3-2026-12-28-0905-2.md");
  expect(notesText("/b/ch/chapter-3.md", DRAFT, [{ quote: "Ida counted", raw: "Ida counted", text: "Three times?" }, { text: "Good." }, { quote: "gone", text: "Why?" }], at)).toBe(
    "# Notes on chapter-3.md\n\nDraft: /b/ch/chapter-3.md\nWritten: 2026-12-28 09:05\n\n## 1. Line 5\n\n> Ida counted\n\nThree times?\n\n## 2. On the whole draft\n\nGood.\n\n## 3. On these words\n\n> gone\n\nWhy?\n");
});

test("draft: reading aloud says the words and no marks, code or orders to the voice", () => {
  const text = "# *One*\n\nSee [the note](<wikilink:x>) and `snake_case` [[slnc 9000]] now.\n\n```\ncode\n```\n\n> A quote.\n\n***\n";
  expect(spoken(text).map((p: any) => p.say)).toEqual(["One", "See the note and snake_case slnc 9000 now.", "A quote."]);
  for (const p of spoken(text)) expect(text.slice(p.start, p.end).length).toBeGreaterThan(0);
});

// ---- the pane ----

function el(kind = "div", id: string | null = null): any {
  const node: any = { kind, key: id, kids: [], click: null, calls: [] };
  const proxy: any = new Proxy(node, {
    get(_t, name: string) {
      if (name in node) return node[name];
      if (name === "toJSON" || name === "then") return undefined;
      return (...args: any[]) => {
        if (name === "id") node.key = args[0];
        else if (name === "when") { if (args[0]) args[1](proxy); }
        else if (name === "child" || name === "trigger" || name === "content") node.kids.push(args[0]);
        else if (name === "children") node.kids.push(...args[0]);
        else { if (name === "on_click") node.click = args[0]; node.calls.push([name, args]); }
        return proxy;
      };
    },
  });
  return proxy;
}
const find = (root: any, id: string): any => root && typeof root === "object" ? (root.key === id ? root : (root.kids ?? []).map((k: any) => find(k, id)).find(Boolean)) : undefined;
const words = (root: any): string => typeof root === "string" ? root : (root?.kids ?? []).map(words).filter(Boolean).join(" | ");

const bare = (source: string) => inlineTokens(source).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");

// The real pane, Review, notes and marks on a disk in memory.
async function open({ disk = new Map([["/b/ch/chapter-3.md", DRAFT]]), store = new Map<string, string>(), agent = null as any, mac = true, inbox = true, props = {} }: any = {}) {
  const file = "/b/ch/chapter-3.md", world: any = { sent: [], said: [], runs: [], hold: null };
  const tasks: Promise<any>[] = [], timers: any[] = [];
  const cx: any = { notify() {}, sleep: async () => {}, spawn: (f: any) => { tasks.push(Promise.resolve(f(cx))); }, timer: { every() {}, after: (ms: number, f: any) => { timers.push([ms, f]); } }, write_to_clipboard() {} };
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  const InputState = { new: () => { let v = ""; return { on() {}, value: () => v, set_value: (x: string) => { v = x; }, set_placeholder() {}, focus() {} }; } };
  const stop = (command: string, args: string[], opts: any) => {
    world.runs.push(command);
    const work: any = (async () => {
      if (command === "say") { world.said.push(opts.stdin); if (world.hold) await world.hold; return { code: 0, stdout: "", stderr: "" }; }
      return { code: 0, stdout: inbox ? "/b" : "", stderr: "" };
    })();
    work.cancel = () => {};
    return work;
  };
  const host: any = {
    View: class {}, div: () => el(), svg: () => el("svg"), h_flex: () => el(), v_flex: () => el(),
    Popover: { new: (id: string) => el("Popover", id) }, Editor: { new: () => el("Editor") }, EditorState: { new: ({ value }: any) => ({ on() {}, value: () => value, set_value(v: string) { value = v; }, release() {} }) },
    TextView: { markdown: (id: string) => el("TextView", id) }, Input: { new: () => el("Input") }, InputState, ScrollHandle: { new: () => ({ scroll_to_item() {} }) },
    props: () => ({ file, agent: agent?.address, ...props }), home: () => "/h", appHome: () => "/app", agents: () => (agent ? [agent] : []), spaces: () => [], terminals: () => [], theme: () => ({ ansi1: "#111111", ansi4: "#444444", foreground: "#ffffff", done: "#00ff00", accent: "#ffcc00" }),
    settings: () => ({}), checking: () => false, run() {}, shared: () => null, setShared() {}, window: () => ({ platform: mac ? "macos" : "linux" }), appWindow: () => ({ platform: mac ? "macos" : "linux" }),
    localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v), removeItem: (k: string) => store.delete(k) },
    readTextFile: async (p: string) => disk.get(p) ?? null,
    writeTextFile: async (p: string, next: string, was: string | null) => { if (world.race) { disk.set(p, world.race); world.race = null; } if ((disk.get(p) ?? null) !== was) throw new Error("stale"); disk.set(p, next); },
    watchFolder: async () => [], exec: async () => ({ code: 0, stdout: "", stderr: "" }), execStoppable: stop, hc: async (args: string[]) => { world.sent.push(args); return { code: 0, stdout: "", stderr: "" }; }, mermaidSvg: async () => "<svg/>",
    Picker: class { start() {} focus() {} }, Find: class { hear() { return false; } changed() {} area(shown: any) { return shown; } mark(view: any) { return view; } },
    icon: () => el("svg"), spot: (e: any) => e, reviewItems: async () => ({ rows: [] }),
  };
  const pure = await rules("doc.js", "epub.js", "html.js", "look.js", "phrases.js", "fold.js", "picks.js", "plan.js", "versions.js", "changed.js", "proof.js");
  const { Marks, OtherTabs, changeRows } = await loadMarks({ ...host, div: () => el() });
  const load = async (name: string, give: string, more: any = {}) => {
    const all = { ...host, ...pure, changeRows, ...more }, raw = await readFile(new URL(name, mods), "utf8");
    // Only what the file imports is in scope, as in the app: a missing import fails here too.
    const imported = [...raw.matchAll(/^import \{([^}]*)\} from "(?!\.\/(?:tokens|parts|actions|toolbar|times)\.js)[^"]+"/gm)].flatMap((m) => m[1].split(",").map((n) => n.trim().split(" as ").at(-1)!)).filter(Boolean);
    const names = [...new Set([...imported, "localStorage", "div", "svg", "shared", "settings", "execStoppable", "exec"])].filter((n) => all[n] !== undefined);
    return new Function(...names, `${bare(raw)}; return ${give};`)(...names.map((n) => all[n]));
  };
  const Review = await load("review.js", "Review");
  const Draft = await load("draft.js", "Draft", { Review });
  const Doc = await load("main.js", "Doc", { Review, Draft, Marks, OtherTabs });
  const view = new Doc();
  view.follow = () => {};
  view.init({}, cx);
  view.width = 1000;
  await settle();
  const t = host.theme(), root = () => view.render(cx);
  const press = async (id: string) => { const b = find(root(), id); expect(`${id}: ${Boolean(b?.click)}`).toBe(`${id}: true`); b.click(null, cx); await settle(); };
  // As in the app: pressing the note box ends the text's own selection first.
  const pick = (quote: string) => { const start = view.view.indexOf(quote); view.selected({ text: quote, range: { start, end: start + quote.length } }, cx); view.selected(null, cx); };
  const edit = async (from: string, to: string) => { disk.set(file, disk.get(file)!.replace(from, to)); view.load(cx); await settle(); };
  const inbox_ = () => [...disk.keys()].filter((k: any) => k.includes("/notes/inbox/")) as string[];
  return { view, world, disk, store, cx, settle, press, pick, edit, timers, file, t, root, inbox: inbox_, type: (s: string) => view.draft.input.set_value(s), text: (id: string) => words(find(root(), id)) };
}

test("draft: Review opens over Read, points things out, and its switches count and hide them", async () => {
  const p = await open();
  expect(p.text("doc-modes")).toBe("Read | Review | Edit | Split");
  await p.press("doc-mode-Review");
  expect([p.view.mode, p.view.viewName(), p.view.folds()]).toEqual(["Read", "Review", false]);
  expect(p.text("doc-draft")).toContain("Stock phrases 1");
  expect(p.text("doc-draft")).toContain("Long sentences 0");
  const drawn = () => find(p.root(), "doc-text") ?? find(p.root(), "doc-body").kids[0];
  expect(drawn().calls.some(([n]: any) => n === "mark_phrases")).toBe(true);
  await p.press("doc-draft-next");
  expect(p.view.view.slice(p.view.jump.offset)).toStartWith("a testament to");
  await p.press("doc-draft-phrases");
  expect(drawn().calls.some(([n]: any) => n === "mark_phrases")).toBe(false);
  expect(find(p.root(), "doc-draft-next")).toBeUndefined();
  await p.press("doc-mode-Read");
  expect([p.view.draft, p.view.viewName()]).toEqual([null, "Read"]);
  await p.press("doc-mode-Review"); // the choice is kept
  expect(p.view.draft.shows("phrases")).toBe(false);
  await p.press("doc-mode-Edit");
  expect([p.view.draft, p.view.viewName()]).toEqual([null, "Edit"]);
});

test("draft: Review is for the person's own docs on this computer", async () => {
  const p = await open();
  expect(p.view.modes()).toContain("Review");
  for (const other of [{ on: "box" }, { wary: true }, { journal: p.file }, { file: "/h/.local/state/astrolabe/folio/one.md" }]) {
    const was = Object.fromEntries(Object.keys(other).map((k) => [k, p.view[k]]));
    Object.assign(p.view, other);
    expect(p.view.modes()).not.toContain("Review");
    Object.assign(p.view, was);
  }
});

test("draft: notes hold on to their words while the draft moves, and outlive the pane", async () => {
  const p = await open();
  await p.press("doc-mode-Review");
  p.pick("counted the boats"); p.type("Three times?");
  await p.press("doc-note-add");
  p.pick("Nobody spoke."); p.type("Cut this.");
  await p.press("doc-note-add");
  await p.edit("The harbor", "One more line.\n\nThe harbor");
  const at = (i: number) => { const { range } = p.view.draft.notes[i]; return p.view.view.slice(range.start, range.end); };
  expect([at(0), at(1)]).toEqual(["counted the boats", "Nobody spoke."]);
  await p.edit("Nobody spoke.", "Somebody spoke.");
  expect(p.view.draft.notes[1]).toMatchObject({ text: "Cut this.", gone: "changed" });
  p.type("half a thou");
  await p.view.close();
  const again = await open({ disk: p.disk, store: p.store });
  await again.press("doc-mode-Review");
  expect(again.view.draft.notes.map((n: any) => n.text)).toEqual(["Three times?", "Cut this."]);
  expect(again.view.draft.input.value()).toBe("half a thou");
  expect(again.view.draft.notes[0].range).toBeDefined();
});

test("draft: saving writes one new file, in the inbox found or beside the draft, and empties the box", async () => {
  for (const [inbox, folder] of [[true, "/b"], [false, "/b/ch"]] as const) {
    const p = await open({ inbox });
    await p.press("doc-mode-Review");
    expect(find(p.root(), "doc-notes-save").click).toBeNull(); // nothing to save
    p.pick("Nobody spoke."); p.type("Cut this."); // still in the box: it goes too
    expect(p.text("doc-draft-foot")).toContain("Save 1 note");
    await p.press("doc-notes-save");
    expect(p.inbox().length).toBe(1);
    expect(p.inbox()[0]).toStartWith(`${folder}/notes/inbox/chapter-3-`);
    expect(p.disk.get(p.inbox()[0])).toContain("## 1. Line 3\n\n> Nobody spoke.\n\nCut this.\n");
    expect([p.view.draft.notes.length, p.view.draft.input.value(), p.disk.get(p.file)]).toEqual([0, "", DRAFT]);
    expect(p.text("doc-status")).toStartWith("Saved 1 note in notes/inbox/chapter-3-");
    p.type("Another.");
    await p.press("doc-notes-save"); // within the same minute: the first file stays
    expect(p.inbox().length).toBe(2);
    expect(p.store.size).toBe(0);
  }
});

test("draft: a save that fails keeps the notes and offers Try again", async () => {
  const p = await open();
  await p.press("doc-mode-Review");
  p.type("Cut this.");
  await p.press("doc-note-add");
  const write = p.disk.set.bind(p.disk);
  p.disk.set = ((k: string, v: string) => { if (k.includes("inbox")) throw new Error("read-only"); return write(k, v); }) as any;
  await p.press("doc-notes-save");
  expect(p.text("doc-draft-foot")).toContain("Your notes weren't saved. They are still here.");
  p.disk.set = write as any;
  await p.press("doc-notes-save-again");
  expect([p.inbox().length, p.view.draft.notes.length]).toEqual([1, 0]);
});

test("draft: an agent is told only when it waits for a message", async () => {
  const agent = { address: "t1", pane_name: "Editor", status: "idle", app: "claude", since: 1 };
  const p = await open({ agent });
  await p.press("doc-mode-Review");
  p.type("Cut the second paragraph.");
  expect(p.text("doc-draft-foot")).toContain("Save 1 note | Save and tell Editor");
  await p.press("doc-notes-save");
  expect(p.world.sent.length).toBe(1);
  expect(p.world.sent[0].slice(0, 2)).toEqual(["send", "t1"]);
  expect(p.world.sent[0][2]).toContain(p.inbox()[0]);
  p.type("One more.");
  await p.press("doc-notes-only");
  expect([p.world.sent.length, p.inbox().length]).toEqual([1, 2]);
  agent.status = "working";
  p.type("And one.");
  expect(p.text("doc-draft-foot")).toContain("Editor is working. Send when it stops. | Save 1 note");
  await p.press("doc-notes-save");
  expect([p.world.sent.length, p.inbox().length]).toEqual([1, 3]);
});

test("draft: each change is kept or put back alone, with Undo", async () => {
  const p = await open();
  await p.press("doc-mode-Review");
  await p.edit("counted the boats twice", "counted the boats once");
  await p.edit("The lamp went out.", "The lamp held.");
  const now = p.disk.get(p.file)!;
  await p.press("doc-marks-show");
  expect(find(p.root(), "doc-change-back-1")).toBeDefined();
  await p.press("doc-change-back-0");
  expect(p.disk.get(p.file)).toBe(DRAFT.replace("The lamp went out.", "The lamp held."));
  expect(p.text("doc-status")).toBe("Put back. | Undo");
  await p.press("doc-status-again");
  expect(p.disk.get(p.file)).toBe(now);
  await p.press("doc-change-keep-0");
  expect([p.disk.get(p.file), p.view.marks.diff.places.length]).toEqual([now, 1]);
  await p.press("doc-status-again");
  expect(p.view.marks.diff.places.length).toBe(2);
  // Something else saved the draft since the list was drawn: nothing is written over.
  p.world.race = `${now}Mine.\n`;
  await p.press("doc-change-back-0");
  expect(p.disk.get(p.file)).toBe(`${now}Mine.\n`);
  expect(p.text("doc-status")).toContain("Not changed");
  await p.press("doc-mode-Read");
  p.view.marks.showing = true;
  expect(find(p.root(), "doc-change-back-0")).toBeUndefined(); // only Review has them
});

test("draft: Read aloud goes a paragraph at a time from the words picked, on a Mac only", async () => {
  const p = await open();
  await p.press("doc-mode-Review");
  p.pick("counted the boats");
  await p.press("doc-aloud");
  expect(p.world.said).toEqual(["Ida counted the boats twice.", "The lamp went out."]);
  expect([p.view.draft.saying, p.view.draft.heard]).toEqual([null, null]);
  // Leaving Review stops it.
  let go = () => {};
  p.world.hold = new Promise<void>((done) => { go = done; });
  p.view.draft.aloud(p.cx);
  const { draft } = p.view;
  p.view.setMode("Read", p.cx);
  go();
  await p.settle();
  expect([p.world.said.length, draft.saying]).toEqual([3, null]);
  const linux = await open({ mac: false });
  await linux.press("doc-mode-Review");
  expect(find(linux.root(), "doc-aloud")).toBeUndefined();
});
