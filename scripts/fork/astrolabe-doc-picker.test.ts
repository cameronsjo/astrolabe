// FORK(astrolabe-doc-picker): the "Open a doc" list (defaults/mods/astrolabe-doc/picker.js): its shell
// commands on real files, its rules, and the keys. Pictures come from the render tests.
import { afterAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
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
const plain = put("work/notes/no-heading.md", "```sh\n#!not a heading\n```\nWords.\n", 3 * day);
put("work/node_modules/x/readme.md", "# Not listed\n", 0);
const outside = put("elsewhere/idea.md", "# An idea\r\n", 9 * day);
const kept = put("app/astrolabe/docs-read.json", JSON.stringify({ v: 1, docs: [{ key: `:${read}`, text: "older words" }, { key: `:${outside}`, text: "# An idea\r\n" }] }), 0);
const line = (name: string, path: string) => JSON.stringify({ message: { content: [{ type: "tool_use", name, input: { file_path: path } }] } });
put(`projects/work/${session}.jsonl`, [line("Write", wrote), line("Read", plain), line("Edit", join(root, "work/gone.md")), line("Edit", wrote)].join("\n"), 0);

const el = (words: string[]): any => { const self: any = new Proxy(() => {}, { get: (_t, k) => {
  if (k === "then" || typeof k !== "string") return undefined;
  if (k === "when") return (c: unknown, f: any) => { if (c) f(self); return self; };
  if (k === "child") return (x: unknown) => { if (typeof x === "string") words.push(x); return self; };
  return () => self;
} }); return self; };

const words: string[] = [];
async function module() {
  const source = (await inlineForkImports((await readFile(new URL("picker.js", dir), "utf8")).replace(/^import .* from "\.\/doc\.js";\n/m, ""), dir)).replace(/^import [^;]*;.*$/gm, "").replace(/^export /gm, "");
  const { clean, journalsOf, recentDocs, shown, tilde } = await import(new URL("doc.js", dir).href);
  const env: Record<string, unknown> = {
    clean, journalsOf, recentDocs, shown, tilde,
    div: () => el(words), h_flex: () => el(words), v_flex: () => el(words), svg: () => el(words), Input: { new: () => el(words) }, Scrollbar: {},
    InputState: { new: () => ({ on() {}, value: () => "", set_value() {} }) }, ScrollHandle: { new: () => ({ scroll_to_item() {} }) },
    appHome: () => join(root, "app"), home: () => "/home/none", checking: () => false, shared: () => null, settings: () => ({}), theme: () => ({}), props: () => ({}), nextCommand: () => new Promise(() => {}),
    readTextFile: (p: string) => readFile(p, "utf8"), terminals: () => [{ address: "t1", labels: { transcript_path: transcript } }],
    copyId: () => "c1", exec: async () => ({ code: 1, stdout: "", stderr: "" }), execStoppable: () => ({}), hostname: () => "", setShared() {}, writeTextFile: async () => {},
  };
  return new Function(...Object.keys(env), `${source}; return { Picker, sections, found, ago, plainTitle, writtenOf, titlesOf };`)(...Object.values(env)) as any;
}

const run = async (cmd: string, args: string[]) => {
  const p = Bun.spawn([cmd, ...args], { stdout: "pipe", stderr: "pipe" });
  return { stdout: await new Response(p.stdout).text(), stderr: await new Response(p.stderr).text(), code: await p.exited };
};
const cx: any = { notify() {}, sleep: async () => {}, spawn: (f: any) => (cx.last = f(cx)), stop_propagation() {} };

test.skipIf(process.platform === "win32")("picker: titles, this session's docs first, then the ones read, with what is new and what changed", async () => {
  const { Picker, sections } = await module();
  const opened: string[] = [];
  const view: any = { folder: join(root, "work"), on: null, agent: "t1", file: null, layout: "wide", open: (f: string) => opened.push(f), stopPicking() { this.stopped = true; } };
  const p = new Picker(view, (text: string) => ({ plain: text, props: [] }), (text: string) => text);
  p.folder = view.folder; p.note = null;
  await p.look({ exec: run, cx }); await cx.last;
  expect(p.docs.map((d: any) => [d.title, d.where])).toEqual([["Retry failed calls here", "plans"], ["The guide", join(root, "work")], [null, "notes"]]);
  // Only what a Write or Edit named, and only if it is still there.
  expect(p.wrote.map((d: any) => [d.file, d.isNew])).toEqual([[wrote, true]]);
  // The last one opened first, from outside the folder too.
  expect(p.read.map((d: any) => [d.title, p.changed.has(d.file)])).toEqual([["An idea", false], ["The guide", true]]);
  expect(p.rows().map((s: any) => [s.head, s.docs.length])).toEqual([["This session wrote", 1], ["You read lately", 2], ["Changed lately", 1]]);
  p.key({ key: "down" }, cx); p.key({ key: "down" }, cx); p.go(cx);
  expect(opened).toEqual([read]);
  for (let i = 0; i < 9; i++) p.key({ key: "down" }, cx);
  expect(p.at).toBe(3);
  words.length = 0; p.draw({});
  for (const w of ["Retry failed calls here", "New", "Changed since", "2 min ago", "Yesterday", "no-heading.md", "All 3 docs, by folder"]) expect(words).toContain(w);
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
  expect([10, 300, 7200, 30 * 3600, 4 * day].map((n) => ago(s - n, at))).toEqual(["Just now", "5 min ago", "2 h ago", "Yesterday", "4 days ago"]);
  expect(writtenOf('"file_path":"/a.md"\n"file_path":"/b.md"\n"file_path":"/a.md"\n')).toEqual(["/a.md", "/b.md"]);
});
