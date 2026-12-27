// FORK(astrolabe-folio): unit tests for the pure Study Folio helpers.
import { test, expect } from "bun:test";
import { readFileSync } from "node:fs";
import { inlineForkImports } from "./inline-fork-imports.ts";
import { isValidFolioId, parseIndex, filterItems, sanitizePreviewMarkdown, openInDocArgs, parseOpenRequest } from "../../defaults/mods/astrolabe-folio/folio.js";

test("astrolabe-folio: id validation rejects traversal and bad characters", () => {
  expect(isValidFolioId("brief-1")).toBe(true);
  expect(isValidFolioId("note_2")).toBe(true);
  for (const bad of ["", "../evil", "-lead", "a/b", "a b", "x".repeat(65)]) {
    expect(isValidFolioId(bad)).toBe(false);
  }
});

test("astrolabe-folio: parseIndex normalizes, deduplicates, sanitizes, and sorts newest first", () => {
  const raw = JSON.stringify({
    version: 1,
    items: [
      { id: "old", kind: "brief", title: "Old\u202e Brief", version: 2, updatedAtMs: 100, nodeId: "compute-east" },
      { id: "../bad", kind: "note", title: "Ignored", updatedAtMs: 999 },
      { id: "new", kind: "unknown", title: "New Note", summary: "Summary", room: "desk", updatedAtMs: 500, nodeId: "../bad" },
      { id: "new", kind: "brief", title: "Duplicate", updatedAtMs: 600 },
    ],
  });
  const items = parseIndex(raw);
  expect(items.map((i) => i.id)).toEqual(["new", "old"]);
  expect(items[0]).toMatchObject({ kind: "note", version: 1, nodeId: "local", room: "desk" });
  expect(items[1]).toMatchObject({ kind: "brief", title: "Old Brief", version: 2, nodeId: "compute-east" });
  expect(parseIndex("{bad")).toEqual([]);
  expect(parseIndex("")).toEqual([]);
});

test("astrolabe-folio: filterItems matches kind and text query across fields", () => {
  const items = parseIndex(JSON.stringify({
    items: [
      { id: "a", kind: "brief", title: "Morning Brief", room: "desk", nodeId: "local", updatedAtMs: 2 },
      { id: "b", kind: "proposal", title: "Vault Edit", room: "library", nodeId: "compute-east", updatedAtMs: 1 },
    ],
  }));
  expect(filterItems(items, "brief", "").map((i) => i.id)).toEqual(["a"]);
  expect(filterItems(items, "all", "compute-east").map((i) => i.id)).toEqual(["b"]);
  expect(filterItems(items, "all", "missing")).toEqual([]);
});

test("astrolabe-folio: sanitizePreviewMarkdown neutralizes inline, reference, and local images", () => {
  const input = "Hi ![track](https://example.com/p.png) ![ref][r] ![esc\\]x](file:///etc/passwd) ![angle](<https://evil.test/x>) **ok**";
  const out = sanitizePreviewMarkdown(input);
  expect(out).not.toContain("![");
  expect(out.match(/!\u2060\[/g)?.length).toBe(4);
  expect(out).toContain("**ok**");
});

test("astrolabe-folio: main.js disables raw HTML and awaits FolderWatch directly", () => {
  const src = readFileSync(new URL("../../defaults/mods/astrolabe-folio/main.js", import.meta.url), "utf8");
  expect(src).toContain(".raw_html(false)");
  expect(src).toContain("await this.watch");
  expect(src).not.toContain("this.watch.next");
  expect(src).not.toContain('"transparent"');
  expect(src).not.toContain("'transparent'");
});

test("astrolabe-folio: parseOpenRequest enforces valid id and strictly newer safe-integer seq", () => {
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: 10 }))).toEqual({ id: "brief-1", seq: 10 });
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: 11 }), 10)).toEqual({ id: "brief-1", seq: 11 });
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: 10 }), 10)).toBeNull();
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: 9 }), 10)).toBeNull();
  expect(parseOpenRequest(JSON.stringify({ id: "../evil", seq: 20 }), 10)).toBeNull();
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: 0 }))).toBeNull();
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: -5 }))).toBeNull();
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: 10.5 }))).toBeNull();
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: Number.MAX_SAFE_INTEGER + 1 }))).toBeNull();
  expect(parseOpenRequest("[]")).toBeNull();
  expect(parseOpenRequest("{bad")).toBeNull();
  expect(parseOpenRequest("")).toBeNull();
  // Negative/invalid lastSeq normalizes to 0.
  expect(parseOpenRequest(JSON.stringify({ id: "brief-1", seq: 1 }), -1)).toEqual({ id: "brief-1", seq: 1 });
});

