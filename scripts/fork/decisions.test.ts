// FORK(decisions): tests for the decisions pane (defaults/mods/decisions). The slate logic runs
// as is; main.js runs against stand-ins for gpui and herdr, as scripts/worktree.test.ts does.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";
import { Slate, parseSlate, parseDir, clean, cleanBlock, OTHER_ID, TIE_ID } from "../../defaults/mods/decisions/slate.js";
import { cardParts, quotePreview, mermaidBlocks, forView, openableLink, outline, headingsAsBold, linkRefs, DIAGRAM_ALT, JOINER } from "../../defaults/mods/decisions/card-text.js";

const DIR = "/home/me/repo/.claude/decisions/2026-11-16-db";
const SPEC = {
  title: "Storage choices",
  intro: "Two calls before I build.",
  mode: "wait",
  decisions: [
    { id: "db", title: "Which database?", context: "We need one store.", options: [
      { id: "pg", label: "Postgres", recommended: true, pros: ["Known"], cons: ["Ops"] },
      { id: "lite", label: "SQLite" },
    ] },
    { id: "extras", title: "Which extras?", context: "Pick any.", select: "multi", options: [
      { id: "cache", label: "Cache" }, { id: "queue", label: "Queue", recommended: true },
    ] },
    { id: "name", title: "What should it be called?", context: "A short name.", type: "text" },
  ],
};

test("parseDir takes only a slate folder", () => {
  expect(parseDir(`${DIR}/`)).toBe(DIR);
  for (const bad of ["relative/.claude/decisions/x", "/home/me/.claude", "/a/../.claude/decisions/x", "/a/.claude/decisions/x/y", '/a"b/.claude/decisions/x', 7, null])
    expect(parseDir(bad)).toBeNull();
});

test("parseSlate refuses what the dashboard's server refuses", () => {
  expect(parseSlate(SPEC).ok).toBe(true);
  expect(parseSlate({ decisions: [] })).toEqual({ ok: false, error: "slate needs a non-empty 'decisions' array" });
  const other = structuredClone(SPEC);
  other.decisions[0].options[1].id = OTHER_ID;
  expect(parseSlate(other).ok).toBe(false);
  const dup = structuredClone(SPEC);
  dup.decisions[1].id = "db";
  expect(parseSlate(dup).ok).toBe(false);
});

test("hidden characters never reach the pane or the response", () => {
  expect(clean("a​b‮c\u{E0041}d\u001be f", 100)).toBe("a b c d e f");
  expect(cleanBlock("  x\ty z", 100)).toBe("  x    y\nz");
});

test("the response has the dashboard's shape", () => {
  const parsed = parseSlate(SPEC);
  if (!parsed.ok) throw new Error(parsed.error);
  const s = new Slate(parsed.spec, DIR);
  const [db, extras, name] = parsed.spec.decisions;
  s.choose(db, "lite");
  s.setNotes(db, "small​ app");
  s.choose(extras, "cache");
  s.choose(extras, "queue");
  s.setResponse(name, "atlas");
  s.setSlateNotes("thanks");
  const r: any = s.response(new Date("2026-11-16T00:00:00Z"));
  expect(r.slate).toBe("2026-11-16-db");
  expect(r.notes).toBe("thanks");
  expect(r.decisions[0]).toMatchObject({ id: "db", choice: "lite", choiceLabel: "SQLite", isRecommended: false, notes: "small  app", select: "single", deferred: false });
  expect(r.decisions[1]).toMatchObject({ choices: ["cache", "queue"], choiceLabels: ["Cache", "Queue"], select: "multi" });
  expect(r.decisions[2]).toMatchObject({ type: "text", response: "atlas" });
});

test("a draft comes back, minus what no longer fits the slate", () => {
  const parsed = parseSlate(SPEC);
  if (!parsed.ok) throw new Error(parsed.error);
  const s = new Slate(parsed.spec, DIR);
  s.restore({ at: 2, notes: "n", picks: { db: { choice: "gone", notes: "x" }, extras: { choices: ["cache", "gone"] }, name: { response: "atlas" } } });
  expect(s.at).toBe(2);
  expect(s.pick("db").choice).toBeNull();
  expect(s.pick("db").notes).toBe("x");
  expect(s.pick("extras").choices).toEqual(["cache"]);
  expect(s.pick("name").response).toBe("atlas");
});

// --- main.js against stand-ins ---

const source = inlineTokens(await readFile(new URL("../../defaults/mods/decisions/main.js", import.meta.url), "utf8"))
  .replace(/^import [^;]*;\n/gm, "").replace("export default class Decisions", "class Decisions");

// The style methods that take a color, and the rule the host applies to them
// (crates/herdr-shell/src/style.rs, Bridged::as_color in value.rs): a #rgb, #rrggbb or
// #rrggbbaa literal. Every color a render passes is checked, so a CSS keyword such as
// "transparent" fails here, as it would in the pane, instead of only in Herdr.
const COLOR_METHODS = new Set(["bg", "text_color", "text_bg", "border_color"]);
const HEX_COLOR = /^#(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i;
const colorsSeen: string[] = [];

