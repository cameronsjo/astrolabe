// FORK(astrolabe-steps): the reader behind the step lines (astrolabe-agents/steps.js), against real files.
import { test, expect } from "bun:test";
import * as fs from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { tasksDir, sessionTasksDir, parseStep, readSteps, pollSteps } from "../../defaults/mods/astrolabe-agents/steps.js";

const SESSION = "0b1c2d3e-4f50-4a61-8b72-c3d4e5f60718";
const task = (subject: string, status: string, extra = {}) => JSON.stringify({ id: "1", subject, description: "", status, blocks: [], blockedBy: [], ...extra });

async function home(files: Record<string, string>) {
  const root = await fs.mkdtemp(join(tmpdir(), "steps-"));
  // The reader takes macOS and Linux paths; this io puts them in the temp folder, so the test runs on Windows too.
  const transcript = `/h/.claude/projects/-work-alpha/${SESSION}.jsonl`;
  const at = (p: string) => join(root, ...p.split("/"));
  const dir = tasksDir(transcript)!;
  const io = { readdir: (p: string) => fs.readdir(at(p)), readFile: (p: string) => fs.readFile(at(p), "utf8") } as any;
  await fs.mkdir(at(dir), { recursive: true });
  for (const [name, text] of Object.entries(files)) await fs.writeFile(join(at(dir), name), text);
  return { transcript, dir, real: at(dir), io };
}

test("steps: the task folder comes from a Claude Code transcript path, and nothing else", () => {
  expect(tasksDir(`/h/.claude/projects/-work/${SESSION}.jsonl\n`)).toBe(`/h/.claude/tasks/${SESSION}`);
  for (const bad of [undefined, 7, "", `projects/x/${SESSION}.jsonl`, `//host/projects/x/${SESSION}.jsonl`, `/\\\\host/projects/x/${SESSION}.jsonl`, `/h/../projects/x/${SESSION}.jsonl`, "/h/.claude/projects/x/notes.jsonl", `/h/.claude/other/x/${SESSION}.jsonl`, `/h/.claude/projects/x/${SESSION}.json`]) {
    expect(tasksDir(bad)).toBeNull();
  }
});

test("steps: a task's words are one clean line; an odd or internal task is no step", () => {
  expect(parseStep(task(" Fix\u202e the\n login ", "in_progress"))).toEqual({ name: "Fix the login", state: "now" });
  expect(parseStep(task("x".repeat(500), "pending"))!.name.length).toBe(120);
  expect(parseStep(task("\u{1f600}".repeat(130), "pending"))!.name).toBe("\u{1f600}".repeat(120));
  for (const bad of ["", "[]", "null", task("a", "deleted"), task("a", "toString"), task("  ", "pending"), task("a", "pending", { metadata: { _internal: true } }), '{"status":"pending"}']) {
    expect(parseStep(bad)).toBeNull();
  }
});

test("steps: a list reads in the order it was made, past files that aren't tasks", async () => {
  const { dir, io } = await home({ "10.json": task("Push", "pending"), "2.json": task("Fix", "in_progress"), "1.json": task("Find", "completed"), ".lock": "", ".highwatermark": "10" });
  expect(await readSteps(dir, io)).toEqual({ whole: true, steps: [{ name: "Find", state: "done" }, { name: "Fix", state: "now" }, { name: "Push", state: "todo" }] });
  expect(await readSteps(`${dir}-gone`, io)).toEqual({ steps: [], whole: true });
});

test("steps: a poll answers only what changed, and keeps the last list through a half-written file", async () => {
  const { transcript, real, io } = await home({ "1.json": task("Find", "completed"), "2.json": task("Fix", "in_progress") });
  const terminals = [{ address: "a", labels: { transcript_path: transcript } }, { address: "vps/b", labels: { transcript_path: transcript } }, { address: "c" }];
  const agents = (status: string) => [{ address: "a", status, app: "claude-code" }, { address: "vps/b", status, app: "claude-code" }, { address: "c", status, app: "claude-code" }];
  const seen = new Map();
  const first = await pollSteps(agents("working"), terminals, undefined, seen, io);
  // Another machine's agent, and one with no label, have none.
  expect(first).toEqual({ a: [{ name: "Find", state: "done" }, { name: "Fix", state: "now" }] });
  expect(await pollSteps(agents("working"), terminals, first, seen, io)).toBeNull();
  await fs.writeFile(join(real, "2.json"), '{"subject":"Fi');
  expect(await pollSteps(agents("working"), terminals, first, seen, io)).toBeNull();
  // Still broken a read later: it only costs its own step, so the others don't freeze.
  expect(await pollSteps(agents("working"), terminals, first, seen, io)).toEqual({ a: [{ name: "Find", state: "done" }] });
  await fs.writeFile(join(real, "2.json"), task("Fix", "completed"));
  const second = await pollSteps(agents("idle"), terminals, first, seen, io);
  expect(second!.a[1].state).toBe("done");
  // A write just after the move to idle still counts. Then its files are left alone until its status moves.
  expect(await pollSteps(agents("idle"), terminals, second, seen, io)).toBeNull();
  let reads = 0;
  const counting = { ...io, readdir: (p: string) => { reads++; return io.readdir(p); } };
  expect(await pollSteps(agents("idle"), terminals, second, seen, counting)).toBeNull();
  expect(reads).toBe(0);
  // Claude Code clears a list: the line goes. An agent that is gone is forgotten.
  await fs.rm(real, { recursive: true });
  expect(await pollSteps(agents("working"), terminals, second, seen, io)).toEqual({});
  await pollSteps([], terminals, {}, seen, io);
  expect(seen.size).toBe(0);
});

test("steps: another program in a terminal Claude Code used has none, and one broken file doesn't hide the rest", async () => {
  const { transcript, io } = await home({ "1.json": task("Find", "completed"), "2.json": "{", "3.json": task("Push", "pending") });
  const terminals = [{ address: "a", labels: { transcript_path: transcript } }];
  expect(await pollSteps([{ address: "a", status: "working", app: "codex" }], terminals, undefined, new Map(), io)).toBeNull();
  expect(await pollSteps([{ address: "a", status: "working", app: "claude-code" }], terminals, undefined, new Map(), io)).toEqual({ a: [{ name: "Find", state: "done" }, { name: "Push", state: "todo" }] });
});

test("steps: falls back to tasks/session-<first8hex> when the full-UUID tasks directory is absent", async () => {
  const upper = "0B1C2D3E-4F50-4A61-8B72-C3D4E5F60718";
  const transcript = `/h/.claude/projects/-work-alpha/${upper}.jsonl`;
  const dir = tasksDir(transcript)!;
  expect(sessionTasksDir(dir)).toBe("/h/.claude/tasks/session-0b1c2d3e");
  const root = await fs.mkdtemp(join(tmpdir(), "steps-short-"));
  const at = (p: string) => join(root, ...p.split("/"));
  const shortDir = sessionTasksDir(dir)!;
  await fs.mkdir(at(shortDir), { recursive: true });
  await fs.writeFile(join(at(shortDir), "1.json"), task("Audit", "completed"));
  await fs.writeFile(join(at(shortDir), "2.json"), task("Ship", "in_progress"));
  const io = { readdir: (p: string) => fs.readdir(at(p)), readFile: (p: string) => fs.readFile(at(p), "utf8") } as any;
  const terminals = [{ address: "a", labels: { transcript_path: transcript } }];
  expect(await pollSteps([{ address: "a", status: "working", app: "claude-code" }], terminals, undefined, new Map(), io)).toEqual({
    a: [{ name: "Audit", state: "done" }, { name: "Ship", state: "now" }],
  });
});