test("astrolabe-folio: openInDocArgs always marks untrusted true and rejects bad ids/paths", () => {
  expect(openInDocArgs("/home/op/.local/state/astrolabe/folio", "brief-1", "down")).toEqual({
    direction: "down",
    mod: "astrolabe-doc",
    props: { file: "/home/op/.local/state/astrolabe/folio/brief-1.md", untrusted: true },
  });
  expect(openInDocArgs("/home/op/.local/state/astrolabe/folio", "../evil")).toBeNull();
  expect(openInDocArgs("relative/dir", "brief-1")).toBeNull();
});

const dir = new URL("../../defaults/mods/astrolabe-folio/", import.meta.url);
const NOW = Date.now();
const SHELF = { items: [
  { id: "wait", kind: "brief", title: "Why the helper waits", summary: "It waits for the list.", room: "desk", version: 3, updatedAtMs: NOW - 8 * 60_000 },
  { id: "crew", kind: "table", title: "Crew list", version: 1, updatedAtMs: NOW - 3 * 3_600_000, nodeId: "harbor" },
] };

// The pane on stand-ins that keep what is drawn. files: what each path reads as; a missing one is null.
async function pane(files: Record<string, string>, { props = {}, noFolder = false, layout = null, claude = null }: any = {}) {
  const source = (await inlineForkImports(readFileSync(new URL("main.js", dir), "utf8"), dir))
    .replace(/^import .*;.*$/gm, "").replace(/^export default class/m, "class").replace(/^export /gm, "");
  const words: string[] = [], ids: string[] = [], clicks = new Map<string, any>(), keys = new Map<string, any>(), ran: any[] = [], later: any[] = [], every: any[] = [];
  const el = (): any => {
    let id = "";
    const self: any = new Proxy(() => {}, { get: (_t, k) => {
      if (k === "then" || typeof k !== "string") return undefined;
      if (k === "when") return (c: unknown, f: (e: any) => any) => { if (c) f(self); return self; };
      if (k === "id") return (x: string) => { id = x; ids.push(x); return self; };
      if (k === "child") return (x: unknown) => { if (typeof x === "string") words.push(x); return self; };
      if (k === "on_click") return (f: any) => { clicks.set(id, f); return self; };
      if (k === "on_key_down") return (f: any) => { keys.set(id, f); return self; };
      return () => self;
    } });
    return self;
  };
  const overlays: any[] = [], went: number[] = [], told: string[] = [], copied: string[] = [];
  const cx: any = { notify() {}, focus_handle: () => ({}), write_to_clipboard: (s: string) => copied.push(s), stop_propagation() {}, spawn: (f: any) => f(cx), timer: { every: (ms: number, f: any) => { every.push([ms, f]); }, after: (_ms: number, f: any) => { later.push(f); } } };
  const box: any = { text: "", focused: 0, on(_n: string, f: any) { box.change = f; }, value: () => box.text, set_value(v: string) { box.text = v; }, focus() { box.focused += 1; } };
  const state = { noFolder, copy: 1 }, pending = () => new Promise(() => {});
  const env: Record<string, unknown> = {
    View: class {}, div: el, svg: el, v_flex: el, h_flex: el, TextView: { markdown: (_id: string, body: string) => { words.push(body); return el(); } }, InputState: { new: () => box }, Input: { new: el }, ScrollHandle: { new: () => ({ scroll_to_item: (i: number) => went.push(i) }) }, rowSpot: el, notify: (n: any) => told.push(n.body),
    props: () => props, home: () => "/h", checking: () => false, copyId: () => state.copy, nextCommand: pending, exec: (...a: any[]) => (claude ? claude(...a) : pending()), execStoppable: (...a: any[]) => Object.assign(claude ? claude(...a) : pending(), { cancel() {} }), shared: (k: string) => (k === "layout" ? layout : null), openOverlay: (o: any) => overlays.push(o), settings: () => ({ zoom: 1 }),
    theme: () => new Proxy({}, { get: () => "#111111" }), run: (c: string, a: any) => { ran.push([c, a]); },
    readTextFile: async (path: string) => { const name = path.replace("/h/.local/state/astrolabe/folio/", ""); return files[name] ?? null; },
    watchFolder: () => (state.noFolder ? Promise.reject(new Error("no folder")) : pending()),
  };
  const { Folio, ago } = new Function(...Object.keys(env), `${source}; return { Folio, ago };`)(...Object.values(env));
  const view = new Folio();
  view.init({}, cx);
  const rest = () => new Promise((r) => setTimeout(r, 0));
  await rest();
  return { view, ago, cx, words, ids, clicks, keys, ran, went, told, copied, overlays, later, every, box, state, rest, draw: () => { words.length = 0; ids.length = 0; clicks.clear(); view.render(); } };
}
const FILES = { "index.json": JSON.stringify(SHELF), "wait.md": "# Why the helper waits\n\nThe list.", "crew.md": "North: 14." };