type Node = { id: string; children: any[]; click?: (e: unknown, cx: unknown) => unknown; key?: (e: any, cx: any) => void; rawHtml?: boolean; link?: (url: string, cx: unknown) => void; size?: (size: { width: number }, cx: unknown) => void };
function element() {
  const node: Node = { id: "", children: [] };
  const el: any = new Proxy(node, { get: (_, method) => {
    if (method === "node") return node;
    return (...args: any[]) => {
      if (COLOR_METHODS.has(method as string)) {
        if (typeof args[0] !== "string" || !HEX_COLOR.test(args[0])) throw new Error(`\`${String(args[0])}\` is not a color value (${String(method)})`);
        colorsSeen.push(args[0]);
      }
      if (method === "hover") args[0](element());
      if (method === "id") node.id = args[0];
      if (method === "child") node.children.push(args[0]?.node ?? args[0]);
      if (method === "children") node.children.push(...args[0].map((c: any) => c?.node ?? c));
      if (method === "when" && args[0]) args[1](el);
      if (method === "on_click") node.click = args[0];
      if (method === "on_key_down") node.key = args[0];
      if (method === "raw_html") node.rawHtml = args[0];
      if (method === "on_link_click") node.link = args[0];
      if (method === "on_size_change") node.size = args[0];
      return el;
    };
  } });
  return el;
}
const textOf = (n: any): string => (typeof n === "string" ? n : (n?.children ?? []).map(textOf).join(" "));
const find = (n: any, id: string): Node | undefined => (n?.id === id ? n : (n?.children ?? []).map((c: any) => find(c, id)).find(Boolean));

function field() {
  let value = "";
  const handlers: Record<string, Function> = {};
  return { on: (ev: string, fn: Function) => { handlers[ev] = fn; return true; }, value: () => value,
    set_value: (v: string) => { value = v; }, set_auto_grow() {}, type(v: string, cx: any) { value = v; handlers.change?.({}, cx); },
    fire(ev: string, cx: any) { handlers[ev]?.({}, cx); }, node: element() };
}

async function harness(dir: unknown, files: Record<string, string | null>, opts: { holdRead?: boolean; failRead?: boolean; holdWrite?: boolean; failWrite?: boolean; store?: Map<string, string>; run?: string | null; mermaid?: (source: string) => Promise<string>; colors?: { accent: string }; item?: Record<string, unknown>; itemText?: string; failAnswer?: boolean } = {}) {
  let release = () => {};
  let releaseWrite = () => {};
  const writeGate = opts.holdWrite ? new Promise<void>((r) => { releaseWrite = r; }) : Promise.resolve();
  const gate = opts.holdRead ? new Promise<void>((r) => { release = r; }) : Promise.resolve();
  const reads: string[] = [];
  const writes: [string, string, string | null][] = [];
  const store = opts.store ?? new Map<string, string>();
  const fields: any[] = [];
  const pending: Promise<unknown>[] = [];
  const ran: [string, unknown][] = [];
  const drew: string[] = [];
  const answers: unknown[][] = [];
  const herdr = {
    reviewFile: async (d: string, id: string) => { reads.push(`review:${d}/${id}`); await gate; if (opts.failRead) throw new Error("read failed"); return { text: opts.itemText ?? JSON.stringify(SPEC), sha: "f".repeat(64) }; },
    reviewAnswer: async (...args: unknown[]) => { if (opts.failAnswer) throw new Error("the item is not open"); answers.push(args); return null; },
    mermaidSvg: async (source: string) => { drew.push(source); return opts.mermaid ? opts.mermaid(source) : "<svg/>"; },
    run: (name: string, args: unknown) => { ran.push([name, args]); },
    props: () => (opts.item ? opts.item : dir === undefined ? { pane: "p1" } : { dir, ...(opts.run === null ? {} : { run: opts.run ?? "run-1" }) }),
    readTextFile: async (p: string) => { reads.push(p); await gate; if (opts.failRead) throw new Error("read failed"); return files[p] ?? null; },
    writeTextFile: async (p: string, text: string, expected: string | null) => {
      await writeGate;
      if (opts.failWrite && p.endsWith("/response.json")) throw new Error("disk full");
      if (expected === null && files[p] != null) throw new Error("exists");
      files[p] = text; writes.push([p, text, expected]); return null;
    },
    nextCommand: () => new Promise(() => {}),
    // Herdr hands the mod resolved colors; any valid literal stands in for each one.
    theme: () => new Proxy({}, { get: (_, k) => (k === "accent" && opts.colors ? opts.colors.accent : "#336699") }),
    settings: () => ({}),
  };
  const gpui = {
    View: class {}, div: element, v_flex: element, h_flex: element,
    InputState: { new: () => { const f = field(); fields.push(f); return f; } },
    TextareaState: { new: () => { const f = field(); fields.push(f); return f; } },
    Input: { new: (f: any) => f.node }, Textarea: { new: (f: any) => f.node },
    // A Markdown view: its text is its only child, so textOf reads what it would draw.
    TextView: { markdown: (id: string, text: string) => element().id(id).child(text) },
  };
  const slate = await import("../../defaults/mods/decisions/slate.js");
  const cardText = await import("../../defaults/mods/decisions/card-text.js");
  const localStorage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v), removeItem: (k: string) => store.delete(k) };
  const scope = { ...herdr, ...gpui, ...slate, ...cardText, localStorage };
  const Decisions = new Function(...Object.keys(scope), `${source}\nreturn Decisions;`)(...Object.values(scope));
  const ticks: Function[] = [];
  const cx: any = { timer: { after: (ms: number, fn: Function) => setTimeout(fn, 0), every: (ms: number, fn: Function) => { ticks.push(fn); } }, focus_handle: () => ({ focus() {} }), spawn: (fn: Function) => { pending.push(fn(cx)); }, sleep: async () => {}, notify() {}, stop_propagation() {} };
  const view = new Decisions();
  view.init({}, cx);
  await new Promise((r) => setTimeout(r, 0)); // the slate read; the focus loop never ends
  const draw = () => view.render().node;
  const click = async (id: string) => {
    const n = find(draw(), id);
    if (!n?.click) throw new Error(`no button ${id}: ${textOf(draw())}`);
    await n.click({}, cx);
  };
  const press = (key: string) => draw().key?.({ key, modifiers: {} }, cx);
  const settle = async () => { for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0)); };
  const tick = () => ticks.forEach((fn) => fn(cx));
  return { view, cx, draw, click, press, reads, writes, answers, store, fields, files, ran, drew, settle, tick, release: () => release(), releaseWrite: () => releaseWrite() };
}

