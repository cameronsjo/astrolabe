// FORK(astrolabe-doc): the Doc pane on a review item (CAM-3220, docs/fork/review-items.md): what it
// sends, when it may, and that notes are never lost or cut without a word.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const plan = await import(new URL("plan.js", mods).href);

// Elements that keep their ids, text and clicks.
function el(): any {
  const node: any = { key: null, kids: [], click: null };
  const proxy: any = new Proxy(node, {
    get(_t, name: string) {
      if (name in node) return node[name];
      if (name === "toJSON" || name === "then") return undefined;
      return (...args: any[]) => {
        if (name === "id") node.key = args[0];
        else if (name === "when") { if (args[0]) args[1](proxy); }
        else if (name === "child") node.kids.push(args[0]);
        else if (name === "children") node.kids.push(...args[0]);
        else if (name === "on_click") node.click = args[0];
        return proxy;
      };
    },
  });
  return proxy;
}
const find = (root: any, id: string): any => root && typeof root === "object" ? (root.key === id ? root : (root.kids ?? []).map((k: any) => find(k, id)).find(Boolean)) : undefined;
const words = (root: any): string => typeof root === "string" ? root : (root?.kids ?? []).map(words).filter(Boolean).join(" | ");

const LIVE = [{ address: "t1", state: "live", labels: { review_dir: "/r" } }];
async function open({ state = "open", kind = "plan", terminals = LIVE, store = new Map<string, string>() }: any = {}) {
  const source = inlineTokens(await readFile(new URL("review.js", mods), "utf8")).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  const world: any = { rows: [{ folder: "plan-1", id: "plan-1", state, kind, raisedMs: Date.now() - 4 * 60000 }], more: false, sent: [], refuse: null, reads: 0, scans: [] };
  const box = { text: "" };
  const env = {
    div: el, v_flex: el, h_flex: el, Input: { new: el },
    InputState: { new: () => ({ on() {}, value: () => box.text, set_value: (v: string) => { box.text = v; } }) },
    terminals: () => terminals,
    reviewItems: async (dir: string, waiting: boolean) => { world.scans.push([dir, waiting]); return { rows: world.rows, more: world.more }; },
    reviewFile: async () => { world.reads++; return { text: "# Plan\n\nRetry three times.", sha: "abc" }; },
    reviewAnswer: async (...a: any[]) => { if (world.refuse) throw new Error(world.refuse); world.sent.push(a); world.rows[0].state = "answered"; return null; },
    localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v), removeItem: (k: string) => store.delete(k) },
    ...plan,
  };
  const Review = new Function(...Object.keys(env), `${source}; return Review;`)(...Object.values(env));
  const tasks: Promise<any>[] = [];
  const cx: any = { notify() {}, timer: { every() {} }, spawn: (f: any) => { tasks.push(f(cx)); }, write_to_clipboard: (v: string) => { world.clip = v; } };
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  const view: any = { selection: null, status: null, layout: "medium", button: (_t: any, id: string, text: string, _p: boolean, enabled: boolean, go: any) => { const b = el().id(id).child(text); return enabled ? b.on_click((_e: any, cx: any) => go(cx)) : b; } };
  const review = new Review(view, { dir: "/r", id: "plan-1" }, "/r/plan-1/plan.md");
  await review.read();
  review.start(cx);
  await settle();
  const t = { accent: "#aaaaaa", done: "#bbbbbb", dim: "#cccccc" };
  const press = async (id: string) => { const b = find(review.foot(t), id); expect(`${id}: ${Boolean(b?.click)}`).toBe(`${id}: true`); b.click(null, cx); await settle(); };
  return { review, view, world, box, cx, settle, store, press, foot: () => review.foot(t), strip: () => words(review.strip(t)), type: (text: string, quote?: string) => { 
    // As in the app: pressing the note box clears the highlight before a word is typed.
    if (quote) { review.selected({ text: quote, range: { start: 8, end: 20 } }); review.selected(null); }
    box.text = text; } };
}