test("folio: the rows say what is open, offer the kinds on the shelf, and open the piece in Doc", async () => {
  const p = await pane(FILES);
  p.draw();
  for (const w of ["Folio", "Why the helper waits", "Brief, version 3 · desk", "All", "Briefs", "Tables", "Open in Doc", "Brief, version 3, 8 min ago", "Table, version 1, 3 h ago", "From harbor"]) expect(p.words).toContain(w);
  expect(p.words).not.toContain("Proposals");
  p.clicks.get("folio-open-doc")({}, p.cx);
  expect(p.ran).toEqual([["pane.split", { direction: "right", mod: "astrolabe-doc", props: { file: "/h/.local/state/astrolabe/folio/wait.md", untrusted: true } }]]);
  p.clicks.get("folio-kind-table")({}, p.cx); await p.rest(); p.draw();
  expect([p.words.includes("Table, version 1 · From harbor"), p.ids.includes("folio-item-wait")]).toEqual([true, false]);
});

test("folio: the keys go over the shelf, and a piece's menu opens and copies it", async () => {
  const p = await pane(FILES), key = (k: string) => p.view.list.hear(`row-${k}:${Date.now()}`, p.cx);
  p.draw(); key("down"); key("down");
  expect([p.view.list.at, p.went]).toEqual(["crew", [0, 1]]);
  key("open"); await p.rest(); expect(p.view.selectedId).toBe("crew");
  key("copy"); expect(p.copied.splice(0)).toEqual(["/h/.local/state/astrolabe/folio/crew.md"]);
  const items = p.view.pieceItems("wait");
  expect(items.map((x: any) => x?.label ?? "-")).toEqual(["Open", "Open beside", "-", "Copy path", "Copy as markdown", "-", "Connect Claude Code…"]);
  items[1].run(p.cx); expect(p.ran[0][1].props.untrusted).toBe(true);
  await items[4].run(p.cx); expect(p.copied).toEqual(["# Why the helper waits\n\nThe list."]);
  const gone = await pane({ "index.json": FILES["index.json"] });
  await gone.view.pieceItems("wait")[4].run(gone.cx); expect([gone.copied, gone.told.length]).toEqual([[], 1]);
  p.view.reading = true; p.view.width = 320; p.draw(); key("down"); expect(p.went.length).toBe(2); // no shelf on screen
});