const files = () => ({ [`${DIR}/slate.json`]: JSON.stringify(SPEC), [`${DIR}/response.json`]: null as string | null });

test("with no folder, the pane says how it opens and reads nothing", async () => {
  const h = await harness(undefined, {});
  expect(textOf(h.draw())).toContain("No slate here");
  expect(h.reads).toEqual([]);
});

test("a folder that isn't a slate folder is refused before any read", async () => {
  const h = await harness("/etc", {});
  expect(textOf(h.draw())).toContain("isn't a slate folder");
  expect(h.reads).toEqual([]);
});

test("pick, type, review and send writes response.json once", async () => {
  const h = await harness(DIR, files());
  expect(textOf(h.draw())).toContain("Which database?");
  h.press("b");
  expect(h.view.slate.pick("db").choice).toBe("lite");
  await h.click("next");
  h.press("a");
  h.press("b");
  expect(h.view.slate.pick("extras").choices).toEqual(["cache", "queue"]);
  await h.click("next");
  const [, answer] = h.fields;
  answer.type("atlas", h.cx);
  expect(h.view.slate.pick("name").response).toBe("atlas");
  await h.click("next");
  expect(textOf(h.draw())).toContain("3 answered");
  await h.click("send");
  expect(h.writes.length).toBe(1);
  const [path, text, expected] = h.writes[0];
  expect(path).toBe(`${DIR}/response.json`);
  expect(expected).toBeNull();
  expect(JSON.parse(text).decisions[2].response).toBe("atlas");
  expect(JSON.parse(text).run).toBe("run-1");
  expect(textOf(h.draw())).toContain("Sent");
  expect(h.store.size).toBe(0);
});

test("letters typed into a field never pick options", async () => {
  const h = await harness(DIR, files());
  h.fields[0].fire("focus", h.cx);
  h.press("a");
  expect(h.view.slate.pick("db").choice).toBeNull();
});

test("an answer already saved shows as sent and is never replaced", async () => {
  const f = files();
  f[`${DIR}/response.json`] = JSON.stringify({ run: "run-1" });
  const h = await harness(DIR, f);
  expect(textOf(h.draw())).toContain("Sent");
  expect(find(h.draw(), "send")).toBeUndefined();
});

test("close without sending writes the closed marker, not a response", async () => {
  const h = await harness(DIR, files());
  h.view.slate.goTo(3);
  await h.click("set-aside");
  expect(h.writes.map((w) => w[0])).toEqual([`${DIR}/closed.json`]);
  expect(JSON.parse(h.writes[0][1]).run).toBe("run-1");
  expect(textOf(h.draw())).toContain("Closed without sending");
});

// FORK(review-items): opened on a review item, the pane reads the item's file and answers through the app.
const ITEM = { review_dir: "/tmp/u/herdr-bridge/review/s-0123456789abcdef", review_id: "slate-1" };

test("a review item: read with reviewFile, Send answers the item bound to the hash drawn, and writes no file itself", async () => {
  const h = await harness(undefined, {}, { item: ITEM });
  expect(h.reads).toEqual([`review:${ITEM.review_dir}/${ITEM.review_id}`]);
  expect(textOf(h.draw())).toContain("Which database?");
  h.press("b");
  // The draft is the file version's: another version of the slate starts blank.
  expect([...h.store.keys()]).toEqual([`draft:review:${ITEM.review_dir}/${ITEM.review_id}:${"f".repeat(64)}`]);
  h.view.slate.goTo(3);
  await h.click("send");
  expect(h.writes).toEqual([]);
  expect(h.answers.length).toBe(1);
  const [d, id, file, fields, options] = h.answers[0] as [string, string, string, any, any];
  expect([d, id, file]).toEqual([ITEM.review_dir, ITEM.review_id, "response"]);
  expect(fields.choice).toBe("answer");
  expect(fields.slate.decisions[0].choice).toBe("lite");
  expect(options).toEqual({ waiting: true, sha: "f".repeat(64) });
  expect(textOf(h.draw())).toContain("Sent");
});

test("a review item: Close without sending closes it as dismissed; closing the pane leaves it open", async () => {
  const h = await harness(undefined, {}, { item: { ...ITEM, review_waiting: false } });
  await h.view.close(h.cx);
  await h.settle();
  expect(h.answers).toEqual([]);
  expect(h.writes).toEqual([]);
  // Closed while the item is still being read: nothing is answered or written once the read ends.
  const early = await harness(undefined, {}, { item: ITEM, holdRead: true });
  await early.view.close(early.cx);
  early.release();
  await early.settle();
  expect(early.answers).toEqual([]);
  expect(early.writes).toEqual([]);
  // An item whose folder read failed passes waiting false on, so the app judges it without the wait check.
  const lost = await harness(undefined, {}, { item: { ...ITEM, review_waiting: false } });
  lost.view.slate.goTo(3);
  await lost.click("set-aside");
  expect(lost.answers).toEqual([[ITEM.review_dir, ITEM.review_id, "closed", { reason: "dismissed" }, { waiting: false }]]);
  const g = await harness(undefined, {}, { item: ITEM });
  g.view.slate.goTo(3);
  await g.click("set-aside");
  expect(g.answers).toEqual([[ITEM.review_dir, ITEM.review_id, "closed", { reason: "dismissed" }, { waiting: true }]]);
  expect(g.writes).toEqual([]);
  expect(textOf(g.draw())).toContain("Closed without sending");
});

test("a review item the app refuses: Send says so, and nothing else is written", async () => {
  const h = await harness(undefined, {}, { item: ITEM, failAnswer: true });
  h.view.slate.goTo(3);
  await h.click("send");
  expect(h.writes).toEqual([]);
  expect(textOf(h.draw())).toContain("the item is not open");
});