test("doc review: props name an item only as the contract writes them", () => {
  const { reviewItemOf, isWaiting } = plan;
  expect(reviewItemOf({ review_dir: "/r", review_id: "plan-1" })).toEqual({ dir: "/r", id: "plan-1" });
  for (const p of [null, {}, { review_dir: "r", review_id: "a" }, { review_dir: "/r/../x", review_id: "a" }, { review_dir: "//host/r", review_id: "a" }, { review_dir: "/r", review_id: "../a" }, { review_dir: "/r", review_id: 3 }])
    expect(reviewItemOf(p)).toBeNull();
  expect(isWaiting(LIVE, "/r")).toBe(true);
  expect(isWaiting(LIVE, "/other")).toBe(false);
  expect(isWaiting([{ ...LIVE[0], state: "exited" }], "/r")).toBe(false);
  expect(isWaiting([{ ...LIVE[0], address: "mac/t1" }], "/r")).toBe(false); // another machine's files
  expect(isWaiting(null, "/r")).toBe(false);
});

test("doc review: Approve with no notes sends approve, bound to the text drawn", async () => {
  const p = await open();
  expect(p.strip()).toBe("Waiting for your answer | 4 min");
  expect(words(find(p.foot(), "doc-review-go"))).toBe("Approve");
  expect(words(find(p.foot(), "doc-review-back"))).toBe("Keep planning");
  await p.press("doc-review-go");
  expect(p.world.sent).toEqual([["/r", "plan-1", "response", { choice: "approve" }, { waiting: true, sha: "abc" }]]);
  expect(p.foot()).toBeNull();
});

test("doc review: notes collect, a note still in the box goes too, and Enter alone sends nothing", async () => {
  const p = await open();
  p.type("Once is enough.", "three times");
  p.review.add(p.cx);
  expect([p.world.sent.length, p.box.text, p.review.pin]).toEqual([0, "", null]);
  p.review.selected({ text: "three", range: null });
  expect(words(p.foot())).toContain("Note on “three”");
  await p.press("doc-note-unpin");
  expect(words(p.foot())).toContain("Note on the whole plan");
  p.type("Also log it.");
  expect(words(find(p.foot(), "doc-review-go"))).toBe("Approve with 2 notes");
  expect(words(find(p.foot(), "doc-review-back"))).toBe("Send feedback");
  await p.press("doc-review-go");
  expect(p.world.sent[0][3]).toEqual({ choice: "approve_notes", notes: [{ quote: "three times", text: "Once is enough." }, { text: "Also log it." }] });
  expect(p.strip()).toBe("Approved · 2 notes | Claude hasn't picked it up yet.");
  // The session takes the answer and removes the folder: it got there, it didn't vanish.
  p.world.rows = [];
  p.review.poll(p.cx); await p.settle();
  expect(p.strip()).toBe("Approved · 2 notes | Claude has it.");
});

test("doc review: feedback goes with its notes; a note can be removed first", async () => {
  const p = await open();
  p.type("a"); p.review.add(p.cx); p.type("b"); p.review.add(p.cx);
  await p.press("doc-note-drop-0");
  await p.press("doc-review-back");
  expect(p.world.sent[0][3]).toEqual({ choice: "feedback", notes: [{ text: "b" }] });
});

test("doc review: a refused answer keeps the notes and says why", async () => {
  const p = await open();
  p.type("Keep me."); p.review.add(p.cx); p.type("And me.");
  p.world.refuse = "the item is superseded";
  await p.press("doc-review-go");
  expect(p.view.status).toEqual({ level: "error", text: "Not sent: the item is superseded. Your notes are still here." });
  expect([p.review.notes.length, p.box.text, p.review.state]).toEqual([1, "And me.", "open"]);
});

test("doc review: only an open item, shown whole, takes an answer", async () => {
  for (const state of ["answered", "delivered", "superseded", "orphaned", "expired", "closed", "stuck"]) {
    const p = await open({ state });
    expect(`${state}: ${p.foot()}`).toBe(`${state}: null`);
    p.review.answer("approve", p.cx); await p.settle();
    expect(p.world.sent).toEqual([]);
    expect(p.strip().length).toBeGreaterThan(0);
  }
  const long = await open();
  long.review.cut = true;
  expect(find(long.foot(), "doc-review-go")).toBeUndefined();
  long.review.answer("approve", long.cx); await long.settle();
  expect(long.world.sent).toEqual([]);
  // A terminal that left asks as not waiting, so the reader calls the item orphaned.
  const gone = await open({ terminals: [] });
  expect(gone.world.scans[0]).toEqual(["/r", false]);
});