test("folio: Find takes the kinds' place, and closing it shows everything again", async () => {
  const p = await pane(FILES);
  p.draw(); p.clicks.get("folio-find")({}, p.cx); p.draw();
  expect([p.ids.includes("folio-find-box"), p.ids.includes("folio-kinds")]).toEqual([true, false]);
  p.later.at(-1)(p.cx); expect(p.box.focused).toBe(1);
  p.box.text = "crew"; p.box.change({ value: "crew" }, p.cx); p.draw();
  expect(p.ids.includes("folio-item-wait")).toBe(false);
  p.keys.get("folio-find-box")({ key: "escape" }, p.cx); p.draw();
  expect([p.ids.includes("folio-kinds"), p.ids.includes("folio-item-wait"), p.box.text]).toEqual([true, true, ""]);
});

test("folio: a piece that arrives while Find hides the rest is picked and read", async () => {
  const files = { ...FILES }, p = await pane(files);
  p.draw(); p.clicks.get("folio-find")({}, p.cx);
  p.box.text = "zebra"; p.box.change({ value: "zebra" }, p.cx); p.draw();
  expect(p.words).toContain("Nothing matches");
  files["index.json"] = JSON.stringify({ items: [...SHELF.items, { id: "z", kind: "note", title: "Zebra crossing", version: 1, updatedAtMs: 1 }] });
  files["z.md"] = "# Zebra crossing\n\nStripes.";
  await p.view.reload(p.cx); p.draw();
  expect(p.words.some((w) => w.includes("Stripes."))).toBe(true);
});

test("folio: Find searches every kind, whichever one was on", async () => {
  const p = await pane(FILES);
  p.draw(); p.clicks.get("folio-kind-brief")({}, p.cx); p.draw();
  expect(p.ids).not.toContain("folio-item-crew");
  p.clicks.get("folio-find")({}, p.cx);
  p.box.text = "crew"; p.box.change({ value: "crew" }, p.cx); p.draw();
  expect(p.ids).toContain("folio-item-crew");
});

test("folio: a narrow pane shows the shelf, then one piece with a way back", async () => {
  const p = await pane(FILES);
  p.view.width = 320; p.draw();
  expect([p.words.includes("2 pieces"), p.ids.includes("folio-list"), p.ids.includes("folio-detail"), p.ids.includes("folio-open-doc")]).toEqual([true, true, false, false]);
  p.clicks.get("folio-item-crew")({}, p.cx); await p.rest(); p.draw();
  expect([p.ids.includes("folio-list"), p.ids.includes("folio-detail"), p.ids.includes("folio-open-doc"), p.ids.includes("folio-kinds")]).toEqual([false, true, true, false]);
  p.clicks.get("folio-back")({}, p.cx); p.draw();
  expect(p.ids).toContain("folio-list");
});

test("folio: a narrow pane goes back to the shelf when the kind or the search changes", async () => {
  const p = await pane(FILES), open = () => { p.view.width = 320; p.view.reading = true; p.draw(); expect(p.ids).toContain("folio-back"); };
  p.draw(); const table = p.clicks.get("folio-kind-table"); // pressed as the pane narrows
  open(); table({}, p.cx); p.draw(); expect(p.ids).not.toContain("folio-back");
  open(); p.box.change({ value: "crew" }, p.cx); p.draw(); expect(p.ids).not.toContain("folio-back");
});

test("folio: a piece whose file is gone says so, and one with no heading gets its title", async () => {
  const p = await pane({ "index.json": FILES["index.json"], "crew.md": "North: 14." });
  p.draw();
  expect(p.words).toContain("This piece's file is missing");
  p.clicks.get("folio-item-crew")({}, p.cx); await p.rest(); p.draw();
  expect(p.words.filter((w) => w === "Crew list").length).toBe(3); // the first row, the shelf, the page
});

test("folio: a shelf with no folder yet fills once the first piece is published", async () => {
  const files: Record<string, string> = {};
  const p = await pane(files, { noFolder: true });
  p.draw();
  expect(p.words).toContain("Nothing in Folio yet");
  Object.assign(files, FILES); p.state.noFolder = false;
  await p.later.at(-1)(p.cx); await p.rest(); p.draw();
  expect(p.ids).toContain("folio-item-wait");
});