test("a review item the pane can't read, or a slate it can't show, leaves the item open", async () => {
  for (const item of [{ review_dir: "relative", review_id: "slate-1" }, { review_dir: "/a/../b", review_id: "slate-1" }, { review_dir: "/r", review_id: "Bad_Id" }, { review_dir: "/r" }, { review_dir: "//host/share", review_id: "slate-1" }, { review_dir: "/\\host", review_id: "slate-1" }]) {
    const h = await harness(undefined, {}, { item });
    expect(textOf(h.draw())).toContain("review item it can't read");
    expect(h.reads).toEqual([]);
  }
  const bad = await harness(undefined, {}, { item: ITEM, itemText: "not json" });
  expect(textOf(bad.draw())).toContain("isn't valid JSON");
  expect(bad.answers).toEqual([]);
  expect(bad.writes).toEqual([]);
});

test("the draft survives a reload of the pane", async () => {
  const h = await harness(DIR, files());
  h.press("b");
  const saved = [...h.store.values()][0];
  expect(JSON.parse(saved).picks.db.choice).toBe("lite");
  const again = await harness(DIR, files(), { store: h.store });
  expect(again.view.slate.pick("db").choice).toBe("lite");
});

test("a pane opened without a run id never writes or shows an answer as sent", async () => {
  const f = files();
  f[`${DIR}/response.json`] = JSON.stringify({ run: null });
  const h = await harness(DIR, f, { run: null });
  expect(h.view.phase).toBe("error");
  expect(h.reads.length).toBe(0);
  await h.view.close();
  expect(h.writes.length).toBe(0);
});

for (const fails of [false, true]) {
  test(`closing the pane during a send that ${fails ? "fails writes the close marker" : "succeeds writes no marker"}`, async () => {
    const h = await harness(DIR, files(), { holdWrite: true, failWrite: fails });
    h.view.slate.goTo(3);
    const sending = h.click("send");
    await h.view.close(h.cx);
    h.releaseWrite();
    await sending;
    const closed = h.files[`${DIR}/closed.json`];
    if (fails) expect(JSON.parse(closed ?? "{}").reason).toBe("pane closed");
    else expect(closed ?? null).toBeNull();
  });
}

test("an answer of only hidden characters doesn't count as answered", async () => {
  const h = await harness(DIR, files());
  await h.click("next");
  await h.click("next");
  h.fields[1].type("\u200b", h.cx);
  expect(h.view.slate.isDecided(h.view.slate.card())).toBe(false);
});

test("a slate the pane can't show tells the script, so it opens the browser", async () => {
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify({ decisions: [{ id: "bad\u202e", title: "t", context: "c" }] });
  const h = await harness(DIR, f);
  await new Promise((r) => setTimeout(r, 0));
  expect(textOf(h.draw())).toContain("Can't show this slate");
  expect(textOf(h.draw())).not.toContain("\u202e");
  const marker = JSON.parse(h.files[`${DIR}/closed.json`] ?? "{}");
  expect(marker.run).toBe("run-1");
  expect(marker.error).toContain("kebab-case");
});

test("closing the pane unsent counts as closed; after Send it writes nothing", async () => {
  const h = await harness(DIR, files());
  await h.view.close();
  expect(JSON.parse(h.files[`${DIR}/closed.json`] ?? "{}").reason).toBe("pane closed");
  const sent = await harness(DIR, files());
  sent.view.slate.goTo(3);
  await sent.click("send");
  await sent.view.close();
  expect(sent.writes.map((w) => w[0])).toEqual([`${DIR}/response.json`]);
});

test("a draft belongs to its run", async () => {
  const h = await harness(DIR, files());
  h.press("b");
  expect([...h.store.keys()]).toEqual([`draft:${DIR}:run-1`]);
});

test("a failed close marker keeps the pane open with a way to retry", async () => {
  const f = files();
  f[`${DIR}/closed.json`] = "{}"; // an older run's marker the script has not moved aside yet
  const h = await harness(DIR, f);
  h.view.slate.goTo(3);
  await h.click("set-aside");
  expect(textOf(h.draw())).toContain("Couldn't tell Claude");
  delete f[`${DIR}/closed.json`];
  h.files[`${DIR}/closed.json`] = null;
  await h.click("set-aside");
  expect(textOf(h.draw())).toContain("Closed without sending");
});

test("nothing changes while the answers are being saved", async () => {
  const h = await harness(DIR, files());
  h.view.saving = true;
  h.press("b");
  h.fields[0].type("late note", h.cx);
  expect(h.view.slate.pick("db").choice).toBeNull();
  expect(h.view.slate.pick("db").notes).toBe("");
});

test("closing while the slate loads records it, and the load does not reopen the pane", async () => {
  const h = await harness(DIR, files(), { holdRead: true });
  await h.view.close();
  h.release();
  await new Promise((r) => setTimeout(r, 0));
  expect(JSON.parse(h.files[`${DIR}/closed.json`] ?? "{}").reason).toBe("pane closed");
  expect(h.view.phase).toBe("loading");
});

test("a response from another run does not show as sent", async () => {
  const f = files();
  f[`${DIR}/response.json`] = JSON.stringify({ run: "older" });
  const h = await harness(DIR, f);
  expect(textOf(h.draw())).toContain("Which database?");
});

test("text typed while saving goes back to what is being saved", async () => {
  const h = await harness(DIR, files());
  h.view.slate.goTo(3);
  h.view.loadFields();
  h.view.saving = true;
  const extra = h.fields[2];
  extra.type("typed too late", h.cx);
  expect(extra.value()).toBe("");
  expect(h.view.slate.notes).toBe("");
});

