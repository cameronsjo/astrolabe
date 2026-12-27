// FORK(astrolabe-doc): the Doc pane on a review item (CAM-3220, docs/fork/review-items.md): what it
// sends, when it may, and that notes are never lost or cut without a word.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { loadMarks } from "./astrolabe-doc-marks-load.ts";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const plan = await import(new URL("plan.js", mods).href);
const versions = await import(new URL("versions.js", mods).href);
const changed = await import(new URL("changed.js", mods).href);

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

const TEXT = "# Plan\n\nRetry three times.";
const LIVE = [{ address: "t1", state: "live", labels: { review_dir: "/r" } }];
async function open({ state = "open", kind = "plan", terminals = LIVE, store = new Map<string, string>(), id = "plan-1", text = TEXT, disk = { text: null }, carried = [] }: any = {}) {
  const raw = await readFile(new URL("review.js", mods), "utf8");
  // Only what the file imports is in scope, as in the app: a missing import fails here too.
  const imported = new Set([...raw.matchAll(/^import \{([^}]*)\} from/gm)].flatMap((m) => m[1].split(",").map((n) => n.trim())));
  const rules = Object.fromEntries(Object.entries({ ...plan, ...versions, ...changed, changeRows: (await loadMarks({ div: el })).changeRows }).filter(([name]) => imported.has(name)));
  const source = inlineTokens(raw).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  const world: any = { rows: [{ folder: id, id, state, kind, raisedMs: Date.now() - 4 * 60000 }], more: false, sent: [], refuse: null, reads: 0, scans: [] };
  const box = { text: "" };
  const env = {
    div: el, icon: (_t: any, name: string) => name, spot: (e: any) => e, v_flex: el, h_flex: el, Input: { new: el },
    InputState: { new: () => ({ on() {}, value: () => box.text, set_value: (v: string) => { box.text = v; } }) },
    terminals: () => terminals,
    reviewItems: async (dir: string, waiting: boolean) => { world.scans.push([dir, waiting]); return { rows: world.rows, more: world.more }; },
    reviewFile: async () => { if (world.unreadable) throw new Error(world.unreadable); world.reads++; return { text, sha: "abc" }; },
    reviewAnswer: async (...a: any[]) => { if (world.refuse) throw new Error(world.refuse); world.sent.push(a); world.rows[0].state = "answered"; return null; },
    localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v), removeItem: (k: string) => store.delete(k) },
    appHome: () => "/app",
    readTextFile: async (p: string) => { world.path = p; return disk.text; },
    writeTextFile: async (_p: string, next: string, was: string | null) => { if (world.race) { disk.text = world.race; world.race = null; } if (was !== disk.text) throw new Error("stale"); disk.text = next; },
    ...rules,
  };
  const Review = new Function(...Object.keys(env), `${source}; return Review;`)(...Object.values(env));
  const tasks: Promise<any>[] = [];
  const cx: any = { notify() {}, timer: { every() {} }, spawn: (f: any) => { tasks.push(f(cx)); }, write_to_clipboard: (v: string) => { world.clip = v; } };
  const settle = async () => { while (tasks.length) await tasks.shift(); };
  const view: any = { file: `/r/${id}/plan.md`, asDrawn: (s: string) => s, setMode() {}, showReview: (...a: any[]) => { world.shown = a; }, selection: null, status: null, layout: "medium", button: (_t: any, id: string, text: string, _p: boolean, enabled: boolean, go: any) => { const b = el().id(id).child(text); return enabled ? b.on_click((_e: any, cx: any) => go(cx)) : b; } };
  const review = new Review(view, { dir: "/r", id }, `/r/${id}/plan.md`, carried);
  await review.read(cx);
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
  expect(wholeText(`a|b\n-|-\n${" ".repeat(20000)}x`).length).toBe(20009); // and quickly
  // Source: every character, in one block nothing inside can close.
  expect(plan.sourceText("---\na: b\n---\n````\n[x]: y")).toBe("`````\n---\na: b\n---\n````\n[x]: y\n`````");
  expect(plan.sourceText("\n".repeat(70000)).slice(0, 4)).toBe("```\n"); // more lines than a call takes arguments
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

// Plan versions (CAM-3221).
const V1 = "# Retry failed writes\n\n1. Retry three times.\n2. Log each failure.\n3. Add a test.\n";
const V2 = "# Retry failed writes\n\n1. Retry once after 50 ms.\n2. Log each failure.\n3. Add a test.\n4. Show a lasting failure.\n";