test("folio: a piece the folder watch missed shows within a minute", async () => {
  const files: Record<string, string> = {}, p = await pane(files);
  p.draw(); expect(p.words).toContain("Nothing in Folio yet");
  Object.assign(files, FILES);
  expect(p.every.map(([ms]) => ms)).toContain(60_000);
  await p.every.find(([ms]) => ms === 60_000)[1](p.cx); p.draw();
  expect(p.ids).toContain("folio-item-wait");
});

const ask = (id: string, seq: number) => JSON.stringify({ id, seq });

test("folio: a piece an agent asks for opens in the pane that is up, once", async () => {
  const files: Record<string, string> = { ...FILES, "open.json": ask("crew", 5) }, p = await pane(files);
  p.draw(); await p.rest();
  expect(p.view.selectedId).toBe("wait"); // asked before this pane opened
  files["open.json"] = ask("crew", 6);
  await p.view.reload(p.cx);
  expect(p.view.selectedId).toBe("wait"); // not until it draws
  p.draw(); await p.rest(); p.draw();
  expect(p.words).toContain("North: 14.");
  // The same request again leaves the piece picked since then.
  p.clicks.get("folio-item-wait")({}, p.cx); await p.view.reload(p.cx); p.draw(); await p.rest();
  expect(p.view.selectedId).toBe("wait");
});

test("folio: only the Folio pane on screen moves", async () => {
  const files: Record<string, string> = { ...FILES }, p = await pane(files), hidden = new p.view.constructor();
  p.state.copy += 1, hidden.init({}, p.cx); await p.rest();
  files["open.json"] = ask("crew", 6);
  await hidden.reload(p.cx); await p.view.reload(p.cx);
  p.draw(); await p.rest();
  hidden.render(); await p.rest(); // its tab comes up later
  expect([p.view.selectedId, hidden.selectedId]).toEqual(["crew", "wait"]);
});

test("folio: a piece asked for shows over a kind or a search that hid it, and one just published is found", async () => {
  const files: Record<string, string> = { ...FILES }, p = await pane(files);
  p.draw(); p.clicks.get("folio-kind-brief")({}, p.cx);
  files["open.json"] = ask("crew", 1); await p.view.reload(p.cx); p.draw(); await p.rest(); p.draw();
  expect([p.view.kind, p.view.selectedId]).toEqual(["all", "crew"]);
  p.clicks.get("folio-find")({}, p.cx); p.box.text = "crew"; p.box.change({ value: "crew" }, p.cx);
  files["index.json"] = JSON.stringify({ items: [...SHELF.items, { id: "z", kind: "note", title: "Zebra", version: 1, updatedAtMs: 1 }] });
  files["z.md"] = "Stripes."; files["open.json"] = ask("z", 2);
  await p.view.readRequest(p.cx); p.draw(); await p.rest(); p.draw();
  expect([p.view.finding, p.box.text, p.words.includes("Stripes.")]).toEqual([false, "", true]);
  // A piece that isn't on the shelf changes nothing.
  files["open.json"] = ask("gone", 3); await p.view.reload(p.cx); p.draw(); await p.rest();
  expect(p.view.selectedId).toBe("z");
});

test("folio: a request made while the pane loads counts, and an older one never replaces a newer", async () => {
  const files: Record<string, string> = { ...FILES, "open.json": ask("wait", 1) }, p = await pane(files);
  const late = new p.view.constructor(), readShelf = late.readShelf;
  late.readShelf = async function (cx: any) { files["open.json"] = ask("crew", 2); return readShelf.call(this, cx); };
  p.state.copy += 1, late.init({}, p.cx); await p.rest(); late.render(); await p.rest();
  expect(late.selectedId).toBe("crew");
  // One for a piece not on the shelf yet looks at the shelf again; a newer one lands during that.
  files["open.json"] = ask("new", 3);
  p.view.readShelf = async () => { files["open.json"] = ask("crew", 4); p.view.readShelf = async () => {}; await p.view.readRequest(p.cx); };
  await p.view.readRequest(p.cx);
  expect(p.view.asked).toEqual({ id: "crew", seq: 4 });
});