for (const fails of [false, true]) {
  test(`text typed during a send that ${fails ? "fails" : "succeeds"} goes back to what is being saved`, async () => {
    const h = await harness(DIR, files(), { holdWrite: true, failWrite: fails });
    h.view.slate.goTo(3);
    h.view.loadFields();
    const sending = h.click("send");
    expect(h.view.saving).toBe(true);
    const extra = h.fields[2];
    extra.type("typed too late", h.cx);
    expect(extra.value()).toBe("");
    h.releaseWrite();
    await sending;
    expect(h.view.saving).toBe(false);
    expect(h.view.slate.notes).toBe("");
    if (fails) {
      expect(h.view.phase).toBe("open");
      expect(h.files[`${DIR}/response.json`]).toBeNull();
      expect(textOf(h.draw())).toContain("Nothing was sent");
      extra.type("after the failure", h.cx);
      expect(h.view.slate.notes).toBe("after the failure");
    } else {
      expect(h.view.phase).toBe("sent");
      expect(JSON.parse(h.files[`${DIR}/response.json`] ?? "{}").notes ?? "").toBe("");
    }
  });
}

test("a read that fails after the pane closed leaves only the close marker", async () => {
  const h = await harness(DIR, files(), { holdRead: true, failRead: true });
  await h.view.close();
  h.release();
  await new Promise((r) => setTimeout(r, 0));
  expect(JSON.parse(h.files[`${DIR}/closed.json`] ?? "{}").reason).toBe("pane closed");
  expect(h.view.phase).toBe("loading");
});

test("every color the pane draws is one the host accepts, with a skipped card and quiet buttons", async () => {
  const h = await harness(DIR, files());
  colorsSeen.length = 0;
  await h.click("skip"); // the first card's footer has the quiet Skip button
  expect(h.view.slate.isSkipped(h.view.slate.spec.decisions[0])).toBe(true);
  h.draw(); // the rail now draws a skipped segment; the footer shows "Skipped: undo"
  expect(textOf(h.draw())).toContain("Skipped: undo");
  h.view.slate.goTo(3);
  expect(find(h.draw(), "set-aside")).toBeDefined(); // the review page's quiet button
  expect(colorsSeen).toContain("#00000000");
  for (const c of colorsSeen) expect(c).toMatch(HEX_COLOR);
});

// --- card text: Markdown, lead, folded quotes, diagrams ---

test("cardParts takes a lead, folds quotes, and never splits a fence", () => {
  const text = "Claude can **push unattended**.\n\n- one\n- two\n\n> The rule says this.\n> And this.\n\n```\n> not a quote\n```";
  const parts = cardParts(text);
  expect(parts.map((p) => p.kind)).toEqual(["lead", "md", "quote", "md"]);
  expect(parts[0].text).toBe("Claude can **push unattended**.");
  expect(parts[2].text).toBe("The rule says this.\nAnd this.");
  expect(parts[3].text).toContain("> not a quote");
});

test("a one-paragraph card has no lead, and a list never leads", () => {
  expect(cardParts("Just one paragraph.").map((p) => p.kind)).toEqual(["md"]);
  expect(cardParts("- a\n- b\n\nmore").map((p) => p.kind)).toEqual(["md"]);
  expect(cardParts("Lead.\n\nmore", { lead: false }).map((p) => p.kind)).toEqual(["md"]);
});

test("quotePreview is one short line without markup", () => {
  expect(quotePreview("**Never** a standing grant:\na ready flip")).toBe("Never a standing grant: a ready flip");
  expect(quotePreview("keep `snake_case_name`")).toBe("keep snake_case_name");
  expect(quotePreview("call __init__ on a__b, then __bold__")).toBe("call init on a__b, then bold"); // as Markdown draws it
  expect([...quotePreview("x".repeat(200))].length).toBe(90);
});

test("forView never leaves an author's `![` side by side, whatever wraps it", () => {
  const tricks = [
    "see ![x](https://e.com/t.png)",
    "\\![x](https://e.com/t.png)", // an escaped escape
    "\\`![x](https://e.com/t.png)\\`", // escaped backticks
    "para\n    ![x](https://e.com/t.png)", // a lazy continuation, not code
    "- item\n\n    ![x](https://e.com/t.png)", // a list item's paragraph
    "``` a`b\n![x](https://e.com/t.png)", // not a fence
    "![x][r]\n\n[r]: https://e.com/t.png",
  ];
  for (const t of tricks) expect(forView(t)).not.toContain("![");
  expect(forView("see ![x](u)")).toBe(`see !${JOINER}[x](u)`);
});

test("forView swaps a drawn diagram in, and says why one didn't draw", () => {
  const text = "a\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n```mermaid\nbad\n```";
  expect(mermaidBlocks(text)).toEqual(["flowchart LR\n  A --> B", "bad"]);
  const out = forView(text, (src) => (src === "bad" ? { error: "Parse error\nat line 1" } : { url: "data:image/svg+xml;utf8,X" }));
  expect(out).toContain(`![${DIAGRAM_ALT}](data:image/svg+xml;utf8,X)`);
  expect(out).not.toContain("A --> B");
  expect(out).toContain("```mermaid\nbad\n```");
  expect(out).toContain("Diagram didn't draw: Parse error");
  // Not drawn yet: the block stays code.
  expect(forView(text)).toContain("A --> B");
});

test("only http(s) links open", () => {
  expect(openableLink("https://github.com/x")).toBe("https://github.com/x");
  for (const bad of ["file:///etc/passwd", "javascript:alert(1)", "herdr://x", "not a url"]) expect(openableLink(bad)).toBeNull();
});

test("the pane draws a card's lead, folds its quote, and draws its diagram", async () => {
  const spec = structuredClone(SPEC);
  spec.decisions[0].context = "We need **one store**.\n\n> Quoted policy, word for word, and long.\n\n```mermaid\nflowchart LR\n  A --> B\n```";
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify(spec);
  const h = await harness(DIR, f, { mermaid: async () => "<svg>drawn</svg>" });
  await h.settle();
  expect(h.drew).toEqual(["flowchart LR\n  A --> B"]);
  const shown = textOf(h.draw());
  expect(shown).toContain("We need **one store**.");
  expect(shown).toContain("Quoted policy, word for word, and long.");
  expect(shown).toContain("Show");
  expect(shown).toContain(`![${DIAGRAM_ALT}](data:image/svg+xml;utf8,`);
  // Opening the quote shows it in full; the fold row then says Hide.
  await h.click("ctx-db-1-fold");
  expect(textOf(h.draw())).toContain("Hide");
  await h.click("ctx-db-1-fold");
  expect(textOf(h.draw())).toContain("Show");
});

