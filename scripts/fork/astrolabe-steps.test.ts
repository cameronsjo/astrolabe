// FORK(astrolabe-steps): the reader behind the step lines (astrolabe-agents/steps.js), against real files.
import { test, expect } from "bun:test";
import * as fs from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { tasksDir, parseStep, readSteps, pollSteps } from "../../defaults/mods/astrolabe-agents/steps.js";

const SESSION = "0b1c2d3e-4f50-4a61-8b72-c3d4e5f60718";
const task = (subject: string, status: string, extra = {}) => JSON.stringify({ id: "1", subject, description: "", status, blocks: [], blockedBy: [], ...extra });

async function home(files: Record<string, string>) {
  const root = await fs.mkdtemp(join(tmpdir(), "steps-"));
  const transcript = `${root}/projects/-work-alpha/${SESSION}.jsonl`;
  const dir = tasksDir(transcript)!;
  await fs.mkdir(dir, { recursive: true });
  for (const [name, text] of Object.entries(files)) await fs.writeFile(join(dir, name), text);
  return { transcript, dir };
}

test("steps: the task folder comes from a Claude Code transcript path, and nothing else", () => {
  expect(tasksDir(`/h/.claude/projects/-work/${SESSION}.jsonl\n`)).toBe(`/h/.claude/tasks/${SESSION}`);
  for (const bad of [undefined, 7, "", `projects/x/${SESSION}.jsonl`, `/h/../projects/x/${SESSION}.jsonl`, "/h/.claude/projects/x/notes.jsonl", `/h/.claude/other/x/${SESSION}.jsonl`, `/h/.claude/projects/x/${SESSION}.json`]) {
    expect(tasksDir(bad)).toBeNull();
  }
});

test("steps: a task's words are one clean line; an odd or internal task is no step", () => {
  expect(parseStep(task(" Fix\u202e the\n login ", "in_progress"))).toEqual({ name: "Fix the login", state: "now" });
  expect(parseStep(task("x".repeat(500), "pending"))!.name.length).toBe(120);
  for (const bad of ["", "[]", "null", task("a", "deleted"), task("a", "toString"), task("  ", "pending"), task("a", "pending", { metadata: { _internal: true } }), '{"status":"pending"}']) {
    expect(parseStep(bad)).toBeNull();
  }
});

test("steps: a list reads in the order it was made, past files that aren't tasks", async () => {
  const { dir } = await home({ "10.json": task("Push", "pending"), "2.json": task("Fix", "in_progress"), "1.json": task("Find", "completed"), ".lock": "", ".highwatermark": "10" });
  expect(await readSteps(dir)).toEqual({ whole: true, steps: [{ name: "Find", state: "done" }, { name: "Fix", state: "now" }, { name: "Push", state: "todo" }] });
  expect(await readSteps(`${dir}-gone`)).toEqual({ steps: [], whole: true });
});

test("steps: a poll answers only what changed, and keeps the last list through a half-written file", async () => {
  const { transcript, dir } = await home({ "1.json": task("Find", "completed"), "2.json": task("Fix", "in_progress") });
  const terminals = [{ address: "a", labels: { transcript_path: transcript } }, { address: "vps/b", labels: { transcript_path: transcript } }, { address: "c" }];
  const agents = (status: string) => [{ address: "a", status }, { address: "vps/b", status }, { address: "c", status }];
  const seen = new Map();
  const first = await pollSteps(agents("working"), terminals, undefined, seen);
  // Another machine's agent, and one with no label, have none.
  expect(first).toEqual({ a: [{ name: "Find", state: "done" }, { name: "Fix", state: "now" }] });
  expect(await pollSteps(agents("working"), terminals, first, seen)).toBeNull();
  await fs.writeFile(join(dir, "2.json"), '{"subject":"Fi');
  expect(await pollSteps(agents("working"), terminals, first, seen)).toBeNull();
  await fs.writeFile(join(dir, "2.json"), task("Fix", "completed"));
  const second = await pollSteps(agents("idle"), terminals, first, seen);
  expect(second!.a[1].state).toBe("done");
  // An idle agent is read once: its files are left alone until its status moves.
  let reads = 0;
  const counting = { readdir: (p: string) => { reads++; return fs.readdir(p); }, readFile: fs.readFile } as any;
  expect(await pollSteps(agents("idle"), terminals, second, seen, counting)).toBeNull();
  expect(reads).toBe(0);
  // Claude Code clears a list: the line goes. An agent that is gone is forgotten.
  await fs.rm(dir, { recursive: true });
  expect(await pollSteps(agents("working"), terminals, second, seen)).toEqual({});
  await pollSteps([], terminals, {}, seen);
  expect(seen.size).toBe(0);
});