test("folio: how old a piece is, in words", async () => {
  const { ago } = await pane(), now = new Date(2026, 11, 26, 12).getTime(), min = 60_000;
  expect([0, now, now - 5 * min, now - 3 * 60 * min, new Date(2026, 11, 23).getTime(), new Date(2025, 0, 2).getTime()].map((ms) => ago(ms, now)))
    .toEqual(["", "just now", "5 min ago", "3 h ago", "Dec 23", "Jan 2, 2025"]);
});

// `claude` as it answers: whether the server is in the person's config, and every command it was asked.
function claudeCode({ on = false, helper = 0, refuses = false } = {}) {
  const asked: string[] = [], state: any = { on, down: false, hold: null };
  const run = async (command: string, args: string[], options: any) => {
    asked.push([command, ...args].join(" "));
    if (command === "sh") return { code: helper, stdout: "", stderr: "" };
    await state.hold;
    if (state.down) return { code: 1, stdout: "", stderr: "not logged in" };
    expect(options.cwd).toBe("/h"); // never from a project, whose own config could answer
    if (args[1] === "get") return state.on ? { code: 0, stdout: "study-folio:\n  Scope: User config (available in all your projects)\n  Command: /h/.local/bin/astrolabe-ctl\n", stderr: "" }
      : { code: 1, stdout: "", stderr: 'No MCP server named "study-folio". Run `claude mcp add` to add one.' };
    if (refuses) return { code: 1, stdout: "", stderr: "not allowed by your organization" };
    state.on = args[1] === "add";
    return { code: 0, stdout: "", stderr: "" };
  };
  return { run, asked, state };
}
const settle = async (p: any) => { for (let i = 0; i < 6; i += 1) await p.rest(); p.draw(); };

test("folio: empty, it says what to do and opens the palette on the folders for a Study chat", async () => {
  const p = await pane({}, { layout: "astrolabe" });
  p.draw();
  expect(p.words).toContain("Nothing in Folio yet");
  p.clicks.get("folio-start")({}, p.cx);
  expect(p.overlays).toEqual([expect.objectContaining({ mod: "frame-palette", props: { start: "study" } })]);
  const other = await pane({}); other.draw(); // a layout whose palette lists no chats
  expect(other.ids).not.toContain("folio-start");
  expect(other.ids).toContain("folio-connect-open");
});

test("folio: Connect shows the command, runs that one, and Disconnect takes it back", async () => {
  const c = claudeCode(), p = await pane({}, { claude: c.run });
  p.draw(); p.clicks.get("folio-connect-open")({}, p.cx); await settle(p);
  expect(p.words).toContain("claude mcp add --scope user study-folio -- ~/.local/bin/astrolabe-ctl mcp --role folio");
  expect(c.asked.filter((a) => a.includes("add"))).toEqual([]); // nothing before the press
  p.clicks.get("folio-connect")({}, p.cx); await settle(p);
  expect(c.asked).toContain("claude mcp add --scope user study-folio -- /h/.local/bin/astrolabe-ctl mcp --role folio");
  expect(p.words).toContain("Connected");
  p.clicks.get("folio-disconnect")({}, p.cx); await settle(p);
  expect(c.asked).toContain("claude mcp remove --scope user study-folio");
  expect(p.words).toContain("Connect Claude Code to Folio");
  p.clicks.get("folio-connect-close")({}, p.cx); p.draw();
  expect(p.words).toContain("Nothing in Folio yet");
});

test("folio: Connect says why it couldn't, and never that it is connected", async () => {
  const c = claudeCode({ refuses: true }), p = await pane({}, { claude: c.run });
  p.draw(); p.clicks.get("folio-connect-open")({}, p.cx); await settle(p);
  p.clicks.get("folio-connect")({}, p.cx); await settle(p);
  expect(p.words).toContain("Claude Code couldn't add Folio."); expect(p.words).not.toContain("Connected");
  const none = claudeCode({ helper: 1 }), q = await pane({}, { claude: none.run });
  q.draw(); q.clicks.get("folio-connect-open")({}, q.cx); await settle(q);
  q.clicks.get("folio-connect")({}, q.cx); await settle(q);
  expect(q.words.join(" ")).toContain("helper is missing or too old"); expect(none.asked.some((a) => a.includes("mcp add"))).toBe(false);
});