test("doc versions: a plan revises the one read before it, unless that one was approved or is about something else", () => {
  const { withRead, previousRead, parseRead, readText, DIRS_MAX, TEXT_MAX } = versions;
  const one = withRead([], "/r", { id: "plan-1", text: V1 });
  expect(previousRead(one, "/r", "plan-1", V1)).toBeNull(); // not a version of itself
  expect(previousRead(one, "/r", "plan-2", V2).id).toBe("plan-1");
  expect(previousRead(one, "/other", "plan-2", V2)).toBeNull();
  expect(previousRead(one, "/r", "plan-2", "# Rename the tabs\n\n1. Find them.\n")).toBeNull();
  // Another title, most of the lines: still the same plan.
  expect(previousRead(one, "/r", "plan-2", V2.replace("Retry failed writes", "Writes, again")).id).toBe("plan-1");
  expect(previousRead(withRead(one, "/r", { id: "plan-1", text: V1, choice: "approve", notes: [] }), "/r", "plan-2", V2)).toBeNull();
  // Reading v2 keeps v1 beside it, so opening v2 again still compares; v3 compares with v2.
  const two = withRead(one, "/r", { id: "plan-2", text: V2 });
  expect(previousRead(two, "/r", "plan-2", V2).id).toBe("plan-1");
  expect(previousRead(two, "/r", "plan-3", V2).id).toBe("plan-2");
  expect(withRead(two, "/r", { id: "plan-3", text: V2 })[0].reads.map((r: any) => r.id)).toEqual(["plan-2", "plan-3"]);
  // Reading an answered plan again keeps what was answered.
  const sent = withRead(one, "/r", { id: "plan-1", text: V1, choice: "feedback", notes: [{ text: "n" }] });
  expect(withRead(sent, "/r", { id: "plan-1", text: V1 })[0].reads[0]).toMatchObject({ choice: "feedback", notes: [{ text: "n" }] });
  // Bounded: folders, one plan's length, and the whole file.
  let many: any[] = [];
  for (let i = 0; i < DIRS_MAX + 5; i++) many = withRead(many, `/r${i}`, { id: "plan-1", text: V1 });
  expect([many.length, many[0].dir]).toEqual([DIRS_MAX, "/r5"]);
  expect(withRead(one, "/r", { id: "plan-2", text: "x".repeat(TEXT_MAX + 1) })).toEqual([]);
  let big: any[] = [];
  for (let i = 0; i < 6; i++) big = withRead(big, `/b${i}`, { id: "plan-1", text: "x".repeat(TEXT_MAX) });
  expect(readText(big).length).toBeLessThan(310000);
  expect(big.at(-1).dir).toBe("/b5");
  expect(parseRead(readText(two))[0].reads.length).toBe(2);
  for (const bad of [null, "", "nope", "[]", '{"dirs":[{"dir":1},{"dir":"/r","reads":[{"id":3}]}]}']) expect(parseRead(bad).flatMap((d: any) => d.reads)).toEqual([]);
});

test("doc versions: changed lines are marked by their place in the text, neighbors joined", () => {
  const { compare } = versions;
  const d = compare(V1, V2);
  expect(d.changes).toBe(2);
  expect(d.ranges.map((r: any) => V2.slice(r.start, r.end))).toEqual(["1. Retry once after 50 ms.", "4. Show a lasting failure."]);
  expect(compare("a", "a\n\nb\nc").ranges.map((r: any) => "a\n\nb\nc".slice(r.start, r.end))).toEqual(["b\nc"]);
  expect(compare(V1, V1).ranges).toEqual([]);
});

test("doc versions: a revised plan says what changed, shows it, and checks the notes sent before", async () => {
  const disk = { text: null };
  const first = await open({ text: V1, disk });
  expect(first.world.path).toBe("/app/astrolabe/plans-read.json");
  expect(find(first.review.strip({}), "doc-review-changes")).toBeUndefined();
  first.type("Once is enough.", "three times"); first.review.add(first.cx);
  first.type("Keep the log.", "Log each failure");
  await first.press("doc-review-back");
  const p = await open({ id: "plan-2", text: V2, disk });
  expect(p.strip()).toBe("Revised plan | 2 changes since you read it · 4 min | Show changes");
  expect(p.review.changes({})).toBeNull();
  find(p.review.strip({}), "doc-review-changes").click(null, p.cx);
  const text = words(p.review.changes({ ansi1: "#1", ansi2: "#2" }));
  expect(text).toContain("“three times” | Once is enough. | changed");
  expect(text).toContain("“Log each failure” | Keep the log. | still there");
  expect(text).toContain("1. Retry three times. | 1. Retry once after 50 ms.");
  expect(p.strip()).toContain("Show plan");
  // A newer plan offered meanwhile leaves the way back, and only that.
  p.review.next = { id: "plan-3", file: "/r/plan-3/plan.md" };
  expect(p.strip()).toEndWith("Show new plan | Show plan");
  find(p.review.strip({}), "doc-review-changes").click(null, p.cx);
  expect([p.review.changes({}), p.strip().endsWith("| Show new plan")]).toEqual([null, true]);
  p.review.next = null;
  find(p.review.strip({}), "doc-review-changes").click(null, p.cx);
  // Answering from there works as from the plan.
  await p.press("doc-review-go");
  expect(p.world.sent[0][3]).toEqual({ choice: "approve" });
  expect(JSON.parse(disk.text!).dirs[0].reads.map((r: any) => [r.id, r.choice])).toEqual([["plan-1", "feedback"], ["plan-2", "approve"]]);
});