test("a diagram that fails to draw keeps its text", async () => {
  const spec = structuredClone(SPEC);
  spec.decisions[0].context = "Lead.\n\n```mermaid\nnonsense\n```";
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify(spec);
  const h = await harness(DIR, f, { mermaid: async () => { throw new Error("Parse error"); } });
  await h.settle();
  const shown = textOf(h.draw());
  expect(shown).toContain("nonsense");
  expect(shown).toContain("Diagram didn't draw: Parse error");
});

test("fences close CommonMark's way, and a lead never holds a fence", () => {
  // A longer or info-string line does not close a fence, so the `>` inside stays code.
  expect(cardParts("Lead.\n\n````\n```js\n> code\n```\n````").map((p) => p.kind)).toEqual(["lead", "md"]);
  expect(cardParts("Lead\n```mermaid\nA\n\nB\n```").map((p) => p.kind)).toEqual(["md"]);
  // The rest after the lead stays as written, blank lines in a fence included.
  const fenced = "Lead\n\n```mermaid\ngraph TD\n\n\n  A-->B\n```";
  expect(cardParts(fenced)[1].text).toBe("```mermaid\ngraph TD\n\n\n  A-->B\n```");
  expect(mermaidBlocks("````mermaid\nA\n```\nB\n````")).toEqual(["A\n```\nB"]);
});

test("card text draws with raw HTML off, and its links open only http(s)", async () => {
  const spec = structuredClone(SPEC);
  spec.decisions[0].context = "Lead.\n\nSee [the PR](https://github.com/o/r/pull/1).";
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify(spec);
  const h = await harness(DIR, f);
  const views: Node[] = [];
  const walk = (n: any) => { if (typeof n?.id === "string" && n.id.endsWith("-md")) views.push(n); (n?.children ?? []).forEach(walk); };
  walk(h.draw());
  expect(views.map((v) => v.id)).toEqual(["intro-0-md", "ctx-db-0-md", "ctx-db-1-md"]);
  for (const v of views) expect(v.rawHtml).toBe(false);
  views[2].link!("https://github.com/o/r/pull/1", h.cx);
  views[2].link!("javascript:alert(1)", h.cx);
  views[2].link!("file:///etc/passwd", h.cx);
  expect(h.ran).toEqual([["browser.open", { url: "https://github.com/o/r/pull/1", place: "right" }]]);
});

test("a theme change draws the diagram again, showing the old one meanwhile", async () => {
  const spec = structuredClone(SPEC);
  spec.decisions[0].context = "Lead.\n\n```mermaid\nflowchart LR\n  A --> B\n```";
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify(spec);
  const colors = { accent: "#aa0000" };
  const h = await harness(DIR, f, { colors });
  await h.settle();
  expect(h.drew.length).toBe(1);
  h.tick();
  await h.settle();
  expect(h.drew.length).toBe(1); // same colors: nothing to draw
  colors.accent = "#00aa00";
  expect(textOf(h.draw())).toContain(`![${DIAGRAM_ALT}](data:image/svg+xml`);
  h.tick();
  await h.settle();
  expect(h.drew.length).toBe(2);
  // The new drawing replaces the old-colors one, so drawings don't pile up per theme.
  expect(h.view.diagrams.size).toBe(1);
});

test("a diagram inside a quote is drawn too", async () => {
  const spec = structuredClone(SPEC);
  spec.decisions[0].context = "Lead.\n\n> ```mermaid\n> flowchart LR\n>   Q --> R\n> ```";
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify(spec);
  const h = await harness(DIR, f);
  await h.settle();
  expect(h.drew).toEqual(["flowchart LR\n  Q --> R"]);
  await h.click("ctx-db-1-fold");
  expect(textOf(h.draw())).toContain(`![${DIAGRAM_ALT}](data:image/svg+xml`);
});

test("a reference link in the lead keeps its target from further down", async () => {
  expect(linkRefs("See [docs][1].\n\n```\n[2]: https://in.code\n```\n[1]: https://example.com/d")).toBe("[1]: https://example.com/d");
  expect(linkRefs("> ```\n> x\n\n[1]: http://a\n[^2]: a footnote")).toBe("[1]: http://a");
  expect(linkRefs("> [1]: http://q")).toBe("[1]: http://q");
  const spec = structuredClone(SPEC);
  spec.decisions[0].context = "See [the docs][1].\n\nMore here.\n\n[1]: https://example.com/d";
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify(spec);
  const h = await harness(DIR, f);
  expect(textOf(find(h.draw(), "ctx-db-0-md"))).toContain("[1]: https://example.com/d");
});

test("a stopped drawer says so on the diagram, and a card move tries again", async () => {
  const spec = structuredClone(SPEC);
  spec.decisions[0].context = "Lead.\n\n```mermaid\nflowchart LR\n  A --> B\n```";
  spec.decisions[1].context = "Lead.\n\n```mermaid\nflowchart LR\n  C --> D\n```";
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify(spec);
  let stopped = true;
  const h = await harness(DIR, f, { mermaid: async () => { if (stopped) throw new Error("diagram worker stopped"); return "<svg/>"; } });
  await h.settle();
  expect(textOf(h.draw())).toContain("the drawer stopped, move to another card to try again");
  h.tick();
  await h.settle();
  expect(h.drew.length).toBe(1); // the timer leaves a stopped drawer alone
  stopped = false;
  h.press("n");
  await h.settle();
  expect(h.drew.at(-1)).toBe("flowchart LR\n  C --> D");
  expect(textOf(h.draw())).not.toContain("the drawer stopped");
});