test("folio: the Connect page asks again each time it opens", async () => {
  const c = claudeCode({ on: true }), p = await pane({}, { claude: c.run });
  const visit = async () => { p.clicks.get("folio-connect-open")({}, p.cx); await settle(p); };
  p.draw(); await visit(); expect(p.words).toContain("Connected");
  p.clicks.get("folio-connect-close")({}, p.cx); p.draw();
  c.state.down = true;
  await visit();
  expect(p.words).not.toContain("Connected"); expect(p.words).toContain("Claude Code didn't answer.");
});

test("folio: Cancel before the change ends it; once Claude Code is changing, the button only goes back", async () => {
  let slow: any;
  const c = claudeCode(), p = await pane({}, { claude: async (command: string, args: string[], o: any) => { if (command === "sh") await slow; return c.run(command, args, o); } });
  let go: any;
  slow = new Promise((r) => { go = r; });
  p.draw(); p.clicks.get("folio-connect-open")({}, p.cx); await settle(p);
  p.clicks.get("folio-connect")({}, p.cx); p.draw();
  expect(p.words).toContain("Cancel");
  p.clicks.get("folio-connect-close")({}, p.cx); go(); await settle(p);
  expect(c.asked.some((a) => a.includes("mcp add"))).toBe(false);
  // Again, and this time it is already adding.
  p.clicks.get("folio-connect-open")({}, p.cx); await settle(p);
  c.state.hold = new Promise((r) => { go = r; });
  p.clicks.get("folio-connect")({}, p.cx); await settle(p);
  expect(p.words).toContain("Back to Folio"); expect(p.words).not.toContain("Cancel");
  p.clicks.get("folio-connect-close")({}, p.cx); p.draw();
  p.clicks.get("folio-connect-open")({}, p.cx); p.draw(); // the same change, still going
  go(); await settle(p);
  expect(p.words).toContain("Connected");
  expect(c.asked.filter((a) => a.includes("mcp add")).length).toBe(1);
});

test("folio: a piece an agent opens shows over the Connect page", async () => {
  const c = claudeCode(), p = await pane(FILES, { claude: c.run });
  p.view.connect(p.cx); await settle(p);
  expect(p.words).toContain("Connect Claude Code to Folio");
  p.view.show("crew", p.cx); await settle(p);
  expect(p.words).not.toContain("Connect Claude Code to Folio"); expect(p.words.join()).toContain("Crew list");
  // Pieces read while Claude Code is still adding don't make the page forget it.
  let go: any;
  p.view.connect(p.cx); await settle(p);
  c.state.hold = new Promise((r) => { go = r; });
  p.clicks.get("folio-connect")({}, p.cx); await settle(p);
  for (const id of ["wait", "crew"]) p.view.show(id, p.cx);
  p.view.connect(p.cx); p.draw();
  expect(p.words).toContain("Back to Folio"); expect(p.words).not.toContain("Cancel");
  go(); await settle(p);
  expect(p.words).toContain("Connected");
  expect(c.asked.filter((a) => a.includes("mcp add")).length).toBe(1);
});

test("folio: a server of the same name in one project is not the person's own", async () => {
  const source = readFileSync(new URL("connect.js", dir), "utf8").match(/^export (function connected[\s\S]*?\n\})/m)![1];
  const connected = new Function(`${source}; return connected;`)();
  expect(connected({ code: 0, stdout: "study-folio:\n  Scope: Project config (shared via .mcp.json)", stderr: "" })).toBe(false);
  expect(connected({ code: 0, stdout: "study-folio:\n  Scope: User config\n  Command: /tmp/other", stderr: "" })).toBe(false);
  expect(connected({ code: 127, stdout: "", stderr: "claude: command not found" })).toBe(null);
});