test("doc versions: the pane offers the revised plan in the same tab, with notes that never went", async () => {
  const p = await open({ text: V1 });
  p.type("Keep the test.", "Add a test"); p.review.add(p.cx); p.type("And hurry.");
  p.world.rows = [{ folder: "plan-2", id: "plan-2", kind: "plan", state: "open", file: "/r/plan-2/plan.md", raisedMs: Date.now() }];
  p.review.poll(p.cx); await p.settle();
  expect(p.strip()).toContain("Show new plan");
  const press = async () => { find(p.review.strip({}), "doc-review-next").click(null, p.cx); await p.settle(); };
  // One that can't be read leaves the pane, and its notes, where they were.
  p.world.unreadable = "gone";
  await press();
  expect([p.world.shown, p.view.status.text, p.review.notes.length]).toEqual([undefined, "The new plan didn't open: gone", 1]);
  p.world.unreadable = null;
  // Nor does it take the place of a tab picked meanwhile.
  p.view.file = "/r/other.md"; await press(); expect(p.world.shown).toBeUndefined();
  p.view.file = "/r/plan-1/plan.md"; await press();
  const [shown] = p.world.shown;
  expect([shown.id, shown.file, shown.sha]).toEqual(["plan-2", "/r/plan-2/plan.md", "abc"]);
  const notes = [{ quote: "Add a test", text: "Keep the test." }, { text: "And hurry." }];
  expect(shown.notes.map(({ range, ...n }: any) => n)).toEqual(notes);
  const next = await open({ id: "plan-2", text: V2, carried: notes });
  const at = V2.indexOf("Add a test");
  expect(next.review.notes).toEqual([{ ...notes[0], range: { start: at, end: at + 10 } }, notes[1]]);
  // A note whose words are gone says so.
  const gone = await open({ id: "plan-2", text: V2, carried: [{ quote: "not in there", text: "x" }] });
  expect(words(gone.foot())).toContain("from the last version");
  // Words that are there twice aren't marked, and notes past the limit stay until the person drops one.
  const many = await open({ id: "plan-2", text: "again again", carried: [{ quote: "again", text: "x" }, ...Array.from({ length: 50 }, (_, i) => ({ text: `n${i}` }))] });
  expect([many.review.notes.length, many.review.notes[0].range]).toEqual([51, undefined]);
  many.review.answer("feedback", many.cx); await many.settle();
  expect([many.world.sent, many.view.status.text.includes("up to 50 notes")]).toEqual([[], true]);
  // While this plan still waits, no other is offered; another kind never is, nor an older plan.
  const waits = await open({ text: V1 });
  waits.world.rows.push({ folder: "plan-2", id: "plan-2", kind: "plan", state: "open", file: "/r/plan-2/plan.md", raisedMs: Date.now() });
  waits.review.poll(waits.cx); await waits.settle();
  expect(waits.review.next).toBeNull();
  const { newerPlan } = versions;
  expect(newerPlan([{ id: "s", kind: "slate", state: "open", file: "/f", raisedMs: 9 }, { id: "plan-0", kind: "plan", state: "open", file: "/f", raisedMs: 1 }], "plan-1", 5)).toBeNull();
});

test("doc versions: another pane writing at the same moment loses nothing", async () => {
  const disk = { text: null } as any;
  const p = await open({ text: V1, disk });
  p.world.race = versions.readText(versions.withRead([], "/elsewhere", { id: "plan-1", text: V1 }));
  p.type("a"); await p.press("doc-review-back");
  expect(JSON.parse(disk.text).dirs.map((d: any) => d.dir)).toEqual(["/elsewhere", "/r"]);
});