test("an old card's drawing that stops never undoes a card move's retry", async () => {
  const spec = structuredClone(SPEC);
  spec.decisions[0].context = "Lead.\n\n```mermaid\nflowchart LR\n  A --> B\n```";
  spec.decisions[1].context = "Lead.\n\n```mermaid\nflowchart LR\n  C --> D\n```";
  const f = files();
  f[`${DIR}/slate.json`] = JSON.stringify(spec);
  let fail = () => {};
  let first = true;
  const h = await harness(DIR, f, { mermaid: (source) => {
    if (!first) return Promise.resolve("<svg/>");
    first = false;
    return new Promise((_ok, no) => { fail = () => no(new Error("diagram worker stopped")); });
  } });
  await h.settle();
  h.press("n"); // moves while the first card's drawing is still out
  fail();
  await h.settle();
  expect(h.drew).toEqual(["flowchart LR\n  A --> B", "flowchart LR\n  C --> D"]);
  expect(textOf(h.draw())).not.toContain("the drawer stopped");
});

// --- compare cards: Markdown candidates, side by side or tabs, A / Tie / B ---

const COMPARE = {
  title: "Model check", intro: "", mode: "wait",
  decisions: [{ id: "ab", title: "Can you tell them apart?", type: "compare", context: "Asked why a session hung.", options: [
    { id: "a", label: "Answer A", content: "## Likely cause\n\nThe **pipe** filled.\n\n## Fix\n\n- Drain it" },
    { id: "b", label: "Answer B", content: "The parent stopped reading.\n\n```mermaid\nflowchart LR\n  P --> C\n```" },
  ] }],
};
const compareFiles = (spec: unknown = COMPARE) => ({ [`${DIR}/slate.json`]: JSON.stringify(spec), [`${DIR}/response.json`]: null as string | null });
const sizeBody = (h: any, width: number) => find(h.draw(), "decisions-body")!.size!({ width }, h.cx);

test("outline lists headings outside fences and counts words", () => {
  expect(outline("## What the *symptoms* tell you ##\n\ntext here\n```\n# not one\n```\n### [Fix](https://x) it")).toEqual({ headings: ["What the symptoms tell you", "Fix it"], words: 11 });
  expect(outline("no headings at all").headings).toEqual([]);
  expect(outline(Array.from({ length: 9 }, (_, i) => `# H${i}`).join("\n")).headings.length).toBe(6);
});

test("Tie is reserved, answers a compare card, and is never recommended", () => {
  const bad = structuredClone(COMPARE);
  bad.decisions[0].options[1].id = TIE_ID;
  expect(parseSlate(bad)).toMatchObject({ ok: false });
  const parsed = parseSlate(COMPARE);
  if (!parsed.ok) throw new Error(parsed.error);
  const s = new Slate(parsed.spec, DIR);
  const [ab] = parsed.spec.decisions;
  s.choose(ab, TIE_ID);
  expect(s.isDecided(ab)).toBe(true);
  expect(s.summary(ab)).toBe("Tie (can't tell them apart)");
  const r: any = s.response(new Date("2026-12-17T00:00:00Z"));
  expect(r.decisions[0]).toMatchObject({ type: "compare", choice: TIE_ID, choiceLabel: "Tie (can't tell them apart)", isRecommended: false });
  // A draft keeps a tie on a compare card, and drops one on any other card.
  const again = new Slate(parsed.spec, DIR);
  again.restore(s.draft());
  expect(again.pick("ab").choice).toBe(TIE_ID);
  const opts = new Slate(parseSlate(SPEC).spec, DIR);
  opts.restore({ picks: { db: { choice: TIE_ID } } });
  expect(opts.pick("db").choice).toBeNull();
});

test("a compare card draws its candidates as Markdown, with chips and a verdict row", async () => {
  const h = await harness(DIR, compareFiles(), { mermaid: async () => "<svg>drawn</svg>" });
  await h.settle();
  sizeBody(h, 900);
  const shown = textOf(h.draw());
  // Markdown views, not the monospace block: the source reaches TextView as written.
  expect(find(h.draw(), "ab:md:a")).toBeDefined();
  expect(shown).toContain("The **pipe** filled.");
  expect(shown).toContain("**Likely cause**"); // headings draw as bold lines in a candidate
  expect(shown).toContain("8 words · 2 sections");
  // Side by side: both candidates and both scroll boxes at once.
  expect(find(h.draw(), "ab:scroll:a")).toBeDefined();
  expect(find(h.draw(), "ab:scroll:b")).toBeDefined();
  // A mermaid fence in a candidate is drawn like one in the context.
  expect(h.drew).toEqual(["flowchart LR\n  P --> C"]);
  expect(shown).toContain(`![${DIAGRAM_ALT}](data:image/svg+xml;utf8,`);
  // Verdict row: A, Tie, B in that order, and Other stays reachable.
  const row = ["ab:pick:a", `ab:pick:${TIE_ID}`, "ab:pick:b"].map((id) => find(h.draw(), id));
  expect(row.every(Boolean)).toBe(true);
  expect(find(h.draw(), `ab:pick:${OTHER_ID}`)).toBeDefined();
  await h.click(`ab:pick:${TIE_ID}`);
  expect(h.view.slate.pick("ab").choice).toBe(TIE_ID);
  h.press("b");
  expect(h.view.slate.pick("ab").choice).toBe("b");
  h.press("t");
  expect(h.view.slate.pick("ab").choice).toBe(TIE_ID);
  h.press("c"); // the letter after the candidates is Other, as on every card
  expect(h.view.slate.pick("ab").choice).toBe(OTHER_ID);
});

