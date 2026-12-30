// FORK(astrolabe-steps): the steps an agent planned, for the step line in its sidebar row and its
// pane header (parts.js stepLine). Claude Code writes its task list as one JSON file per task in
// `<config>/tasks/<session>/`, beside the `projects/` folder its transcript is in. The transcript
// comes from the terminal's `transcript_path` label, as in the Timeline pane. Nothing here writes,
// and an agent with no list, on another machine, or with a list this file can't read has no line.
//
// A session started with CLAUDE_CODE_TASK_LIST_ID keeps its list under that name and is not found.

import * as fs from "fs/promises";

export const STEPS_KEY = "astrolabe.steps"; // shared: { <terminal address>: [{ name, state }] }
export const STEPS_EVERY_MS = 4000;
const MAX_STEPS = 60;
const NAME_CHARS = 120;
const STATES = { pending: "todo", in_progress: "now", completed: "done" };
// Characters that draw nothing or turn the text around, as in fork.js DROP.
const UNSAFE = /[\u0000-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u180e\u200b-\u200f\u2028-\u202e\u2060-\u206f\u3164\ufeff\uffa0\ufff9-\ufffb\u{e0000}-\u{e007f}]/gu;

// The folder a transcript's session keeps its tasks in, or null. The label is any process's text:
// only an absolute path that ends `projects/<folder>/<session id>.jsonl` and never climbs counts.
export function tasksDir(transcript) {
  if (typeof transcript !== "string" || transcript.includes("\\")) return null;
  const parts = transcript.trim().split("/");
  if (parts[0] !== "" || parts[1] === "" || parts.length < 5 || parts.includes("..") || parts.at(-3) !== "projects") return null;
  const session = /^([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})\.jsonl$/i.exec(parts.at(-1))?.[1];
  return session ? [...parts.slice(0, -3), "tasks", session].join("/") : null;
}

// Claude Code's `session-<first8hex>` tasks folder beside `<config>/tasks/<uuid>`.
export function sessionTasksDir(dir) {
  if (typeof dir !== "string") return null;
  const at = dir.lastIndexOf("/");
  if (at < 0) return null;
  const session = dir.slice(at + 1);
  return /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(session)
    ? `${dir.slice(0, at)}/session-${session.slice(0, 8).toLowerCase()}`
    : null;
}

// One task file's step, or null: not a task, or one Claude Code keeps for itself.
export function parseStep(text) {
  let task;
  try { task = JSON.parse(text); } catch { return null; }
  const state = Object.hasOwn(STATES, task?.status) ? STATES[task.status] : null;
  if (!state || typeof task.subject !== "string" || task.metadata?._internal) return null;
  const name = Array.from(task.subject.replace(UNSAFE, " ").replace(/\s+/g, " ").trim()).slice(0, NAME_CHARS).join("");
  return name ? { name, state } : null;
}

// A session's steps in the order they were made; [] when it has none. A folder that isn't there is
// a session with no list. `whole` is false when a file was cut short, as while it is being written.
export async function readSteps(dir, io = fs) {
  let names;
  try { names = await io.readdir(dir); } catch { return { steps: [], whole: true }; }
  const files = names.filter((n) => /^\d{1,6}\.json$/.test(n)).sort((a, b) => parseInt(a, 10) - parseInt(b, 10)).slice(0, MAX_STEPS);
  const texts = await Promise.all(files.map((n) => io.readFile(`${dir}/${n}`, "utf8").catch(() => "")));
  const whole = texts.every((text) => { try { JSON.parse(text); return true; } catch { return false; } });
  return { steps: texts.map(parseStep).filter(Boolean), whole };
}

// Reads the lists of the Claude Code agents that may have changed: one that is working or waiting,
// and one whose status moved, twice, so a file written just after the move still counts. `had` is the
// last answer, `seen` (a Map this keeps) what each was last read at. Resolves with the new answer, or
// null when nothing changed.
export async function pollSteps(agents, terminals, had, seen, io = fs) {
  const labels = new Map(terminals.map((x) => [x?.address, x?.labels?.transcript_path]));
  const next = {};
  await Promise.all(agents.map(async (a) => {
    // The label outlives the program that set it, so another program there has no steps.
    const dir = a.app !== "claude-code" || a.address.includes("/") ? null : tasksDir(labels.get(a.address));
    if (!dir) return;
    const mark = `${a.status} ${dir}`;
    const old = had?.[a.address];
    if (a.status !== "working" && a.status !== "blocked" && seen.get(a.address)?.mark === mark && seen.get(a.address).reads >= 2) {
      if (old) next[a.address] = old;
      return;
    }
    let { steps, whole } = await readSteps(dir, io);
    if (!steps.length && whole) {
      const alt = sessionTasksDir(dir);
      if (alt) ({ steps, whole } = await readSteps(alt, io));
    }
    const last = seen.get(a.address);
    const broken = whole ? 0 : (last?.broken ?? 0) + 1;
    seen.set(a.address, { mark, reads: last?.mark === mark ? last.reads + 1 : 1, broken });
    // A file cut short is whole by the next read. One that stays broken only costs its own step.
    const list = broken === 1 ? old ?? steps : steps;
    if (list.length) next[a.address] = list;
  }));
  for (const address of seen.keys()) if (!agents.some((a) => a.address === address)) seen.delete(address);
  const sorted = (o) => JSON.stringify(Object.entries(o ?? {}).sort(([a], [b]) => (a < b ? -1 : 1)));
  return sorted(next) === sorted(had) ? null : next;
}