test("doc review: the text holds still, and notes left behind can be copied out", async () => {
  const p = await open();
  p.type("Once.", "three times"); p.review.add(p.cx);
  await p.review.read();
  expect(p.world.reads).toBe(1);
  p.world.rows[0].state = "superseded";
  p.review.poll(p.cx); await p.settle();
  expect(p.strip()).toContain("The file changed");
  await p.press("doc-notes-copy");
  expect(p.world.clip).toBe("> three times\n\nOnce.");
});

test("doc review: unsent notes come back when the item is opened again, and go once sent", async () => {
  const store = new Map<string, string>();
  const p = await open({ store });
  p.type("One.", "three times"); p.review.add(p.cx); p.type("Half a no");
  p.review.keep(); // the pane closes
  const again = await open({ store });
  expect([again.review.notes, again.box.text]).toEqual([[{ quote: "three times", text: "One.", range: { start: 8, end: 20 } }], "Half a no"]);
  await again.press("doc-review-go");
  expect(store.size).toBe(0);
  store.set("review:plan-1:abc", "not json");
  expect((await open({ store })).review.notes).toEqual([]);
});

test("doc review: nothing is cut without saying so", async () => {
  const p = await open();
  p.type("x".repeat(2001));
  p.review.add(p.cx);
  expect([p.review.notes.length, p.box.text.length, p.view.status.level]).toEqual([0, 2001, "error"]);
  p.review.answer("approve", p.cx); await p.settle();
  expect(p.world.sent).toEqual([]);
  p.review.notes = Array.from({ length: 50 }, () => ({ text: "n" }));
  p.type("one more");
  p.review.answer("feedback", p.cx); await p.settle();
  expect(p.world.sent).toEqual([]);
  expect(p.view.status.text).toContain("up to 50 notes");
});

test("doc review: a handoff resumes; findings need a word on why", async () => {
  const h = await open({ kind: "handoff" });
  await h.press("doc-review-go");
  expect(h.world.sent[0][3]).toEqual({ choice: "resume" });
  const f = await open({ kind: "findings" });
  expect(find(f.foot(), "doc-review-back").click).toBeNull();
  f.type("Drop the second.");
  await f.press("doc-review-back");
  expect(f.world.sent[0][3]).toEqual({ choice: "feedback", notes: [{ text: "Drop the second." }] });
});

test("doc review: a folder past the reader's cap isn't called gone", async () => {
  const p = await open();
  p.world.rows = []; p.world.more = true;
  p.review.poll(p.cx); await p.settle();
  expect(p.review.state).toBe("open");
  p.world.more = false;
  p.review.poll(p.cx); await p.settle();
  expect(p.strip()).toContain("No longer waiting");
});