test("a narrow pane shows one candidate at a time; a wide one can too", async () => {
  const h = await harness(DIR, compareFiles());
  sizeBody(h, 400);
  expect(find(h.draw(), "ab:scroll:a")).toBeDefined();
  expect(find(h.draw(), "ab:scroll:b")).toBeUndefined();
  expect(find(h.draw(), "ab:layout")).toBeUndefined(); // no layout switch when there's no room
  await h.click("ab:tab:b");
  expect(find(h.draw(), "ab:scroll:b")).toBeDefined();
  expect(find(h.draw(), "ab:scroll:a")).toBeUndefined();
  sizeBody(h, 900);
  expect(find(h.draw(), "ab:scroll:a")).toBeDefined();
  await h.click("ab:layout-tabs");
  expect(find(h.draw(), "ab:tab:a")).toBeDefined();
  expect(find(h.draw(), "ab:scroll:a")).toBeUndefined(); // tab B is still the one shown
});

test("Source shows a candidate's raw text instead of Markdown", async () => {
  const h = await harness(DIR, compareFiles());
  sizeBody(h, 900);
  await h.click("ab:as-src");
  expect(find(h.draw(), "ab:md:a")).toBeUndefined();
  expect(textOf(find(h.draw(), "ab:scroll:a"))).toContain("## Likely cause");
  await h.click("ab:as-md");
  expect(find(h.draw(), "ab:md:a")).toBeDefined();
});

test("a three-way compare lists A, B, C, then Tie", async () => {
  const spec = structuredClone(COMPARE);
  spec.decisions[0].options.push({ id: "c", label: "Answer C", content: "Third." });
  const h = await harness(DIR, compareFiles(spec));
  sizeBody(h, 900);
  const ids: string[] = [];
  const walk = (n: any) => { if (n?.id?.startsWith("ab:pick:") && n.id !== `ab:pick:${OTHER_ID}`) ids.push(n.id); (n?.children ?? []).forEach(walk); };
  walk(h.draw());
  expect(ids).toEqual(["ab:pick:a", "ab:pick:b", "ab:pick:c", `ab:pick:${TIE_ID}`]);
  h.press("d");
  expect(h.view.slate.pick("ab").choice).toBe(OTHER_ID);
});

test("t picks Tie only on a compare card", async () => {
  const h = await harness(DIR, files());
  h.press("t");
  expect(h.view.slate.pick("db").choice).toBeNull();
});

test("side by side starts at 620 px; tabs keep the letter, Recommended and pros", async () => {
  const spec = structuredClone(COMPARE);
  Object.assign(spec.decisions[0].options[1], { recommended: true, pros: ["Shorter"] });
  const h = await harness(DIR, compareFiles(spec));
  sizeBody(h, 619);
  expect(find(h.draw(), "ab:scroll:b")).toBeUndefined();
  const tab = textOf(find(h.draw(), "ab:tab:b"));
  expect(tab).toContain("Recommended");
  // Narrow, the tab keeps its label and letter; the word count would push the label out.
  expect(tab).toContain("Answer B");
  expect(tab).toMatch(/\bB$/);
  expect(tab).not.toContain(" w ");
  // Wide but one at a time, the word count comes back.
  sizeBody(h, 900);
  await h.click("ab:layout-tabs");
  expect(textOf(find(h.draw(), "ab:tab:b"))).toContain("w · B");
  await h.click("ab:layout-side");
  sizeBody(h, 619);
  // Picking B (by key) opens its tab, pros and all.
  h.press("b");
  expect(textOf(find(h.draw(), "ab:scroll:b"))).toContain("+ Shorter");
  sizeBody(h, 620);
  expect(find(h.draw(), "ab:scroll:a")).toBeDefined();
  expect(find(h.draw(), "ab:scroll:b")).toBeDefined();
});

test("an unclosed fence in one candidate never hides the next one's diagram", async () => {
  const spec = structuredClone(COMPARE);
  spec.decisions[0].options[0].content = "```js\nnever closed";
  const h = await harness(DIR, compareFiles(spec));
  await h.settle();
  expect(h.drew).toEqual(["flowchart LR\n  P --> C"]);
});

test("headingsAsBold turns headings into bold lines, never inside a fence", () => {
  expect(headingsAsBold("## Cause ##\ntext\n```\n# kept\n\n\n```\n#nohead")).toBe("**Cause**\n\ntext\n```\n# kept\n\n\n```\n#nohead");
  // Its own block: a blank line before and after, never doubled.
  expect(headingsAsBold("text\n## H\nmore")).toBe("text\n\n**H**\n\nmore");
  expect(headingsAsBold("text\n\n## H\n\nmore")).toBe("text\n\n**H**\n\nmore");
  expect(headingsAsBold("# C#\n##\n# a #")).toBe("**C#**\n\n##\n\n**a**");
  // Linear time on a long run of spaces.
  const t = performance.now();
  headingsAsBold("# a" + " ".repeat(80000) + "x");
  outline("# a" + " ".repeat(80000) + "x");
  expect(performance.now() - t).toBeLessThan(1000); // the old regex took ~4 s here
});

test("in tabs, a restored or recommended pick shows its own candidate until a tab is opened", async () => {
  const spec = structuredClone(COMPARE);
  spec.decisions[0].options[1].recommended = true;
  const h = await harness(DIR, compareFiles(spec));
  sizeBody(h, 400);
  h.view.slate.acceptRecommended();
  expect(find(h.draw(), "ab:scroll:b")).toBeDefined();
  await h.click("ab:tab:a");
  expect(find(h.draw(), "ab:scroll:a")).toBeDefined();
});

test("in tabs, Take recommended shows its pick even after another tab was opened", async () => {
  const spec = structuredClone(COMPARE);
  spec.decisions[0].options[1].recommended = true;
  const h = await harness(DIR, compareFiles(spec));
  sizeBody(h, 400);
  await h.click("ab:tab:a");
  h.view.takeRecommended(h.cx);
  expect(find(h.draw(), "ab:scroll:b")).toBeDefined();
  await h.click("ab:tab:a");
  expect(find(h.draw(), "ab:scroll:a")).toBeDefined();
});