test("doc versions: a quote from Source with its marks still reads as there", async () => {
  const disk = { text: null } as any;
  const text = "# Plan\n\n## Steps\n\n- add retry\n- log it\n\n| Do | How |\n|---|---|\n| a | b |\n\nEnd.\n";
  const p = await open({ text, disk });
  for (const quote of ["- add retry\n- log it", "## Steps\n\n- add retry", "| Do | How |\n|---|---|\n| a | b |"]) { p.type("x", quote); p.review.add(p.cx); }
  p.type("x", text + "z".repeat(5000)); p.review.add(p.cx);
  await p.press("doc-review-back");
  expect(JSON.parse(disk.text).dirs[0].reads[0].notes.at(-1).quote.length).toBe(1000);
  expect(p.world.sent[0][3].notes[0].quote).toBe("- add retry - log it"); // one line in the answer
  const next = await open({ id: "plan-2", text: text.replace("End.", "The end."), disk });
  expect(next.review.fates.slice(0, 3)).toEqual(["still there", "still there", "still there"]);
});

test("doc versions: a stored note that isn't one is dropped", () => {
  const notes = [{ text: "a" }, { text: "b", quote: "q" }, { text: "c", quote: 5 }, { quote: "q" }, null];
  expect(versions.parseRead(JSON.stringify({ dirs: [{ dir: "/r", reads: [{ id: "plan-1", text: "t", notes }] }] }))[0].reads[0].notes).toEqual([{ text: "a" }, { text: "b", quote: "q" }]);
});

test("doc versions: a long quote is cut between characters and still reads as there", async () => {
  const disk = { text: null } as any;
  const long = "z".repeat(59) + "\u{1F600}" + "y".repeat(939) + "\u{1F600}" + "x".repeat(50); // a pair at each cut
  const p = await open({ text: `# Plan\n\n${long}\n\nEnd.\n`, disk });
  p.type("x", long);
  expect(words(p.foot())).toContain(`Note on “${"z".repeat(59)}\u{1F600}…”`);
  p.review.add(p.cx);
  await p.press("doc-review-back");
  const { quote } = JSON.parse(disk.text).dirs[0].reads[0].notes[0];
  expect([Array.from(quote).length, quote.endsWith("\u{1F600}"), quote.isWellFormed()]).toEqual([1000, true, true]);
  const next = await open({ id: "plan-2", text: `# Plan\n\n${long}\n\nThe end.\n`, disk });
  expect(next.review.fates).toEqual(["still there"]);
});

test("doc versions: a quote is found again past the markdown that doesn't draw", () => {
  const { noteFate } = plan;
  const text = "1. Wrap `write_state` in a **retry** loop.\n2. See [the log](https://x.test/a).\n";
  for (const quote of ["Wrap write_state in a retry loop.", "See the log", "retry loop.\nSee the log"]) expect(`${quote}: ${noteFate({ quote }, text)}`).toBe(`${quote}: still there`);
  expect(noteFate({ quote: "three times" }, text)).toBe("changed");
  for (const [quote, drawn] of [["How\nlist", "| Do | How |\n|---|---|\n| list | ls |"], ["list ls", "| Do | How |\n|---|---|\n| list | ls |"], ["a & b", "a &amp; b"], ["foo.bar", "foo\\.bar"], ["one\ntwo", "> one\n> two"]])
    expect(`${quote}: ${noteFate({ quote }, drawn)}`).toBe(`${quote}: still there`);
});

test("doc versions: the Changes view is bounded, and front matter counts as a change", async () => {
  const { changeLines, compare } = versions;
  const long = (w: string) => Array.from({ length: 1500 }, (_, i) => `${w} ${i}`).join("\n");
  const cut = changeLines(plan.foldSame(compare(long("a"), long("b")).rows), 600);
  expect([cut.lines.length, cut.more]).toEqual([600, true]);
  const disk = { text: null } as any;
  await open({ text: "---\nsteps:\n  - add a flag\n---\n# Go\n", disk });
  const p = await open({ id: "plan-2", text: "---\nsteps:\n  - drop the table\n---\n# Go\n", disk });
  expect(p.strip()).toContain("1 change since you read it");
  expect(plan.reviewStrip("open", { changes: "many", minutes: 4 })).toEqual({ level: "wait", title: "Revised plan", detail: "too long to compare · 4 min" });
  // A note's quote goes back to the plan from the Changes view.
  p.review.showing = true;
  const jumps: any[] = [];
  p.view.jumpTo = (offset: number, align: string) => { jumps.push([offset, align]); };
  p.review.jumpTo({ range: { start: 3, end: 5 } }, p.cx);
  expect([p.review.showing, jumps]).toEqual([false, [[3, "center"]]]);
});