test("doc review: everything the answer covers is drawn, front matter and comments too", () => {
  const { wholeText } = plan;
  expect(wholeText("---\ntitle: Plan\nsteps:\n  - drop the table\n---\n# Go\n")).toBe("```yaml\ntitle: Plan\nsteps:\n  - drop the table\n```\n\n# Go\n");
  // A fence inside can't close it early.
  expect(wholeText("---\n````\nx\n---\n").split("\n")[0]).toBe("`````yaml");
  expect(wholeText("# Go\r\n\n---\nrest")).toBe("# Go\n\n---\nrest");
  expect(wholeText("---\nno end")).toBe("---\nno end");
  expect(wholeText("[//]: # (also push)\n[docs]: https://x.test\n")).toBe("\\[//]: # (also push)\n\\[docs]: https://x.test\n");
  for (const [mark, line] of [["", "[//]: <> (Also drop the table)"], ["", '[note]: x "Also push"'], ["> ", "[//]: # (in a quote)"], ["1. ", "[//]: # (first in an item)"], ["- > ", "[a\\]b]: x"], ["", "[^1]: see"]])
    expect(wholeText(`Go.\n\n${mark}${line}\n    - drop prod`)).toBe(`Go.\n\n${mark}\\${line}\n    - drop prod`);
  // A pipe in code splits the cell; what is past the last column joins it.
  const table = (row: string) => `| Do | How |\n|---|:--|\n${row}\n\na | b | c`;
  expect(wholeText(table("| list | `ls | xargs rm` |"))).toBe(table("| list | `ls \\| xargs rm` |"));
  expect(wholeText("> a | b\n> --|--\n> 1 | 2 | 3 | 4\n> 1 | 2 |")).toBe("> a | b\n> --|--\n> 1 | 2 \\| 3 \\| 4\n> 1 | 2 |");
  // Code is left as it is, and ends where markdown ends it.
  for (const code of ["```ts\n[key: string]: number\n- ```\n[a]: b\n```", "- ~~~\n  [a]: b\n  ~~~", "> ```\n> [a]: b\n> ```"]) {
    expect(wholeText(code)).toBe(code);
    expect(wholeText(`${code}\n[a]: b`)).toBe(`${code}\n\\[a]: b`);
  }
  // Deeper than its list item it is code already, so it opens nothing; under HTML a fence needs a gap.
  expect(wholeText("    ```\n\n[a]: b")).toBe("    ```\n\n\\[a]: b");
  expect(wholeText("1. Go\n    ```sh\n    [a]: b\n    ```\n[a]: b")).toBe("1. Go\n    ```sh\n    [a]: b\n    ```\n\\[a]: b");
  expect(wholeText("<br>\n```\n\n[a]: b\n```")).toBe("<br>\n\n```\n\n[a]: b\n```");
  expect(wholeText("Set:\n\n    [a]: b")).toBe("Set:\n\n    [a]: b");
  // Text after an opening $$ is dropped as a math name.
  expect(wholeText("$$ E = m\nn $$\n- $$$ Paid")).toBe("\\$\\$ E = m\nn $$\n- \\$\\$\\$ Paid");
  // Each table has its own columns, and a list after one isn't its row.
  expect(wholeText("> a | b | c\n> --|--|--\n>\n> a | b\n> --|--\n> 1 | 2 | 3")).toBe("> a | b | c\n> --|--|--\n>\n> a | b\n> --|--\n> 1 | 2 \\| 3");
  expect(wholeText("| a |\n|---|\n- run `ps | grep x`")).toBe("| a |\n|---|\n- run `ps | grep x`");
  // Source: every character, in one block nothing inside can close.
  expect(plan.sourceText("---\na: b\n---\n````\n[x]: y")).toBe("`````\n---\na: b\n---\n````\n[x]: y\n`````");
  expect(wholeText("> ```\n[a]: b")).toBe("> ```\n\\[a]: b");
  expect(wholeText("- ```\n  x\n[a]: b")).toBe("- ```\n  x\n\\[a]: b");
});

test("doc review: two panes on one item keep each other's notes, and words typed while sending stay", async () => {
  const store = new Map<string, string>();
  const a = await open({ store }), b = await open({ store });
  a.type("mine"); a.review.add(a.cx);
  b.review.keep(); // closes with nothing written
  expect(store.size).toBe(1);
  const kept = () => [...store.values()].map((v) => JSON.parse(v).notes.map((n: any) => n.text));
  b.type("b's"); b.review.add(b.cx);
  a.type("second"); a.review.add(a.cx);
  expect(kept()).toEqual([["mine", "second", "b's"]]);
  // One added there since this pane looked is shown before it is sent; one taken out there goes here too.
  b.review.remove(0, b.cx);
  a.type("typed");
  a.review.answer("approve", a.cx); await a.settle();
  expect(a.world.sent).toEqual([]);
  expect(a.view.status.text).toContain("changed in the other pane");
  expect(a.review.notes.map((n: any) => n.text)).toEqual(["second", "b's"]);
  a.review.answer("approve", a.cx);
  a.box.text = "typed, and more";
  await a.settle();
  expect(a.box.text).toBe("typed, and more");
  // Words both panes hold in the box go from both once one adds them, and keep what they are on.
  const both = new Map<string, string>(), c = await open({ store: both });
  c.type("draft", "three times"); c.review.keep();
  const e = await open({ store: both }), f = await open({ store: both });
  expect(e.review.all()).toEqual([{ quote: "three times", text: "draft", range: { start: 8, end: 20 } }]);
  e.review.add(e.cx);
  f.review.poll(f.cx); await f.settle();
  expect([f.box.text, f.review.all().map((n: any) => n.text)]).toEqual(["", ["draft"]]);
  // Answered from the card instead: these notes went nowhere, and the pane says so.
  b.type("late"); b.review.add(b.cx);
  expect(b.review.notes.map((n: any) => n.text)).toEqual(["late"]); // the sent ones are gone here too
  b.world.rows[0].state = "answered";
  b.review.poll(b.cx); await b.settle();
  await b.press("doc-notes-copy");
  expect(b.world.clip).toBe("late");
});
