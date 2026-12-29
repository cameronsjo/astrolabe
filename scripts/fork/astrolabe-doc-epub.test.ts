// FORK(astrolabe-doc): tests for the native EPUB reader, local/remote PDF handoff (CAM-3443),
// and CAM-3428 regressions. Zero external dependencies: builds real .epub zip archives via
// Python 3 stdlib and exercises epub.js, doc.js, link.js, and main.js directly in bun.
import { describe, test, expect, afterAll, setDefaultTimeout } from "bun:test";
setDefaultTimeout(20000);
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, symlinkSync, mkdirSync, openSync, ftruncateSync, closeSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const epubMod = () => import(new URL("../../defaults/mods/astrolabe-doc/epub.js", import.meta.url).href);
const docMod = () => import(new URL("../../defaults/mods/astrolabe-doc/doc.js", import.meta.url).href);

const tempDirs: string[] = [];
function makeTmpDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "astrolabe-epub-test-"));
  tempDirs.push(dir);
  return dir;
}

afterAll(() => {
  for (const d of tempDirs) rmSync(d, { recursive: true, force: true });
});

function buildZip(outPath: string, entries: Record<string, string | Buffer>) {
  const py = `
import base64, json, sys, zipfile
out = sys.argv[1]
items = json.loads(sys.stdin.read())
with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as zf:
    for name, b64 in items:
        zf.writestr(name, base64.b64decode(b64))
`;
  const payload = Object.entries(entries).map(([name, val]) => [
    name,
    (typeof val === "string" ? Buffer.from(val, "utf8") : val).toString("base64"),
  ]);
  const res = spawnSync("python3", ["-I", "-c", py, outPath], {
    input: JSON.stringify(payload),
    encoding: "utf8",
  });
  if (res.status !== 0) {
    throw new Error(`Failed to create zip fixture: ${res.stderr || res.stdout}`);
  }
}

async function runEpubPy(epubPath: string, mode: "meta" | "chapter", chapterIndex?: number) {
  const { EPUB_PY } = await epubMod();
  const args = ["-I", "-c", EPUB_PY, epubPath, mode];
  if (chapterIndex !== undefined) args.push(String(chapterIndex));
  return spawnSync("python3", args, { encoding: "utf8", timeout: 15000 });
}

const CONTAINER_XML = (opfPath = "OEBPS/content.opf") => `<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="${opfPath}" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>`;

