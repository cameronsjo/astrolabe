// FORK(astrolabe-doc-picker): the "Open a doc" list (defaults/mods/astrolabe-doc/picker.js): its shell
// commands on real files, its rules, and the keys. Pictures come from the render tests.
import { afterAll, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inlineForkImports } from "./inline-fork-imports.ts";

const dir = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const root = mkdtempSync(join(tmpdir(), "docs-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));
const session = "0b1c2d3e-0000-4000-8000-000000000001", transcript = join(root, "projects/work", `${session}.jsonl`);
const now = Math.floor(Date.now() / 1000), day = 86400;
const put = (path: string, text: string, age: number) => {
  const file = join(root, path);
  mkdirSync(join(file, ".."), { recursive: true });
  writeFileSync(file, text); utimesSync(file, now - age, now - age);
  return file;
};
const wrote = put("work/plans/retry.md", "# Retry *failed* `calls` [here](https://example.com)\n\nBody\n", 120);
const read = put("work/guide.md", "---\ntitle: \"The guide\"\n---\n\n# Another heading\n", day);
const plain = put("work/notes/no-heading.md", "```sh\n# not a heading\n```\nWords.\n", 3 * day);
put("work/node_modules/x/readme.md", "# Not listed\n", 0);
const outside = put("elsewhere/idea.md", "# An idea\r\n", 9 * day);
const kept = put("app/astrolabe/docs-read.json", JSON.stringify({ v: 1, docs: [{ key: `:${read}`, text: "older words" }, { key: `:${outside}`, text: "# An idea\r\n" }] }), 0);
const line = (name: string, path: string, type = "assistant") => JSON.stringify({ type, message: { content: [{ type: "tool_use", name, input: { file_path: path } }] } });
put(`projects/work/${session}.jsonl`, [line("Write", wrote), line("Read", plain), line("Edit", join(root, "work/gone.md")), line("Write", outside, "user"), line("Edit", wrote)].join("\n"), 0);

const el = (words: string[]): any => { const self: any = new Proxy(() => {}, { get: (_t, k) => {
  if (k === "then" || typeof k !== "string") return undefined;
  if (k === "when") return (c: unknown, f: any) => { if (c) f(self); return self; };
  if (k === "child") return (x: unknown) => { if (typeof x === "string") words.push(x); return self; };
  return () => self;
} }); return self; };

let scrolled = -1;
const words: string[] = [];
const ran: any[] = [];
async function module(exec: any = run, homeAt = "/home/none") {
  const source = (await inlineForkImports((await readFile(new URL("picker.js", dir), "utf8")).replace(/^import .* from "\.\/doc\.js";\n/m, ""), dir)).replace(/^import [^;]*;.*$/gm, "").replace(/^export /gm, "");
  const { clean, journalsOf, onShelf, recentDocs, shown, tilde } = await import(new URL("doc.js", dir).href);
  const env: Record<string, unknown> = {
    clean, journalsOf, onShelf, recentDocs, shown, tilde,
    div: () => el(words), h_flex: () => el(words), v_flex: () => el(words), svg: () => el(words), Input: { new: () => el(words) }, Scrollbar: {},
    InputState: { new: () => ({ on() {}, value: () => "", set_value() {} }) }, ScrollHandle: { new: () => ({ scroll_to_item(i: number) { scrolled = i; } }) },
    appHome: () => join(root, "app"), home: () => homeAt, run: (c: string, a: any) => { ran.push([c, a]); }, checking: () => false, shared: () => null, settings: () => ({}), theme: () => ({}), props: () => ({}), nextCommand: () => new Promise(() => {}),
    readTextFile: (p: string) => readFile(p, "utf8"), terminals: () => [{ address: "t1", labels: { transcript_path: transcript } }],
    copyId: () => "c1", exec: (cmd: string, args: string[]) => exec(cmd, args), execStoppable: (cmd: string, args: string[]) => Object.assign(exec(cmd, args), { cancel() {} }), hostname: () => "", setShared() {}, writeTextFile: async () => {},
  };
  return new Function(...Object.keys(env), `${source}; return { Picker, sections, found, ago, plainTitle, writtenOf, titlesOf, ABOUT };`)(...Object.values(env)) as any;
}

const run = async (cmd: string, args: string[]) => {
  const p = Bun.spawn([cmd, ...args], { stdout: "pipe", stderr: "pipe" });
  return { stdout: await new Response(p.stdout).text(), stderr: await new Response(p.stderr).text(), code: await p.exited };
};
const cx: any = { notify() {}, sleep: async () => {}, spawn: (f: any) => { f(cx); }, stop_propagation() {} };
// The list is there and what changed was looked at: the last step of a look replaces `changed`.
const settled = async (p: any) => { const was = p.changed; for (let i = 0; i < 400 && (p.reads.busy() || p.changed === was); i++) await Bun.sleep(5); };

test.skipIf(process.platform === "win32")("picker: titles, this session's docs first, then the ones read, with what is new and what changed", async () => {
  const { Picker, sections } = await module();
  const opened: string[] = [];
  const view: any = { folder: join(root, "work"), on: null, agent: "t1", file: null, layout: "wide", open: (f: string) => opened.push(f), stopPicking() { this.stopped = true; } };
  const p = new Picker(view, (text: string) => ({ plain: text, props: [] }), (text: string) => text);
  p.start(cx); await settled(p);
  expect(p.docs.map((d: any) => [d.title, d.where])).toEqual([["Retry failed calls here", "plans"], ["The guide", join(root, "work")], [null, "notes"]]);
  // Only what a Write or Edit named, and only if it is still there.
  expect(p.wrote.map((d: any) => [d.file, d.isNew])).toEqual([[wrote, true]]);
  // The last one opened first, from outside the folder too.
  expect(p.read.map((d: any) => [d.title, p.changed.has(d.file)])).toEqual([["An idea", false], ["The guide", true]]);
  expect(p.rows().map((s: any) => [s.head, s.docs.length])).toEqual([["This session wrote", 1], ["You read lately", 2], ["Changed lately", 1]]);
  p.key({ key: "down" }, cx); p.key({ key: "down" }, cx); p.go(cx);
  expect(scrolled).toBe(4); // heads count: wrote, its doc, read, its two
  expect(opened).toEqual([read]);
  for (let i = 0; i < 9; i++) p.key({ key: "down" }, cx);
  expect(p.at).toBe(3);
  words.length = 0; p.draw({});
  for (const w of ["Retry failed calls here", "New", "Changed since", "2m ago", "1d ago", "no-heading.md", "All 3 docs, by folder"]) expect(words).toContain(w);
  p.query = "retry"; words.length = 0; p.draw({}); expect(words).toContain("New");
  // A search looks everywhere, by title, name or folder.
  p.query = "note head"; expect(p.rows()[0].docs.map((d: any) => d.file)).toEqual([plain]);
  p.query = "idea"; expect(p.rows()[0].docs.map((d: any) => d.file)).toEqual([outside]);
  p.query = "zzz"; words.length = 0; p.draw({}); expect(words).toContain('No doc has "zzz" in its name or title.');
  p.query = ""; p.all = true;
  expect(p.rows().map((s: any) => s.head)).toEqual([join(root, "work"), "notes", "plans"]);
  // Escape goes back only when there is a doc to go back to.
  p.key({ key: "escape" }, cx); expect(view.stopped).toBeUndefined();
  view.file = read; p.key({ key: "escape" }, cx); expect(view.stopped).toBe(true);
  expect(sections({ docs: p.docs, wrote: [], read: [], query: "", all: false, folder: "" }).map((s: any) => s.head)).toEqual(["Newest first"]);
});

test("picker: a title is plain words, and a time is short", async () => {
  const { plainTitle, ago, writtenOf } = await module();
  expect(plainTitle("# A **bold** [link](x) with `code` <b>tag</b> ##")).toBe("A bold link with code tag");
  expect(plainTitle("title: 'Quoted\u202e'")).toBe("Quoted");
  expect(plainTitle(`# ${"long ".repeat(60)}`).length).toBe(120);
  const at = Date.UTC(2026, 11, 26, 12), s = at / 1000;
  expect([10, 300, 7200, 30 * 3600, 4 * day].map((n) => ago((s - n) * 1000, at))).toEqual(["just now", "5m ago", "2h ago", "1d ago", "4d ago"]);
  expect(writtenOf('"file_path":"/a.md"\n"file_path":"/b.md"\n"file_path":"/a.md"\n')).toEqual(["/a.md", "/b.md"]);
});

test.skipIf(process.platform === "win32")("picker: another folder never shows the last one's docs, and a home folder is not walked", async () => {
  let open = () => {};
  const gate = new Promise<void>((done) => { open = done; }), asked: string[] = [];
  const { Picker } = await module(async (cmd: string, args: string[]) => { asked.push(args[3]); if (args[3] === join(root, "work")) await gate; return run(cmd, args); });
  const view: any = { folder: join(root, "work"), on: null, agent: null, file: null, layout: "wide", open() {}, stopPicking() {} };
  const p = new Picker(view, (text: string) => ({ plain: text, props: [] }), (text: string) => text);
  p.start(cx);
  view.folder = join(root, "elsewhere"); p.start(cx);
  expect(p.reads.at).toBe(null); // so the pane says it is looking, not that there are none
  open(); await settled(p);
  expect(p.docs.map((d: any) => d.title)).toEqual(["An idea"]);
  for (const folder of ["/", "/home/none/"]) {
    view.folder = folder; p.start(cx); await settled(p);
    expect([asked.includes(folder), p.docs]).toEqual([false, []]);
    words.length = 0; p.draw({}); expect(words).toContain("Open the Doc pane from a project's terminal to list its docs.");
    p.read = []; p.key({ key: "down" }, cx); expect(p.at).toBe(0); // no rows: the first to come is lit
  }
});

test.skipIf(process.platform === "win32")("picker: a doc the session changed after it was read says so, and odd files spoil nothing", async () => {
  const odd = join(root, "odd"), at = (name: string, text: string, age: number) => put(`odd/${name}`, text, age);
  const again = at("again.md", "# Read, then written again\n", 10);
  at("one.md", "# One ==\n", 20); at("two.md", "# Two\n", 30);
  at("line\n9999999999 /x.md", "# Forged\n", 40); at("huge.md", `# ${"x".repeat(1200000)}`, 50);
  chmodSync(at("shut.md", "# Shut\n", 25), 0); // root reads it anyway
  writeFileSync(kept, JSON.stringify({ v: 1, docs: [{ key: `:${again}`, text: "# Read\n" }] }));
  writeFileSync(transcript, `${line("Write", again)}\n`);
  const { Picker, ABOUT } = await module();
  const p = new Picker({ folder: odd, on: null, agent: "t1", file: null, layout: "wide" }, (text: string) => ({ plain: text, props: [] }), (text: string) => text);
  p.start(cx); await settled(p);
  expect(p.wrote.map((d: any) => [d.title, d.isNew, p.changed.has(d.file)])).toEqual([["Read, then written again", false, true]]);
  expect(p.docs.map((d: any) => d.title)).toEqual(["Read, then written again", "One ==", process.getuid?.() === 0 ? "Shut" : null, "Two", null]);
  // Named one by one, with a pipe among them: it is passed over, not waited for.
  Bun.spawnSync(["mkfifo", join(odd, "pipe.md")]);
  const about = await run("sh", ["-c", ABOUT, "docs", join(odd, "one.md"), join(odd, "pipe.md"), join(odd, "two.md")]);
  expect(about.stdout.split("\n").filter((l) => l.includes("\t")).map((l) => l.split("\t")[1])).toEqual(["# One ==", "# Two"]);
});

test.skipIf(process.platform === "win32")("picker: the newest Folio pieces have their own group, a search finds the rest, and the shelf is this computer's", async () => {
  const items = [1, 2, 3, 4].map((n) => ({ id: `piece-${n}`, kind: "brief", title: `Piece ${n}`, version: n, updatedAtMs: (now - n * 3600) * 1000, ...(n === 2 ? { nodeId: "harbor" } : {}) }));
  put("me/.local/state/astrolabe/folio/index.json", JSON.stringify({ items: [...items, { id: "../out", kind: "brief", title: "Outside" }] }), 0);
  const shelf = join(root, "me/.local/state/astrolabe/folio"), [two, four] = [2, 4].map((n) => put(`me/.local/state/astrolabe/folio/piece-${n}.md`, `# Piece ${n}\n`, 0));
  writeFileSync(kept, JSON.stringify({ v: 1, docs: [`:${two}`, `:${four}`, `harbor:${two}`].map((key) => ({ key, text: "older" })) })); // read before: once, under From Results
  const { onShelf } = await import(new URL("doc.js", dir).href), { Picker } = await module(run, join(root, "me")), opened: string[] = [];
  const view: any = { folder: join(root, "elsewhere"), on: null, agent: null, file: null, layout: "wide", open: (f: string) => opened.push(f) };
  const p = new Picker(view, (text: string) => ({ plain: text, props: [] }), (text: string) => text);
  p.start(cx); await settled(p);
  expect(p.rows().map((s: any) => [s.head, s.docs.map((d: any) => d.title)])).toEqual([["From Results", ["Piece 1", "Piece 2", "Piece 3"]], ["Changed lately", ["An idea"]]]);
  words.length = 0; p.draw({});
  for (const w of ["Brief, version 1", "Brief, version 2, from harbor", "Changed since", "All results"]) expect(words).toContain(w);
  p.go(cx); expect(opened).toEqual([join(shelf, "piece-1.md")]);
  p.query = "piece 4"; expect(p.rows()[0].docs.map((d: any) => d.title)).toEqual(["Piece 4"]);
  words.length = 0; p.draw({}); expect(words).toContain("Changed since"); // one below the first three too
  p.query = "";
  const far = new Picker({ ...view, on: "harbor" }, (text: string) => ({ plain: text, props: [] }), (text: string) => text);
  far.start(cx); await settled(far); expect([far.folio, far.read.map((d: any) => d.title)]).toEqual([[], ["Piece 2"]]); // no group there: listed as read
  expect([join(shelf, "piece-1.md"), "/x/Astrolabe/folio/./a.md", "/x/astrolabe//folio/a.md", "/x/astrolabe/y/../folio/a.md", "/r/folio/a.md", null].map(onShelf)).toEqual([true, true, true, true, false, false]);
});

test("doc: a Folio piece is untrusted however it was opened, and the shelf's rules share defaults/shared/folio.js", async () => {
  const main = await readFile(new URL("main.js", dir), "utf8");
  expect(main).toContain("get untrusted() { return this.wary || onShelf(this.file); }");
  expect(main).not.toMatch(/this\.untrusted = /);
  expect(await readFile(new URL("picker.js", dir), "utf8")).toContain('from "astrolabe/folio.js"');
  expect(await readFile(new URL("../astrolabe-folio/main.js", dir), "utf8")).toContain('from "astrolabe/folio.js"');
  expect(await readFile(new URL("folio.svg", dir), "utf8")).toBe(await readFile(new URL("../astrolabe-folio/folio.svg", dir), "utf8"));
});