async function loadDocClass(overrides: {
  props?: Record<string, unknown>;
  exec?: (cmd: string, args: string[], opts?: any) => Promise<any>;
  readTextFile?: (p: string, opts?: any) => Promise<string | null>;
  writeTextFile?: (p: string, t: string, e: string | null) => Promise<unknown>;
  hc?: (args: string[]) => Promise<any>;
  agents?: () => any[];
  terminals?: () => any[];
  run?: (cmd: string, args: unknown) => unknown;
  storage?: Map<string, string>;
  shared?: Record<string, unknown>;
  ui?: Record<string, unknown>;
} = {}) {
  const doc = await docMod();
  const epub = await epubMod();
  const source = inlineTokens(await readFile(new URL("../../defaults/mods/astrolabe-doc/main.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "")
    .replace(/export default class (\w+)/, "class $1");
  const store = overrides.storage ?? new Map<string, string>();
  const localStorage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => { store.set(k, v); },
    removeItem: (k: string) => { store.delete(k); },
  };
  const herdr = {
    props: () => overrides.props ?? {},
    home: () => "/h",
    appHome: () => "/app",
    readTextFile: overrides.readTextFile ?? (async () => null),
    writeTextFile: overrides.writeTextFile ?? (async () => null),
    watchFolder: () => new Promise(() => {}),
    exec: overrides.exec ?? (async () => ({ code: 0, stdout: "", stderr: "" })),
    execStoppable: (cmd: string, args: string[], opts?: any) => Object.assign((overrides.exec ?? (async () => ({ code: 0, stdout: "", stderr: "" })))(cmd, args, opts), { cancel() {} }),
    hc: overrides.hc ?? (async () => ({ code: 0, stdout: "", stderr: "" })),
    agents: overrides.agents ?? (() => []),
    terminals: overrides.terminals ?? (() => []),
    theme: () => ({ surface: "#1f2020", foreground: "#eee", accent: "#dbbb6f", dim: "#888", border: "#444" }),
    settings: () => ({}),
    checking: () => true,
    run: overrides.run ?? (() => {}),
    mermaidSvg: async () => "",
    shared: (key: string) => overrides.shared?.[key] ?? null,
    setShared: (key: string, value: unknown) => { if (overrides.shared) overrides.shared[key] = value; },
  };
  const ui = {
    View: class {},
    div: () => ({}),
    svg: () => ({}),
    icon: () => ({}),
    spot: (el: any) => el,
    v_flex: () => ({}),
    h_flex: () => ({}),
    Editor: {},
    TextView: {},
    Input: {},
    Popover: {},
    ScrollHandle: { new: () => ({ scroll_to_item() {} }) },
    EditorState: {
      new: (o: { value: string }) => {
        let v = o.value;
        const listeners: Record<string, (e: unknown, cx: unknown) => void> = {};
        return {
          on: (k: string, f: (e: unknown, cx: unknown) => void) => { listeners[k] = f; },
          value: () => v,
          set_value: (n: string) => { v = n; },
          release() {},
          type(n: string, cx: unknown) { v = n; listeners.change?.({}, cx); },
        };
      },
    },
    InputState: {
      new: () => {
        let v = "";
        return { on() {}, value: () => v, set_value: (n: string) => { v = n; } };
      },
    },
  };
  const plan = await import(new URL("../../defaults/mods/astrolabe-doc/plan.js", import.meta.url).href);
  const fold = await import(new URL("../../defaults/mods/astrolabe-doc/fold.js", import.meta.url).href);
  const picks = await import(new URL("../../defaults/mods/astrolabe-doc/picks.js", import.meta.url).href);
  const env = { OtherTabs: class { look() {} }, Find: class { hear() { return false; } changed() {} area(el: any) { return el; } mark(view: any) { return view; } }, Picker: class { start() {} focus() {} }, ...ui, ...overrides.ui, ...herdr, ...doc, ...epub, ...fold, ...picks, cut: plan.cut, localStorage };
  const Doc = new Function(...Object.keys(env), `${source}; return Doc;`)(...Object.values(env));
  const view = new Doc();
  const pending: Promise<unknown>[] = [];
  const cx = {
    spawn: (fn: (c: any) => Promise<unknown>) => { pending.push(fn(cx)); },
    notify: () => {},
    timer: { every: () => {} },
    write_to_clipboard: () => {},
  };
  const settle = async () => {
    while (pending.length) await pending.shift();
  };
  return { view, cx, settle, store };
}

// A Doc pane on `text`, tied to an agent that takes messages. `disk.text` is the file; `reload`
// reads it again.
async function docOn(text: string, exec?: (cmd: string, args: string[], opts?: any) => Promise<any>, files: Record<string, string> = {}, shared: Record<string, unknown> = {}) {
  // An element that takes any call; `click` runs the last on_click under it.
  const el = (): any => {
    let click: any = null; const kids: any[] = [];
    const p: any = new Proxy({}, { get: (_, k) => k === "find" ? () => click ?? kids.map((c) => c?.find?.()).find(Boolean)
      : k === "words" ? () => kids.map((c) => typeof c === "string" ? c : c?.words?.() ?? "").join("")
      : (...a: any[]) => { if (k === "child") kids.push(a[0]); if (k === "on_click") click = a[0]; return p; } });
    return p;
  };
  const sent: string[][] = [], disk = { text };
  const d = await loadDocClass({
    shared, props: { file: "/r/a.md", agent: "t1" }, readTextFile: async (f: string) => f.startsWith("/app/") ? files[f] ?? null : disk.text, ui: { div: el, h_flex: el, v_flex: el },
    writeTextFile: async (f: string, next: string, was?: string | null) => { if (f.startsWith("/app/") && (files[f] ?? null) !== was) throw new Error("changed"); files[f] = next; return null; },
    ...(exec ? { exec } : {}), hc: async (args) => { sent.push(args); return { code: 0, stdout: "", stderr: "" }; }, agents: () => [{ address: "t1", name: "Pi", status: "idle" }],
  });
  d.view.init({}, d.cx); await d.settle();
  const pick = (words: string) => { const start = d.view.view.indexOf(words); d.view.selected({ text: words, range: { start, end: start + words.length } }, d.cx); d.view.selected(null, d.cx); };
  const reload = async (next: string) => { disk.text = next; d.view.load(d.cx); await d.settle(); };
  return { ...d, sent, disk, pick, reload };
}

// A press's cx, dead after `over()` as the app's is once the press has been handled.
function pressCx(cx: any) {
  let over = false;
  return { cx: new Proxy(cx, { get: (c: any, k) => { if (over) throw new Error("stale cx"); return c[k]; } }), over: () => { over = true; } };
}

test("a tab opened or closed while an edit is being saved still opens or closes", async () => {
  const { view, cx, settle } = await docOn("one");
  const edit = (text: string) => { view.setMode("Edit", cx); view.editor.type(text, cx); expect(view.dirty).toBe(true); };
  edit("one two"); const open = pressCx(cx); view.open("/r/b.md", open.cx, "new"); open.over(); await settle();
  expect([view.file, view.tabs, view.text]).toEqual(["/r/b.md", ["/r/a.md", "/r/b.md"], expect.any(String)]);
  edit("one three"); const close = pressCx(cx); view.closeTab(1, close.cx); close.over(); await settle();
  expect([view.file, view.tabs]).toEqual(["/r/a.md", ["/r/a.md"]]);
});

test("a highlight outlives a press outside the text, until another, a send or its ✕", async () => {
  const { view, cx, settle, sent, pick } = await docOn("one two three");
  pick("two"); // the pane hears null right after, as when the comment box or Copy is pressed
  expect(view.selection).toEqual({ text: "two", range: { start: 4, end: 7 } });
  expect(view.copySource()).toEqual({ markdown: "two", part: true });
  const label = view.footLabel({}, "Comment to Pi");
  expect(label.words()).toBe("Comment to Pi · on “two”");
  label.find()(null, cx);
  expect(view.selection).toBeNull();
  expect(view.footLabel({}, "Comment to Pi").words()).toBe("Comment to Pi");
  // Another takes its place, and the comment quotes that one, then lets it go.
  pick("two"); pick("three");
  view.comment.set_value("why?"); view.send(cx); await settle();
  expect(sent[0]?.at(-1)).toContain("> three\n\nwhy?");
  expect(view.selection).toBeNull();
  // One picked while a comment is on its way isn't part of it: it stays.
  pick("one"); view.comment.set_value("and?"); view.send(cx); pick("two"); await settle();
  expect([sent.length, view.selection?.text]).toEqual([2, "two"]);
  // One with no range can't be drawn or followed: it ends with the text's own selection.
  view.selected({ text: "two" }, cx); expect(view.selection?.text).toBe("two");
  view.selected(null, cx); expect(view.selection).toBeNull();
  // A review holds the words itself, so there the text's own selection still ends.
  const held: unknown[] = [];
  view.review = { holds: () => true, selected: (s: unknown) => held.push(s) };
  pick("one");
  expect([view.selection, held.length]).toEqual([null, 2]);
});

test("zoom levels fold Read alone, open a paragraph from its link, and keep the file, copies and quotes whole", async () => {
  const text = "# T\n\nOne is first. Two is next.\n\n## S\n\nThree here. Four here. Five here.\n";
  const { view, cx, settle, sent, reload } = await docOn(text);
  expect([view.level, view.view]).toEqual([1, text]);
  view.zoom(3, cx);
  expect(withoutJoiners(view.view)).toBe("# T\n\nOne is first. [+1](<astrolabe-fold:0>)\n\n## S\n\nThree here. [+2](<astrolabe-fold:1>)");
  expect(view.heads.map((h: any) => view.view.slice(h.offset).split("\n")[0])).toEqual(["# T", "## S"]);
  // The file's text is untouched: a whole copy is the whole doc.
  expect([view.text, view.copySource()]).toEqual([text, { markdown: text, part: false }]);
  // A link opens its paragraph; a change elsewhere in the file leaves it open; the link closes it.
  view.followLink("astrolabe-fold:1", cx);
  expect(withoutJoiners(view.view)).toEndWith("Three here. Four here. Five here. [close](<astrolabe-fold:1>)");
  await reload(text.replace("One is", "Zero is"));
  expect(withoutJoiners(view.view)).toEndWith("Five here. [close](<astrolabe-fold:1>)");
  view.followLink("astrolabe-fold:1", cx); view.followLink("astrolabe-fold:99", cx);
  expect(withoutJoiners(view.view)).toEndWith("Three here. [+2](<astrolabe-fold:1>)");
  // Words picked across a cut are quoted and copied without its label.
  view.selected({ text: "first. \u2060+1\u2060\nS", range: { start: view.view.indexOf("first."), end: view.view.indexOf("S") + 1 } }, cx);
  expect(view.selection.text).toBe("first.\nS");
  expect(view.copySource()).toEqual({ markdown: "first.\n\n## S", part: true });
  view.comment.set_value("why?"); view.send(cx); await settle();
  expect(sent[0]?.at(-1)).toContain("> first.\n> S\n\nwhy?");
  view.selected({ text: "\u2060+1\u2060", range: { start: 0, end: 1 } }, cx);
  expect(view.selection).toBeNull();
  // Split and Edit show every word; back in Read the level is still on, and holds for the next doc.
  view.splitRoom = true; view.setMode("Split", cx); expect(view.view).toBe(view.text);
  view.setMode("Read", cx); expect(view.view).toContain("astrolabe-fold:");
  view.open("/r/b.md", cx); await settle();
  expect([view.level, view.view.includes("astrolabe-fold:")]).toEqual([3, true]);
  // A plan opens at Full: it can be approved from the row under it. A later change to it keeps the level.
  const kept = view.text; view.text = null; view.adopt("---\nstatus: proposed\n---\n# Plan\n\nOne. Two.", cx);
  expect([view.level, view.folded]).toEqual([1, null]);
  view.text = null; view.adopt(kept, cx); view.zoom(3, cx);
  // The paragraph at the top of the view stays there; at the doc's start nothing moves.
  view.top = { offset: view.view.indexOf("Three"), at_top: false, at_end: false };
  view.zoom(1, cx);
  expect([view.view, view.jump.align, view.jump.offset]).toEqual([view.text, "top", view.text.indexOf("Three")]);
  // A reload with a paragraph more above it holds that place, twice in a row; at the doc's start it doesn't.
  for (const more of ["New.", "Newer."]) {
    view.adopt(view.text.replace("Three", `${more}\n\nThree`), cx);
    expect([view.jump.align, view.jump.offset]).toEqual(["hold", view.view.indexOf("Three")]);
  }
  view.jump = null; view.top = { offset: 0, at_top: true, at_end: false }; view.adopt(kept, cx);
  expect(view.jump).toBeNull();
  view.zoom(4, cx);
  expect(view.jump).toBeNull();
  // Keys 1 to 4 pick a level; a chord or another key is left for others.
  const press = (key: string, modifiers = {}) => { let took = false; view.key({ key, modifiers }, { ...cx, stop_propagation() { took = true; } }); return [view.level, took]; };
  expect([press("2"), press("5"), press("1", { platform: true }), press("3")]).toEqual([[2, true], [2, false], [2, false], [3, true]]);
  // Fingers together show less, apart show more, one level a step; past the ends nothing happens.
  const pinch = (...deltas: number[]) => { deltas.forEach((delta, i) => view.pinch({ delta, touch_phase: i ? "moved" : "started" }, cx)); return view.level; };
  expect([pinch(-0.1, -0.1), pinch(-0.1, -0.1), pinch(-0.2, -0.1), pinch(-0.3), pinch(0.3, 0.3, 0.3, 0.3)]).toEqual([3, 3, 4, 4, 1]);
  // A review item is answered as raised: never folded.
  view.review = { holds: () => true };
  expect(view.folds()).toBe(false);
});

test("Claude's picks are asked for once, only on a press, and a failed ask keeps the first sentences", async () => {
  const asks: any[] = []; let reply: any = { code: 1, stdout: "", stderr: "Not logged in" };
  const text = "# T\n\nOne is first. Two is the point.\n";
  const { view, cx, settle, reload } = await docOn(text, async (cmd, args, opts) => { if (cmd === "claude") asks.push(opts); return cmd === "claude" ? reply : { code: 1, stdout: "", stderr: "" }; });
  view.zoom(3, cx); await settle();
  expect([asks.length, view.view.includes("One is first.")]).toEqual([0, true]);
  view.choose(true, cx); view.choose(true, cx); await settle();
  const picks = view.picksFor.of(view.docKey());
  expect([asks.length, view.claude, view.choosing.size, picks.state, picks.error]).toEqual([1, false, 0, "failed", { says: "Claude didn't pick.", details: "Not logged in" }]);
  reply = { code: 0, stdout: "1*: 2 1 | the point", stderr: "" };
  // The press's own cx is dead once its event is over, as in the app: only the task's may be used after.
  const event = pressCx(cx); view.choose(true, event.cx); event.over(); await settle();
  expect(asks[1].stdin).toContain("2) Two is the point.");
  expect([withoutJoiners(view.view), view.status, view.uncovered]).toEqual(["# T\n\nTwo is **the point**. [+1](<astrolabe-fold:0>)", null, false]);
  // The words are the doc's: a quote and a copy leave our bold out.
  view.selected({ text: "Two is \u2060the point\u2060.", range: { start: view.view.indexOf("Two"), end: view.view.indexOf(" [") } }, cx);
  expect([view.selection.text, view.copySource().markdown]).toEqual(["Two is the point.", "Two is the point."]);
  // Back and forth asks nothing again; a changed paragraph falls back and offers to pick again.
  view.choose(false, cx); expect(view.view).toContain("One is first.");
  view.choose(true, cx); expect(asks.length).toBe(2);
  await reload(text.replace("One is", "Zero is"));
  expect([view.view.includes("Zero is first."), view.uncovered]).toEqual([true, true]);
  view.choose(true, cx, true); await settle();
  expect([asks.length, view.uncovered]).toEqual([3, false]);
  // First ones pressed while Claude reads stays when the answer lands.
  view.choose(true, cx, true); view.choose(false, cx); await settle();
  expect([asks.length, view.claude, view.using, view.view.includes("Zero is first.")]).toEqual([4, false, null, true]);
});

test("Claude's picks are still there after a restart, without asking again", async () => {
  const text = "# T\n\nOne is first. Two is the point.\n\nMore here. The rest.\n", files: Record<string, string> = {}; let asks = 0;
  const exec = async (cmd: string) => cmd === "claude" ? (asks++, { code: 0, stdout: "1*: 2 1\n2: 2 1", stderr: "" }) : { code: 1, stdout: "", stderr: "" };
  const before = await docOn(text, exec, files);
  before.view.zoom(3, before.cx); before.view.choose(true, before.cx); await before.settle();
  const after = await docOn(text, exec, files); // its own module, so nothing in memory
  after.view.zoom(3, after.cx);
  expect(after.view.view).toContain("One is first."); // first sentences until asked for
  // An agent is in the middle of a rewrite: that paragraph waits, and has its pick again once the words are back.
  await after.reload(text.replace("More here.", "More now."));
  after.view.choose(true, after.cx); await after.settle();
  expect([asks, after.view.view.includes("Two is the point."), after.view.uncovered]).toEqual([1, true, true]);
  await after.reload(text);
  expect([asks, after.view.view.includes("The rest."), after.view.uncovered]).toEqual([1, true, false]);
  // Pick again asks, and a file that can't be read or fits nothing does too.
  after.view.choose(true, after.cx, true); await after.settle(); expect(asks).toBe(2);
  files["/app/astrolabe/doc-picks.json"] = "{";
  const other = await docOn(text, exec, files);
  other.view.zoom(3, other.cx); other.view.choose(true, other.cx); await other.settle();
  expect([asks, other.view.claude, files["/app/astrolabe/doc-picks.json"].length > 20]).toEqual([3, true, true]);
  // Saved picks that fit nothing in the doc now are not used.
  const rewritten = await docOn("# T\n\nAll new. Every word.\n\nNothing old. None.\n", exec, files);
  rewritten.view.zoom(3, rewritten.cx); rewritten.view.choose(true, rewritten.cx); await rewritten.settle();
  expect([asks, rewritten.view.view.includes("Every word.")]).toEqual([4, true]);
  // Another pane saves its doc between this one's read and write: both are kept.
  const file = "/app/astrolabe/doc-picks.json", theirs = { key: "their doc", rows: [["a.b", 0, [], 1]] };
  let raced = false, held = files[file];
  Object.defineProperty(files, file, { enumerable: true, set: (v) => { held = v; }, get: () => { const now = held; if (!raced) { raced = true; held = JSON.stringify({ v: 1, docs: [theirs] }); } return now; } });
  rewritten.view.choose(true, rewritten.cx, true); await rewritten.settle();
  const docs = JSON.parse(held).docs;
  expect([asks, raced, docs.length, docs[0]]).toEqual([5, true, 2, theirs]);
});

test("the model picked in the menu reads the next doc asked about, and the picks say whose they are", async () => {
  const text = "# T\n\nOne is first. Two is the point.\n", files: Record<string, string> = {}, shared: Record<string, unknown> = {}, asked: string[] = [];
  const exec = async (cmd: string, args: string[]) => { if (cmd === "claude") asked.push(args[args.indexOf("--model") + 1]); return { code: 0, stdout: "1: 2 1", stderr: "" }; };
  const { view, cx, settle } = await docOn(text, exec, files, shared);
  view.zoom(3, cx); view.choose(true, cx); await settle();
  shared["astrolabe.doc.picks.model"] = "opus";
  view.preview(view.previewed, cx);
  expect([asked, view.using.by]).toEqual([["sonnet"], "sonnet"]); // the picks shown stay until asked again
  view.choose(true, cx, true); await settle();
  expect([asked, view.using.by]).toEqual([["sonnet", "opus"], "opus"]);
  const after = await docOn(text, exec, files, shared);
  after.view.zoom(3, after.cx); after.view.choose(true, after.cx); await after.settle();
  expect([asked.length, after.view.using.by]).toEqual([2, "opus"]);
});

test("a message that didn't go keeps its words, says why, and Try again sends what the box says now", async () => {
  const { view, cx, settle, sent } = await docOn("Some text.");
  view.comment.set_value("one");
  const agent = view.sends.spec.run;
  // The agent moved on between the press and the send.
  view.sends.spec.run = async () => { throw Object.assign(new Error("x"), { says: "Pi changed since you clicked.", details: "" }); };
  view.send(cx); await settle();
  expect([view.sends.state, view.sends.error.says, view.comment.value(), sent.length]).toEqual(["failed", "Pi changed since you clicked.", "one", 0]);
  view.sends.spec.run = agent;
  view.comment.set_value("two");
  view.sends.retry(cx); await settle();
  expect([view.sends.state, view.comment.value(), sent.length, sent[0].at(-1).endsWith("two")]).toEqual(["done", "", 1, true]);
  // Another doc is shown: what the button said about this one goes.
  view.open("/r/b.md", cx); await settle();
  expect(view.sends.state).toBe("ready");
});

test("a send that fails after another doc is shown stays with its own doc, and Try again can't act on the new one", async () => {
  const { view, cx, sent } = await docOn("Some text.");
  const a = view.file;
  let fail!: () => void;
  const held = new Promise<void>((_ok, no) => { fail = () => no(Object.assign(new Error("x"), { says: "Not sent.", details: "" })); });
  view.approves.spec.run = async (go: any) => { go.commit(); await held; };
  view.approve(cx);
  await Promise.resolve();
  view.open("/r/b.md", cx);
  // One message at a time, whichever doc it is about.
  view.comment.set_value("for b");
  view.send(cx);
  expect([view.sends.state, view.approves.state, view.sending.busy()]).toEqual(["ready", "ready", true]);
  fail();
  for (let i = 0; i < 20; i++) await Promise.resolve();
  expect([view.sends.state, view.approves.state, view.sending.state, sent.length]).toEqual(["ready", "ready", "failed", 0]);
  view.open(a, cx);
  expect(view.approves.state).toBe("failed");
  // Starting the other button takes down what this one said.
  view.send(cx);
  expect(view.approves.state).toBe("ready");
});

const withoutJoiners = (s: string) => s.replaceAll("\u2060", "");

test("a highlight stays on its words when the text changes elsewhere, and never points at others", async () => {
  const { view, cx, settle, pick, reload } = await docOn("a test and a test.");
  const at = () => view.selection && [view.selection.text, view.view.slice(view.selection.range.start, view.selection.range.end), view.selection.range.start];
  const second = () => { view.selected({ text: "test", range: { start: 13, end: 17 } }, cx); view.selected(null, cx); };
  second(); await reload("a test and a test. More."); expect(at()).toEqual(["test", "test", 13]);
  await reload("Now a test and a test. More."); expect(at()).toEqual(["test", "test", 17]);
  // The highlighted one is gone: it doesn't jump to the other. Nobody was writing, so nothing is said.
  await reload("Now a test and a cat. More."); expect([view.selection, view.status]).toEqual([null, null]);
  // A word that grew, at either end, isn't the same word; a comment being written says so.
  for (const [from, to, words] of [["we can do", "we cannot do", "can"], ["a test", "a pretest", "test"], ["one two", "one", "two"]]) {
    await reload(from); view.status = null; view.comment.set_value(""); pick(words); view.comment.set_value("why?");
    await reload(to); expect([to, view.selection, view.status?.text]).toEqual([to, null, "The doc changed around the highlight, so the comment no longer quotes it."]);
  }
  // A failure already on the status line isn't written over.
  await reload("one two"); pick("two"); view.status = { level: "error", text: "Not saved" };
  await reload("one"); expect(view.status.text).toBe("Not saved");
  // Text drawn again as it was keeps it, a repeated word included.
  view.status = null; await reload("a test and a test."); second(); view.preview("a test and a test.", cx); expect(at()).toEqual(["test", "test", 13]);
  // Another view or another tab starts with none, though the same words are there.
  view.setMode("Edit", cx); expect(view.selection).toBeNull();
  view.setMode("Read", cx); second(); view.open("/r/b.md", cx); await settle();
  expect([view.file, view.selection]).toEqual(["/r/b.md", null]);
});

test("Split stays for the next doc, until another view is picked", async () => {
  const { view, cx, settle } = await docOn("# One\n\ntext");
  view.splitRoom = true; view.setMode("Split", cx);
  const first = view.editor;
  view.open("/r/b.md", cx); await settle();
  expect([view.file, view.mode, view.editor !== null, view.editor !== first, view.editor.value() === view.text, view.dirty]).toEqual(["/r/b.md", "Split", true, true, true, false]);
  view.setMode("Read", cx); view.open("/r/c.md", cx); await settle();
  expect(view.mode).toBe("Read");
  // Edit is for one doc.
  view.setMode("Edit", cx); view.open("/r/b.md", cx); await settle();
  expect(view.mode).toBe("Read");
  // Too narrow for two columns: Read, until there is room.
  view.setMode("Split", cx); view.splitRoom = false; view.open("/r/c.md", cx); await settle();
  expect(view.mode).toBe("Read");
  view.resized(1400, cx);
  expect([view.mode, view.dirty]).toEqual(["Split", false]);
});

test("a highlight in Split outlives typing elsewhere, a change on disk under an edit, and a drawing", async () => {
  const { view, cx, pick, reload } = await docOn("one two three");
  view.splitRoom = true; view.setMode("Split", cx);
  view.editor.type("one two three four", cx); pick("two");
  view.editor.type("zero one two three four", cx);
  expect([view.dirty, view.selection.range]).toEqual([true, { start: 9, end: 12 }]);
  await reload("something else");
  expect([view.text, view.view, view.selection?.range, view.status]).toEqual(["something else", "zero one two three four", { start: 9, end: 12 }, null]);
  // A drawn diagram puts an image, whose address can hold the same words, where its text was.
  const d = await docOn("the path here\n\n```mermaid\ngraph TD\n```\n");
  d.pick("path");
  d.view.draws(d.view.view.replace(/```mermaid[^`]*```/, "![](data:image/svg+xml,path)"));
  expect(d.view.selection).toEqual({ text: "path", range: { start: 4, end: 8 } });
});

// The outline, pressed as in the pane: every row's click, in order.
async function outlinePane(text: string) {
  const rows: any[] = [];
  const el = (): any => {
    let id = ""; const p: any = new Proxy({}, { get: (_, k) => (...a: any[]) => {
      if (k === "id") id = a[0];
      if (k === "on_click" && id.startsWith("doc-h-")) rows.push(() => a[0](null, d.cx));
      return p;
    } });
    return p;
  };
  const d = await loadDocClass({ props: { file: "/r/a.md" }, readTextFile: async () => text, ui: { div: el } });
  d.view.init({}, d.cx); await d.settle();
  const press = (i: number) => { rows.length = 0; d.view.outlineRows({}); rows[i](); };
  const landed = () => d.view.view.slice(d.view.jump.offset).split("\n")[0];
  return { ...d, press, landed };
}
const LONG_DOC = "---\nstatus: draft\n---\n# Top ==now==\n\nSee [[other note]] 😀.\n\n## Same\n\none\n\n```sh\n# not a heading\n```\n\n## Same\n\ntwo\n\n## End [[x]]\n";

test("a press on an outline row scrolls Read to that heading, each time", async () => {
  const { view, press, landed } = await outlinePane(LONG_DOC);
  expect(view.heads.length).toBe(4);
  view.railOver = true; view.outlineOpen = true;
  press(2);
  expect(landed()).toBe("## Same");
  expect(view.jump.offset).toBe(view.view.lastIndexOf("## Same"));
  expect([view.jump.align, view.railOver, view.outlineOpen]).toEqual(["top", false, false]);
  const first = view.jump.request;
  press(2); // scrolled away and pressed again: a new request, or the view would leave it alone
  expect(view.jump.request).toBe(first + 1);
  press(3);
  expect(landed()).toStartWith("## End");
});

test("an outline press moves the editor in Edit, both sides in Split, and doesn't outlive the doc or view", async () => {
  const { view, cx, press: row, landed } = await outlinePane(LONG_DOC);
  const at: number[] = [], later: (() => void)[] = [];
  const press = (i: number) => { row(i); later.splice(0).forEach((f) => f()); };
  (cx.timer as any).after = (_ms: number, f: () => void) => { later.push(f); };
  view.setMode("Edit", cx);
  view.editor.set_selected_range = (r: any) => { expect(r.end).toBe(r.start); at.push(r.start); };
  press(2);
  // From the end of the text, so the heading comes to rest at the top of the editor.
  expect([at, view.jump]).toEqual([[LONG_DOC.length, LONG_DOC.lastIndexOf("## Same")], null]);
  row(1); view.editor.type(`${LONG_DOC}!`, cx); later.splice(0).forEach((f) => f());
  expect(at.at(-1)).toBe(LONG_DOC.length); // typing since keeps its own caret
  view.editor.type(LONG_DOC, cx);
  // Edit redraws the outline only on a save: a heading typed above since doesn't throw it off.
  const typed = LONG_DOC.replace("# Top", "# New\n\n# Top");
  view.editor.type(typed, cx); press(2);
  expect(at.at(-1)).toBe(typed.lastIndexOf("## Same"));
  press(0); // a highlight is written ==so== here and drawn as <mark>so</mark>
  expect(at.at(-1)).toBe(typed.indexOf("# Top"));
  view.splitRoom = true; view.setMode("Split", cx);
  press(4);
  expect([at.at(-1), landed().slice(0, 6)]).toEqual([typed.indexOf("## End"), "## End"]);
  view.setMode("Read", cx);
  expect(view.jump).toBeNull();
  view.text = view.previewed; press(0);
  expect(view.drawsText()).toBe(true);
  view.picking = true; // the list covers the doc: the jump must not run again when it's back
  try { view.render(cx); } catch { /* the stand-in elements draw no list */ }
  expect(view.jump).toBeNull();
  view.picking = false; press(0); view.show("/r/b.md", cx);
  expect(view.jump).toBeNull();
});

test("the outline reads headings as drawn, and a long run of spaces doesn't stall it", async () => {
  const { outline } = await docMod();
  const read = (s: string) => outline(s).map((h: any) => [h.level, h.text]);
  expect(read("# A ==b== #\n## C## \n# #\n#\n#no\n### `a == b` <mark>c</mark>")).toEqual([[1, "A b"], [2, "C"], [3, "a == b c"]]);
  // Only a pair outside code is a highlight, and Windows line ends don't hide a heading.
  expect(read("# The `==` operator\n# `===` vs `!==`\n# abc== and x==y\n# `<mark>`")).toEqual([[1, "The == operator"], [1, "=== vs !=="], [1, "abc== and x==y"], [1, "<mark>"]]);
  expect(read("# One\r\n\r\n## Two ##\r\n")).toEqual([[1, "One"], [2, "Two"]]);
  const start = performance.now();
  outline(`# a${" ".repeat(20000)}b`); outline(`# ${" #".repeat(10000)}b`);
  expect(performance.now() - start).toBeLessThan(200);
});

test("an outline press on a review item leaves Changes for the heading, and finds it in Source", async () => {
  const { view, press, landed } = await outlinePane(LONG_DOC);
  view.review = { holds: () => true, showing: true };
  press(1);
  expect([view.review.showing, landed()]).toEqual([false, "## Same"]);
  const { sourceText } = await import(new URL("../../defaults/mods/astrolabe-doc/plan.js", import.meta.url).href);
  view.mode = "Source"; view.view = sourceText(LONG_DOC);
  press(2);
  expect(view.jump.offset).toBe(view.view.lastIndexOf("## Same"));
});

describe("EPUB extractor: EPUB3 nav, EPUB2 NCX, spine fallbacks, and XHTML-to-Markdown", () => {
  test("parses EPUB3 <nav epub:type='toc'> metadata and converts rich XHTML to sanitized GFM", async () => {
    const dir = makeTmpDir();
    const epubPath = join(dir, "epub3.epub");
    const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Test\u202E Book\nTitle</dc:title>
    <dc:creator><span>Ada</span> Lovelace</dc:creator>
    <dc:creator>Grace Hopper</dc:creator>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>`;
    const nav = `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li><a href="text/ch1.xhtml">Opening\u200B Chapter</a></li>
      <li><a href="text/ch2.xhtml#sec-2">Second Chapter</a></li>
    </ol>
  </nav>
</body>
</html>`;
    const ch1 = `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<head><title>Head Title</title><style>body { color: red; }</style></head>
<body>
  <script>alert("xss")</script>
  <svg><text>svg-drop</text></svg>
  <iframe src="https://evil.invalid/frame"></iframe>
  <object data="https://evil.invalid/obj"></object>
  <embed src="https://evil.invalid/emb"/>
  <h1 id="top">Welcome</h1>
  <p>Hello <strong>bold</strong>, <em>italic</em>, <del>old</del>, and <code>x &lt; y</code>.</p>
  <img src="https://evil.invalid/tracker.png" alt="tracker"/>
  <img src="data:image/png;base64,AAAA" alt="data-img">
  <blockquote><p><em>Quoted emphasis</em></p><p>Second quote paragraph</p></blockquote>
  <ul>
    <li>One<ul><li>Nested bullet</li></ul></li>
    <li>Two</li>
  </ul>
  <ol><li>First</li><li>Second</li></ol>
  <table>
    <thead><tr><th>Col A</th><th>Col B</th></tr></thead>
    <tbody><tr><td>val | 1</td><td>val 2</td></tr></tbody>
  </table>
  <pre class="language-js"><code>const ok = true;</code></pre>
  <hr/>
  <p>See <a href="ch2.xhtml#sec-2">next section</a>, <a href="#top">top</a>, <a href="https://example.com/a(b)?c=1">web</a>, and <a href="javascript:alert(1)">bad</a>.</p>
</body>
</html>`;
    const ch2 = `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><body><h2 id="sec-2">Section Two</h2><p>Body two.</p></body></html>`;

    buildZip(epubPath, {
      mimetype: "application/epub+zip",
      "META-INF/container.xml": CONTAINER_XML(),
      "OEBPS/content.opf": opf,
      "OEBPS/nav.xhtml": nav,
      "OEBPS/text/ch1.xhtml": ch1,
      "OEBPS/text/ch2.xhtml": ch2,
    });

    const metaRes = await runEpubPy(epubPath, "meta");
    expect(metaRes.status).toBe(0);
    const meta = JSON.parse(metaRes.stdout);
    expect(meta.title).toBe("Test Book Title");
    expect(meta.creator).toBe("Ada Lovelace, Grace Hopper");
    expect(meta.chapters.map((c: any) => c.title)).toEqual(["Opening Chapter", "Second Chapter"]);

    const ch1Res = await runEpubPy(epubPath, "chapter", 0);
    expect(ch1Res.status).toBe(0);
    const parsed = JSON.parse(ch1Res.stdout);
    const md: string = parsed.markdown;
    expect(parsed.title).toBe("Opening Chapter");
    expect(parsed.anchors).toEqual([{ id: "top", text: "Welcome", level: 1 }]);
    expect(md).toContain("# Welcome");
    expect(md).toContain("Hello **bold**, *italic*, ~~old~~, and `x < y`.");
    expect(md).toContain("> *Quoted emphasis*");
    expect(md).toContain("> Second quote paragraph");
    expect(md).toContain("- One\n  - Nested bullet\n- Two");
    expect(md).toContain("1. First\n2. Second");
    expect(md).toContain("| Col A | Col B |\n| --- | --- |\n| val \\| 1 | val 2 |");
    expect(md).toContain("```js\nconst ok = true;\n```");
    expect(md).toContain("\n---\n");
    expect(md).toContain("[next section](epub-chapter:1#sec-2)");
    expect(md).toContain("[top](epub-chapter:0#top)");
    expect(md).toContain("[web](https://example.com/a%28b%29?c=1)");
    expect(md).not.toContain("javascript:");
    for (const banned of ["alert(", "color: red", "svg-drop", "evil.invalid", "<img", "data:image", "<script", "<style", "<iframe", "<object", "<embed"]) {
      expect(md).not.toContain(banned);
    }
  });

  test("parses EPUB2 NCX <navMap> titles", async () => {
    const dir = makeTmpDir();
    const epubPath = join(dir, "epub2.epub");
    const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package version="2.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>NCX Novel</dc:title>
    <dc:creator>Author Two</dc:creator>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="c1"/>
    <itemref idref="c2"/>
  </spine>
</package>`;
    const ncx = `<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="n1" playOrder="1">
      <navLabel><text>Prologue</text></navLabel>
      <content src="c1.xhtml"/>
    </navPoint>
    <navPoint id="n2" playOrder="2">
      <navLabel><text>Part One</text></navLabel>
      <content src="c2.xhtml#start"/>
    </navPoint>
  </navMap>
</ncx>`;
    buildZip(epubPath, {
      mimetype: "application/epub+zip",
      "META-INF/container.xml": CONTAINER_XML(),
      "OEBPS/content.opf": opf,
      "OEBPS/toc.ncx": ncx,
      "OEBPS/c1.xhtml": "<html><body><p>Once upon a time.</p></body></html>",
      "OEBPS/c2.xhtml": "<html><body><p>Chapter body.</p></body></html>",
    });

    const res = await runEpubPy(epubPath, "meta");
    expect(res.status).toBe(0);
    const meta = JSON.parse(res.stdout);
    expect(meta.title).toBe("NCX Novel");
    expect(meta.creator).toBe("Author Two");
    expect(meta.chapters.map((c: any) => c.title)).toEqual(["Prologue", "Part One"]);
  });

  test("falls back to spine heading, HTML title, and filename stem when no TOC exists", async () => {
    const dir = makeTmpDir();
    const epubPath = join(dir, "fallback.epub");
    const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>No TOC</dc:title></metadata>
  <manifest>
    <item id="s1" href="a.xhtml" media-type="application/xhtml+xml"/>
    <item id="s2" href="b.xhtml" media-type="application/xhtml+xml"/>
    <item id="s3" href="appendix_one.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="s1"/>
    <itemref idref="s2"/>
    <itemref idref="s3"/>
  </spine>
</package>`;
    buildZip(epubPath, {
      "META-INF/container.xml": CONTAINER_XML(),
      "OEBPS/content.opf": opf,
      "OEBPS/a.xhtml": "<html><body><h1>Heading Title</h1><p>Text</p></body></html>",
      "OEBPS/b.xhtml": "<html><head><title>Document Title</title></head><body><p>Text</p></body></html>",
      "OEBPS/appendix_one.xhtml": "<html><body><p>Plain text only.</p></body></html>",
    });

    const res = await runEpubPy(epubPath, "meta");
    expect(res.status).toBe(0);
    const meta = JSON.parse(res.stdout);
    expect(meta.chapters.map((c: any) => c.title)).toEqual(["Heading Title", "Document Title", "appendix one"]);
  });
});

describe("EPUB extractor: security rejections", () => {
  test("rejects '..' traversal and absolute member names", async () => {
    const dir = makeTmpDir();
    const trav = join(dir, "trav.epub");
    buildZip(trav, {
      "META-INF/container.xml": CONTAINER_XML(),
      "../escape.txt": "bad",
    });
    const r1 = await runEpubPy(trav, "meta");
    expect(r1.status).not.toBe(0);
    expect(r1.stderr).toContain("..");

    const abs = join(dir, "abs.epub");
    buildZip(abs, {
      "META-INF/container.xml": CONTAINER_XML(),
      "/etc/passwd": "bad",
    });
    const r2 = await runEpubPy(abs, "meta");
    expect(r2.status).not.toBe(0);
    expect(r2.stderr.toLowerCase()).toContain("absolute");

    const ctrl = join(dir, "ctrl.epub");
    buildZip(ctrl, {
      "META-INF/container.xml": CONTAINER_XML(),
      "bad\x07name.xhtml": "<p>x</p>",
    });
    const r3 = await runEpubPy(ctrl, "meta");
    expect(r3.status).not.toBe(0);
    expect(r3.stderr.toLowerCase()).toContain("control");
  });

  test("rejects <!ENTITY inside <!DOCTYPE (UTF-8 and UTF-16)", async () => {
    const dir = makeTmpDir();
    const xxe = join(dir, "xxe.epub");
    const evilXml = `<?xml version="1.0"?><!DOCTYPE container [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><container>&xxe;</container>`;
    buildZip(xxe, { "META-INF/container.xml": evilXml });
    const r1 = await runEpubPy(xxe, "meta");
    expect(r1.status).not.toBe(0);
    expect(r1.stderr).toContain("ENTITY");

    const xxe16 = join(dir, "xxe16.epub");
    const utf16 = Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(evilXml, "utf16le")]);
    buildZip(xxe16, { "META-INF/container.xml": utf16 });
    const r2 = await runEpubPy(xxe16, "meta");
    expect(r2.status).not.toBe(0);
    expect(r2.stderr).toContain("ENTITY");
  });

  test("rejects oversized member (>4 MB) and oversized archive (>100 MB)", async () => {
    const dir = makeTmpDir();
    const bigMember = join(dir, "big-member.epub");
    const opf = `<package><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">Big</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>`;
    buildZip(bigMember, {
      "META-INF/container.xml": CONTAINER_XML(),
      "OEBPS/content.opf": opf,
      "OEBPS/c1.xhtml": "<html><body><p>" + "A".repeat(4 * 1024 * 1024 + 64) + "</p></body></html>",
    });
    const r1 = await runEpubPy(bigMember, "chapter", 0);
    expect(r1.status).not.toBe(0);
    expect(r1.stderr).toContain("4 MB");

    const bigArchive = join(dir, "sparse-big.epub");
    const fd = openSync(bigArchive, "w");
    ftruncateSync(fd, 100 * 1024 * 1024 + 1);
    closeSync(fd);
    const r2 = await runEpubPy(bigArchive, "meta");
    expect(r2.status).not.toBe(0);
    expect(r2.stderr).toContain("100 MB");
  });

  test("rejects symlink and directory paths", async () => {
    const dir = makeTmpDir();
    const real = join(dir, "real.epub");
    buildZip(real, { "META-INF/container.xml": CONTAINER_XML() });
    const link = join(dir, "link.epub");
    symlinkSync(real, link);
    const r1 = await runEpubPy(link, "meta");
    expect(r1.status).not.toBe(0);
    expect(r1.stderr.toLowerCase()).toContain("symlink");

    const sub = join(dir, "folder.epub");
    mkdirSync(sub);
    const r2 = await runEpubPy(sub, "meta");
    expect(r2.status).not.toBe(0);
    expect(r2.stderr.toLowerCase()).toContain("regular file");
  });

  test("rejects Unicode digit chapter index instead of crashing with ValueError", async () => {
    const dir = makeTmpDir();
    const epubPath = join(dir, "unicode-idx.epub");
    const opf = `<package><metadata><dc:title xmlns:dc="http://purl.org/dc/elements/1.1/">U</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>`;
    buildZip(epubPath, {
      "META-INF/container.xml": CONTAINER_XML(),
      "OEBPS/content.opf": opf,
      "OEBPS/c1.xhtml": "<html><body><p>Hi</p></body></html>",
    });
    const { EPUB_PY } = await epubMod();
    const res = spawnSync("python3", ["-I", "-c", EPUB_PY, epubPath, "chapter", "²"], { encoding: "utf8", timeout: 15000 });
    expect(res.status).toBe(1);
    expect(res.stderr).toContain("non-negative integer index");
    expect(res.stderr).not.toContain("Traceback");
  });

  test("percent-encodes controls/whitespace in http(s) URLs and escapes brackets in anchor text", async () => {
    const dir = makeTmpDir();
    const epubPath = join(dir, "links-spoof.epub");
    const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Links</dc:title></metadata>
  <manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="c1"/></spine>
</package>`;
    const ch1 = `<html><body>
  <p><a href="https://ok.com/a&#13;&#10;&#9;b c\x07d&#8238;e">ctrl link</a></p>
  <p><a href="https://ok.com">a](https://evil.com)</a></p>
  <p><a href="https://ok.com">a\\](https://evil.com)</a></p>
  <p><a href="https://ok.com">a\\\\](https://evil.com)</a></p>
  <p><a href="https://ok.com">b\\</a></p>
  <p><a href="https://ok.com">[quoted]</a></p>
  <p><a href="/abs.xhtml">abs link</a> and <a href="../../escape.xhtml">esc link</a></p>
</body></html>`;
    buildZip(epubPath, {
      "META-INF/container.xml": CONTAINER_XML(),
      "OEBPS/content.opf": opf,
      "OEBPS/c1.xhtml": ch1,
    });
    const res = await runEpubPy(epubPath, "chapter", 0);
    expect(res.status).toBe(0);
    expect(res.stderr).toBe("");
    const { markdown } = JSON.parse(res.stdout);
    expect(markdown).toContain("[ctrl link](https://ok.com/a%0D%0A%09b%20c%07de)");
    expect(markdown).toContain("[a\\](https://evil.com)](https://ok.com)");
    expect(markdown).toContain("[a\\\\\\](https://evil.com)](https://ok.com)");
    expect(markdown).toContain("[a\\\\\\\\\\](https://evil.com)](https://ok.com)");
    expect(markdown).toContain("[b\\\\](https://ok.com)");
    expect(markdown).toContain("[\\[quoted\\]](https://ok.com)");
    expect(markdown).toContain("abs link and esc link");
    expect(markdown).not.toContain("/abs.xhtml");
    expect(markdown).not.toContain("escape.xhtml");
  });

  test("strips control, C1, bidi, zero-width, and Unicode tag chars from EPUB body, pre, code, lists, and links while keeping tabs/newlines", async () => {
    const dir = makeTmpDir();
    const epubPath = join(dir, "sanitize.epub");
    const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Sanitize</dc:title></metadata>
  <manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="c1"/></spine>
</package>`;
    const evil = "\x07\x1b\x7f\u0085\u061c\u200b\u202a\u202e\u2066\u2069\u{e0001}\u{e007f}";
    const ch1 = `<html><body>
  <p>Body${evil} text</p>
  <p>Inline <code>a\tb${evil}c</code></p>
  <pre>line1${evil}\n\tline2\r\nline3</pre>
  <ul><li>item${evil} one</li></ul>
  <p><a href="https://ok.com">label${evil}</a></p>
</body></html>`;
    buildZip(epubPath, {
      "META-INF/container.xml": CONTAINER_XML(),
      "OEBPS/content.opf": opf,
      "OEBPS/c1.xhtml": ch1,
    });
    const res = await runEpubPy(epubPath, "chapter", 0);
    expect(res.status).toBe(0);
    expect(res.stderr).toBe("");
    const { markdown } = JSON.parse(res.stdout);
    expect(markdown).toContain("Body text");
    expect(markdown).toContain("`a\tbc`");
    expect(markdown).toContain("```\nline1\n\tline2\nline3\n```");
    expect(markdown).toContain("- item one");
    expect(markdown).toContain("[label](https://ok.com)");
    for (const ch of evil) {
      expect(markdown).not.toContain(ch);
    }
  });
});

describe("EPUB/PDF pure helpers and link routing", () => {
  test("EPUB_PY stays under Windows CreateProcessW command-line limit after quoting", async () => {
    const { EPUB_PY } = await epubMod();
    const quotes = (EPUB_PY.match(/"/g) || []).length;
    const backslashes = (EPUB_PY.match(/\\/g) || []).length;
    const approxArgvLen = EPUB_PY.length + quotes + backslashes + 512;
    expect(approxArgvLen).toBeLessThan(32767);
    expect(EPUB_PY).toContain('getattr(os, "O_BINARY", 0)');
  });

  test("preserves self-closing anchors and ignores self-closing skip tags without swallowing following text", async () => {
    const dir = makeTmpDir();
    const epubPath = join(dir, "selfclosing.epub");
    const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Self Closing</dc:title></metadata>
  <manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="c1"/></spine>
</package>`;
    const ch1 = `<html><body>
  <script src="x.js"/>
  <p>Before <a id="p12"/>and <span id="sec2"/>after.</p>
  <p>Visible after self-closing script.</p>
</body></html>`;
    buildZip(epubPath, {
      "META-INF/container.xml": CONTAINER_XML(),
      "OEBPS/content.opf": opf,
      "OEBPS/c1.xhtml": ch1,
    });
    const res = await runEpubPy(epubPath, "chapter", 0);
    expect(res.status).toBe(0);
    expect(res.stderr).toBe("");
    const parsed = JSON.parse(res.stdout);
    expect(parsed.anchors).toEqual([{ id: "p12" }, { id: "sec2" }]);
    expect(parsed.markdown).toContain("Before and after.");
    expect(parsed.markdown).toContain("Visible after self-closing script.");
    expect(parsed.markdown).not.toContain("x.js");
  });

  test("encodeFileUrl encodes RFC 8089 file URLs and rejects unsafe paths", async () => {
    const { encodeFileUrl } = await epubMod();
    expect(encodeFileUrl("/books/my file #1?.pdf")).toBe("file:///books/my%20file%20%231%3F.pdf");
    expect(encodeFileUrl("/books/100% résumé (v2)!.pdf")).toBe("file:///books/100%25%20r%C3%A9sum%C3%A9%20%28v2%29%21.pdf");
    expect(encodeFileUrl("/books/\uD800.pdf")).toBeNull();
    expect(encodeFileUrl("/books/\uDC00.pdf")).toBeNull();
    for (const bad of ["relative/a.pdf", "/a/../b.pdf", "/a/\x00b.pdf", "/a/\nb.pdf", "", null, 42]) {
      expect(encodeFileUrl(bad)).toBeNull();
    }
  });

  test("linkTarget and epubChapterTarget parse epub-chapter: links and sanitize anchors", async () => {
    const { epubChapterTarget } = await epubMod();
    const { linkTarget } = await docMod();
    expect(epubChapterTarget("epub-chapter:3#sec-2")).toEqual({ index: 3, anchor: "sec-2" });
    expect(epubChapterTarget("epub-chapter:0#a%20b\u202Ec")).toEqual({ index: 0, anchor: "a bc" });
    expect(epubChapterTarget("epub-chapter:-1")).toBeNull();
    expect(epubChapterTarget("epub-chapter:abc")).toBeNull();
    expect(linkTarget("epub-chapter:2#intro", "/books/b.epub")).toEqual({ chapter: 2, anchor: "intro" });
    expect(linkTarget("guide.pdf", "/docs/index.md")).toEqual({ file: "/docs/guide.pdf" });
    expect(linkTarget("book.epub", "/docs/index.md")).toEqual({ file: "/docs/book.epub" });
  });

  test("createChapterCache enforces 16-entry LRU eviction and metadata helpers sanitize text", async () => {
    const { createChapterCache, parseEpubMeta, epubCommentPrefix } = await epubMod();
    const { commentMessage, recentDocs } = await docMod();
    const cache = createChapterCache();
    for (let i = 0; i < 16; i++) cache.set(`c${i}`, i);
    expect(cache.size).toBe(16);
    expect(cache.get("c0")).toBe(0); // refresh c0
    cache.set("c16", 16); // evicts c1
    expect(cache.size).toBe(16);
    expect(cache.has("c0")).toBe(true);
    expect(cache.has("c1")).toBe(false);
    expect(cache.has("c16")).toBe(true);

    const meta = parseEpubMeta(JSON.stringify({
      title: "Book\u202E\nName",
      creator: "Auth\u0007or",
      chapters: [{ index: 0, title: "Ch\tOne\u200B", href: "ch1.xhtml", id: "c1" }],
    }));
    expect(meta).toEqual({
      title: "Book Name",
      creator: "Author",
      chapters: [{ index: 0, title: "Ch One", href: "ch1.xhtml", id: "c1" }],
    });

    const prefix = epubCommentPrefix("books/a.epub", 1, "Second Chapter");
    expect(commentMessage(prefix, "Line one", "Check this")).toBe(
      "Comment on books/a.epub (Chapter 2 — Second Chapter):\n> Line one\n\nCheck this"
    );

    const recent = recentDocs("20 /docs/a.md\n50 /books/b.epub\n40 /docs/c.pdf\n10 /docs/d.txt\n").map((d) => d.file);
    expect(recent).toEqual(["/books/b.epub", "/docs/c.pdf", "/docs/a.md"]);
  });

  test("link.js routes .epub and .pdf clicks to astrolabe-doc", async () => {
    const source = (await readFile(new URL("../../defaults/mods/astrolabe-doc/link.js", import.meta.url), "utf8"))
      .replace(/^import [^;]*;\n/gm, "")
      .replace(/export function/g, "function");
    const calls: any[] = [];
    const { handleLink } = new Function("run", `${source}; return { handleLink };`)((command: string, args: unknown) => {
      calls.push({ command, args });
    });
    const src = { terminal: "t1", machine: null, cwd: "/r", pane: "p1" };
    expect(handleLink({ link: { kind: "file", raw: "book.epub", path: "/r/book.epub" }, source: src })).toBe("handled");
    expect(handleLink({ link: { kind: "file", raw: "paper.pdf", path: "/r/paper.pdf" }, source: src })).toBe("handled");
    expect(handleLink({ link: { kind: "file", raw: "notes.txt", path: "/r/notes.txt" }, source: src })).toBe("pass");
    expect(calls.length).toBe(2);
  });
});

describe("Doc pane runtime: EPUB reader & PDF handoff", () => {
  test("EPUB stays read-only, caches chapters, persists chapter memory, handles links, and comments with chapter prefix", async () => {
    const execCalls: { cmd: string; args: string[]; opts: any }[] = [];
    const hcCalls: string[][] = [];
    const store = new Map<string, string>();
    const metaOut = JSON.stringify({
      title: "Sample Book",
      creator: "Jane Doe",
      chapters: [
        { index: 0, title: "Intro", href: "c0.xhtml", id: "c0" },
        { index: 1, title: "Deep Dive", href: "c1.xhtml", id: "c1" },
      ],
    });
    const chapters: Record<string, string> = {
      "0": JSON.stringify({ index: 0, title: "Intro", href: "c0.xhtml", markdown: "# Intro\n\n![x](https://evil.invalid/i.png)", anchors: [] }),
      "1": JSON.stringify({ index: 1, title: "Deep Dive", href: "c1.xhtml", markdown: "# Deep Dive\n\nDetails.\n\n## More", anchors: [{ id: "details" }, { id: "more", text: "More", level: 2 }] }),
    };
    const { view, cx, settle } = await loadDocClass({
      props: { file: "/books/sample.epub", agent: "t1" },
      storage: store,
      agents: () => [{ address: "t1", status: "idle", app: "claude-code", tab_name: "work" }],
      hc: async (args) => { hcCalls.push(args); return { code: 0, stdout: "", stderr: "" }; },
      exec: async (cmd, args, opts) => {
        execCalls.push({ cmd, args, opts });
        if (cmd === "python3" && args[4] === "meta") return { code: 0, stdout: metaOut, stderr: "" };
        if (cmd === "python3" && args[4] === "chapter") return { code: 0, stdout: chapters[args[5]] ?? "{}", stderr: "" };
        return { code: 0, stdout: "", stderr: "" };
      },
    });
    view.init({}, cx);
    await settle();

    // Invoked isolated python3 with timeout
    expect(execCalls[0].cmd).toBe("python3");
    expect(execCalls[0].args.slice(0, 2)).toEqual(["-I", "-c"]);
    expect(execCalls[0].opts.timeout).toBe(15000);
    // Chapter 0 displayed and image syntax neutralized
    expect(view.epubIndex).toBe(0);
    expect(view.view).toContain("!\u2060[x]");
    // Read-only enforced
    view.setMode("Edit", cx);
    expect(view.mode).toBe("Read");
    view.setMode("Split", cx);
    expect(view.mode).toBe("Read");
    // Chapter 1 was preloaded into LRU cache
    expect(view.epubCache.has("local:/books/sample.epub#1")).toBe(true);

    // Follow internal epub-chapter: link in place (uses cache, no extra python3 call)
    const beforeCalls = execCalls.length;
    view.followLink("epub-chapter:1#details", cx);
    await settle();
    expect(view.epubIndex).toBe(1);
    expect(view.epubChapter.title).toBe("Deep Dive");
    expect(execCalls.length).toBe(beforeCalls);
    expect(view.readSavedEpubChapter("/books/sample.epub")).toBe(1);
    // The anchor keeps the heading's inline markup; the outline doesn't.
    view.jump = null;
    view.applyEpubChapter({ ...view.epubChapter, markdown: "# A\n\n## The `map_x` *fn*", anchors: [{ id: "m", text: "The `map_x` *fn*", level: 2 }] }, cx, "m");
    expect(view.jump.offset).toBe(5);
    view.loadEpubChapter(1, cx);
    // An anchor on no heading starts the chapter at its top; one on a heading scrolls to it.
    expect(view.jump).toMatchObject({ offset: 0, align: "top" });
    const before = view.jump.request;
    view.followLink("epub-chapter:1#more", cx);
    expect(view.jump).toEqual({ offset: view.view.indexOf("## More"), align: "top", request: before + 1 });

    // A highlight doesn't cross into another chapter, even where the same words stand.
    view.selection = { text: "a", range: { start: view.view.indexOf("e"), end: view.view.indexOf("e") + 1 } };
    view.applyEpubChapter(view.epubChapter, cx);
    expect(view.selection).toBeNull();

    // Comment uses chapter prefix and strips word joiner
    view.selection = { text: "!\u2060[x] quote", range: { start: 0, end: 5 } };
    view.comment.set_value("Clarify this");
    view.send(cx);
    await settle();
    expect(hcCalls).toEqual([["send", "t1", "Comment on /books/sample.epub (Chapter 2 — Deep Dive):\n> ![x] quote\n\nClarify this"]]);
  });

  test("local PDF opens in Browser and supports text extraction; remote PDF skips Browser and runs pdftotext", async () => {
    const runs: { cmd: string; args: unknown }[] = [];
    const execCalls: { cmd: string; args: string[]; opts: any }[] = [];
    const local = await loadDocClass({
      props: { file: "/docs/my spec.pdf" },
      run: (cmd, args) => { runs.push({ cmd, args }); return { ok: true }; },
      exec: async (cmd, args, opts) => {
        execCalls.push({ cmd, args, opts });
        if (cmd === "realpath") return { code: 0, stdout: "/real/my spec.pdf\n", stderr: "" };
        if (cmd === "pdftotext") return { code: 0, stdout: "Hello PDF text\n![img](https://evil.invalid/a.png)\n", stderr: "" };
        return { code: 0, stdout: "", stderr: "" };
      },
    });
    local.view.init({}, local.cx);
    await local.settle();
    expect(runs).toEqual([{ cmd: "browser.open", args: { url: "file:///real/my%20spec.pdf", place: "right" } }]);
    expect(local.view.pdfOpened).toBe(true);
    expect(local.view.pdfDispatched).toBe(true);
    expect(local.view.text).toBeNull();

    local.view.reopenPdfInBrowser(local.cx);
    await local.settle();
    expect(runs.length).toBe(2);

    local.view.extractPdfText(local.cx);
    await local.settle();
    const pdfExec = execCalls.find((c) => c.cmd === "pdftotext");
    expect(pdfExec?.args).toEqual(["-layout", "-nopgbrk", "--", "/real/my spec.pdf", "-"]);
    // On this computer it can be stopped; on another machine it can't, and `on` says which.
    expect(pdfExec?.opts.on).toBeUndefined();
    expect(local.view.view).toContain("Hello PDF text");
    expect(local.view.view).toContain("!\u2060[img]");

    // Remote PDF skips browser.open and runs pdftotext on the remote machine
    const remRuns: any[] = [];
    const remExecs: any[] = [];
    const remote = await loadDocClass({
      props: { file: "/remote/paper.pdf", on: "devbox" },
      run: (cmd, args) => { remRuns.push({ cmd, args }); },
      exec: async (cmd, args, opts) => {
        remExecs.push({ cmd, args, opts });
        if (cmd === "pdftotext") return { code: 127, stdout: "", stderr: "pdftotext: command not found" };
        return { code: 0, stdout: "", stderr: "" };
      },
    });
    remote.view.init({}, remote.cx);
    await remote.settle();
    expect(remRuns).toEqual([]);
    expect(remExecs[0]).toMatchObject({ cmd: "pdftotext", args: ["-layout", "-nopgbrk", "--", "/remote/paper.pdf", "-"], opts: { on: "devbox" } });
    expect(remote.view.pdfNote.toLowerCase()).toContain("pdftotext");
  });

  test("local PDF treats null browser.open return as unconfirmed dispatch and auto-extracts pdftotext", async () => {
    const runs: { cmd: string; args: unknown }[] = [];
    const execCalls: { cmd: string; args: string[]; opts: any }[] = [];
    const inst = await loadDocClass({
      props: { file: "/docs/null-host.pdf" },
      run: (cmd, args) => { runs.push({ cmd, args }); return null; },
      exec: async (cmd, args, opts) => {
        execCalls.push({ cmd, args, opts });
        if (cmd === "realpath") return { code: 0, stdout: "/real/null-host.pdf\n", stderr: "" };
        if (cmd === "pdftotext") return { code: 0, stdout: "Preview text from pdftotext\n", stderr: "" };
        return { code: 0, stdout: "", stderr: "" };
      },
    });
    inst.view.init({}, inst.cx);
    await inst.settle();
    expect(runs).toEqual([{ cmd: "browser.open", args: { url: "file:///real/null-host.pdf", place: "right" } }]);
    expect(inst.view.pdfDispatched).toBe(true);
    expect(inst.view.pdfOpened).toBe(false);
    expect(inst.view.pdfNote).toBeNull();
    expect(inst.view.view).toBe("Preview text from pdftotext\n");
    expect(inst.view.status.level).toBe("info");
    expect(inst.view.status.text).not.toContain("PDFKit");
    expect(execCalls.some((c) => c.cmd === "pdftotext")).toBe(true);
  });

  test("reopenPdfInBrowser returning null does not increment reads or cancel in-flight extractPdfText", async () => {
    let resolvePdf!: (v: any) => void;
    const inst = await loadDocClass({
      props: { file: "/docs/null-race.pdf" },
      run: () => null,
      exec: async (cmd) => {
        if (cmd === "realpath") return { code: 0, stdout: "/real/null-race.pdf\n", stderr: "" };
        if (cmd === "pdftotext") return new Promise((resolve) => { resolvePdf = resolve; });
        return { code: 0, stdout: "", stderr: "" };
      },
    });
    inst.view.init({}, inst.cx);
    for (let i = 0; i < 5 && !resolvePdf; i++) await new Promise((r) => setTimeout(r, 0));
    expect(inst.view.pdfDispatched).toBe(true);
    expect(inst.view.pdfOpened).toBe(false);
    expect(inst.view.pdfExtracting).toBe(true);

    const readsBefore = inst.view.reads;
    inst.view.reopenPdfInBrowser(inst.cx);
    await new Promise((r) => setTimeout(r, 0));
    expect(inst.view.reads).toBe(readsBefore);
    expect(inst.view.pdfDispatched).toBe(true);
    expect(inst.view.pdfOpened).toBe(false);
    expect(inst.view.pdfExtracting).toBe(true);
    expect(inst.view.status).toEqual({ level: "info", text: "Sent PDF open request to the Browser pane." });

    resolvePdf({ code: 0, stdout: "Finished PDF preview", stderr: "" });
    await inst.settle();
    expect(inst.view.pdfExtracting).toBe(false);
    expect(inst.view.view).toBe("Finished PDF preview");
    expect(inst.view.status.level).toBe("info");
    expect(inst.view.status.text).toContain("unconfirmed");
  });

  test("local PDF handles browser.open throw, rejection, and error return by falling back to pdftotext", async () => {
    const scenarios = [
      {
        name: "throw",
        run: () => { throw new Error("file:// URLs are not allowed"); },
      },
      {
        name: "reject",
        run: () => Promise.reject(new Error("rejected file scheme")),
      },
      {
        name: "error-object",
        run: () => ({ ok: false, error: "unsupported scheme" }),
      },
      {
        name: "boolean-false",
        run: () => false,
      },
      {
        name: "error-string",
        run: () => "browser refused file URL",
      },
    ];
    for (const sc of scenarios) {
      const inst = await loadDocClass({
        props: { file: "/docs/fallback.pdf" },
        run: sc.run,
        exec: async (cmd) => {
          if (cmd === "realpath") return { code: 0, stdout: "/real/fallback.pdf\n", stderr: "" };
          if (cmd === "pdftotext") return { code: 0, stdout: "Clean\x1b\u202e\u200b\u{e0041}\tPDF\nline2", stderr: "" };
          return { code: 0, stdout: "", stderr: "" };
        },
      });
      inst.view.init({}, inst.cx);
      await inst.settle();
      expect(inst.view.pdfOpened).toBe(false);
      expect(inst.view.pdfDispatched).toBe(false);
      expect(inst.view.pdfNote).toContain("local PDF support");
      expect(inst.view.pdfNote).not.toContain("CAM-3441");
      expect(inst.view.view).toBe("Clean\tPDF\nline2");
      expect(inst.view.status.level).toBe("error");
      expect(inst.view.status.text).toContain("local PDF support");
      expect(inst.view.status.text).not.toContain("CAM-3441");
      for (const bad of ["\x1b", "\u202e", "\u200b", "\u{e0041}"]) {
        expect(inst.view.view).not.toContain(bad);
      }
      // Retry via reopenPdfInBrowser keeps pdfOpened false when still refused
      inst.view.reopenPdfInBrowser(inst.cx);
      await inst.settle();
      expect(inst.view.pdfOpened).toBe(false);
      expect(inst.view.status.level).toBe("error");
    }
  });

  test("loadEpubChapter handles non-object JSON payloads gracefully and resets epubLoading", async () => {
    const metaOut = JSON.stringify({
      title: "JSON Edge Book",
      creator: "Tester",
      chapters: [
        { index: 0, title: "One", href: "c0.xhtml", id: "c0" },
        { index: 1, title: "Two", href: "c1.xhtml", id: "c1" },
      ],
    });
    for (const badPayload of ["null", "[]", "42", '"hello"']) {
      const inst = await loadDocClass({
        props: { file: "/books/edge.epub" },
        exec: async (cmd, args) => {
          if (cmd === "python3" && args[4] === "meta") return { code: 0, stdout: metaOut, stderr: "" };
          if (cmd === "python3" && args[4] === "chapter") return { code: 0, stdout: badPayload, stderr: "" };
          return { code: 0, stdout: "", stderr: "" };
        },
      });
      inst.view.init({}, inst.cx);
      await inst.settle();
      expect(inst.view.epubLoading).toBe(false);
      expect(inst.view.error).toContain("invalid chapter data");
      expect(inst.view.epubChapter).toBeNull();
    }
  });

  test("reopenPdfInBrowser invalidates in-flight extractPdfText so stale output cannot overwrite state", async () => {
    let resolvePdf!: (v: any) => void;
    const inst = await loadDocClass({
      props: { file: "/docs/race.pdf" },
      run: () => ({ ok: true }),
      exec: async (cmd) => {
        if (cmd === "realpath") return { code: 0, stdout: "/real/race.pdf\n", stderr: "" };
        if (cmd === "pdftotext") return new Promise((resolve) => { resolvePdf = resolve; });
        return { code: 0, stdout: "", stderr: "" };
      },
    });
    inst.view.init({}, inst.cx);
    await inst.settle();
    expect(inst.view.pdfOpened).toBe(true);

    inst.view.extractPdfText(inst.cx);
    expect(inst.view.pdfExtracting).toBe(true);

    inst.view.reopenPdfInBrowser(inst.cx);
    await new Promise((r) => setTimeout(r, 0));
    expect(inst.view.pdfOpened).toBe(true);
    expect(inst.view.pdfExtracting).toBe(false);
    expect(inst.view.status).toEqual({ level: "info", text: "Opened PDF in the Browser pane." });

    resolvePdf({ code: 0, stdout: "Stale PDF text", stderr: "" });
    await inst.settle();
    expect(inst.view.text).toBeNull();
    expect(inst.view.status).toEqual({ level: "info", text: "Opened PDF in the Browser pane." });
  });

  test("preloadNextEpubChapter skips cache insertion when read generation changed", async () => {
    let resolvePreload!: (v: any) => void;
    const metaOut = JSON.stringify({
      title: "Preload Race",
      creator: "Tester",
      chapters: [
        { index: 0, title: "One", href: "c0.xhtml", id: "c0" },
        { index: 1, title: "Two", href: "c1.xhtml", id: "c1" },
      ],
    });
    let preloadCalls = 0;
    const inst = await loadDocClass({
      props: { file: "/books/preload.epub" },
      exec: async (cmd, args) => {
        if (cmd === "python3" && args[4] === "meta") return { code: 0, stdout: metaOut, stderr: "" };
        if (cmd === "python3" && args[4] === "chapter" && args[5] === "0") {
          return { code: 0, stdout: JSON.stringify({ index: 0, title: "One", href: "c0.xhtml", markdown: "# One", anchors: [] }), stderr: "" };
        }
        if (cmd === "python3" && args[4] === "chapter" && args[5] === "1") {
          preloadCalls += 1;
          return new Promise((resolve) => { resolvePreload = resolve; });
        }
        return { code: 0, stdout: "", stderr: "" };
      },
    });
    inst.view.init({}, inst.cx);
    for (let i = 0; i < 5 && preloadCalls === 0; i++) await new Promise((r) => setTimeout(r, 0));
    expect(preloadCalls).toBe(1);

    // Simulate reload/reopen advancing read generation while preload is in flight.
    inst.view.reads += 1;
    resolvePreload({ code: 0, stdout: JSON.stringify({ index: 1, title: "Stale Two", href: "c1.xhtml", markdown: "# Stale", anchors: [] }), stderr: "" });
    await inst.settle();
    expect(inst.view.epubCache.has("local:/books/preload.epub#1")).toBe(false);
  });
});

describe("CAM-3428 regressions", () => {
  test("main.js load() preserves covered 'Not saved' and 'Not sent' status notes across failed reads", async () => {
    const files = new Map<string, string>([["/r/note.md", "initial"]]);
    const { view, cx, settle } = await loadDocClass({
      readTextFile: async (p) => files.get(p) ?? null,
    });
    view.init({}, cx);
    await settle();
    view.open("/r/note.md", cx);
    await settle();
    view.setMode("Edit", cx);
    view.editor.type("edited", cx);

    // Covered "Not saved" survives two failed reads and is restored on recovery (unchanged disk text).
    view.status = { level: "error", text: "Not saved: the file changed on disk." };
    files.delete("/r/note.md");
    view.load(cx); await settle();
    expect(view.status.text).toContain("no longer here");
    view.load(cx); await settle();
    expect(view.status.text).toContain("no longer here");
    files.set("/r/note.md", "initial");
    view.load(cx); await settle();
    expect(view.status).toEqual({ level: "error", text: "Not saved: the file changed on disk." });

    // Covered "Not sent" survives a failed read and is restored on recovery (changed disk text).
    view.status = { level: "error", text: "Not sent: agent refused" };
    files.delete("/r/note.md");
    view.load(cx); await settle();
    expect(view.status.text).toContain("no longer here");
    files.set("/r/note.md", "updated");
    view.load(cx); await settle();
    expect(view.status).toEqual({ level: "error", text: "Not sent: agent refused" });

    // A newer status set during a failed read wins over the covered note.
    view.status = { level: "error", text: "Not saved: earlier" };
    files.delete("/r/note.md");
    view.load(cx); await settle();
    view.status = { level: "error", text: "Not sent: newer" };
    files.set("/r/note.md", "updated");
    view.load(cx); await settle();
    expect(view.status).toEqual({ level: "error", text: "Not sent: newer" });
  });

  test("journalsOf rejects control, C1, and bidi characters anywhere in transcript", async () => {
    const { journalsOf } = await docMod();
    const id = "0f8fad5b-d9cb-469f-a165-70867728950e";
    const good = `/h/.claude/projects/r/${id}.jsonl`;
    expect(journalsOf(good, "/h")).toEqual([
      `/h/.local/state/cadence/sessions/${id}/journal.md`,
      `/h/.claude/cadence/sessions/${id}/journal.md`,
    ]);
    // Single trailing LF and leading spaces remain allowed.
    expect(journalsOf(`  ${good}\n`, "/h")).toEqual([
      `/h/.local/state/cadence/sessions/${id}/journal.md`,
      `/h/.claude/cadence/sessions/${id}/journal.md`,
    ]);
    const badChars = [
      0x00, 0x07, 0x09, 0x0d, 0x1b, 0x7f, 0x85, 0x9b,
      0x00ad, 0x061c, 0x180e, 0x200b, 0x200e, 0x200f,
      0x2028, 0x2029, 0x202a, 0x202e, 0x2060, 0x2066,
      0x2069, 0x3164, 0xfeff, 0xe0001, 0xe007f,
    ];
    for (const code of badChars) {
      const ch = String.fromCodePoint(code);
      expect(journalsOf(`${ch}${good}`, "/h")).toEqual([]);
      expect(journalsOf(`/h/.claude/projects/r${ch}/${id}.jsonl`, "/h")).toEqual([]);
      expect(journalsOf(`${good}${ch}`, "/h")).toEqual([]);
    }
    expect(journalsOf(`${good}\r\n`, "/h")).toEqual([]);
    expect(journalsOf(`${good}\n\n`, "/h")).toEqual([]);
  });
});

test("the reader's place is found again in a changed text", async () => {
  const { movedPlace } = await docMod();
  const doc = "# A\n\nOne.\n\nSame.\n\nTwo.\n\nSame.\n\nThree.\n", at = (t: string, x: string) => t.indexOf(x);
  const line = (after: string, offset: number) => after.slice(movedPlace(doc, after, offset)).split("\n")[0];
  expect(line(doc.replace("One.", "New.\n\nOne."), at(doc, "Two."))).toBe("Two."); // text above
  expect(line(doc.replace("One.", "New.\n\nOne."), at(doc, "One."))).toBe("One."); // right above
  expect(line(doc.replace("One.\n\n", ""), at(doc, "Two."))).toBe("Two.");
  expect(movedPlace(doc, doc.replace("Three", "Four"), at(doc, "Two."))).toBe(at(doc, "Two.")); // text below
  const both = doc.replace("One.", "New.\n\nOne.").replace("Three.", "Three.\n\nMore.");
  expect(line(both, at(doc, "Two."))).toBe("Two.");
  expect(movedPlace(doc, both, doc.lastIndexOf("Same."))).toBe(both.lastIndexOf("Same.")); // there twice: by its neighbor
  expect(line(both.replace("Two.", "Reworded."), at(doc, "Two."))).toBe("Reworded.");
  // Text put in above often begins like the line it pushes down, or ends like it.
  for (const [top, more] of [["## A", "## New\n\nx"], ["The cache is warm.", "The queue is empty."], ["- one", "- on\n\nx"], ["Same end.", "The end."],
    ["```bash\nmake old\n```", "```bash\nmake new\n```"], ["| N | V |\n| - | - |\n| a | b |", "| N | V |\n| - | - |\n| c | d |"], ["### Fixed\n\n- old bug", "### Fixed\n\n- new bug"]]) {
    const was = `# T\n\n${top}\n\nRest.\n`, now = was.replace(top, `${more}\n\n${top}`);
    expect(movedPlace(was, now, was.indexOf(top))).toBe(now.indexOf(`${top}\n`));
    expect(movedPlace(was, `${now}More.\n`, was.indexOf(top))).toBe(now.indexOf(`${top}\n`));
  }
  // An indented block starts after its indent, and a drawing's megabytes cost little.
  expect(movedPlace("a\n\n  - b\n\nc\n", "x\n\na\n\n  - b\n\nd\n", 5)).toBe(8);
  const drawn = `${doc}![d](data:${"x".repeat(5_000_000)})\n`;
  expect(movedPlace(drawn, `${drawn.replace("One.", "New.\n\nOne.")}More.\n`, at(doc, "Two."))).toBe(at(doc, "Two.") + 6);
  expect(movedPlace(doc, "x", at(doc, "Two."))).toBeLessThanOrEqual(1);
});
