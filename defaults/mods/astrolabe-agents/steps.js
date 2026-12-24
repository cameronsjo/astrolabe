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
const UNSAFE = /[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g;

// The folder a transcript's session keeps its tasks in, or null. The label is any process's text:
// only an absolute path that ends `projects/<folder>/<session id>.jsonl` and never climbs counts.
export function tasksDir(transcript) {
  if (typeof transcript !== "string") return null;
  const parts = transcript.trim().split("/");
  if (parts[0] !== "" || parts.length < 5 || parts.includes("..") || parts.at(-3) !== "projects") return null;
  const session = /^([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})\.jsonl$/i.exec(parts.at(-1))?.[1];
  return session ? [...parts.slice(0, -3), "tasks", session].join("/") : null;
}

// One task file's step, or null: not a task, or one Claude Code keeps for itself.
export function parseStep(text) {
  let task;
  try { task = JSON.parse(text); } catch { return null; }
  const state = Object.hasOwn(STATES, task?.status) ? STATES[task.status] : null;
  if (!state || typeof task.subject !== "string" || task.metadata?._internal) return null;
  const name = task.subject.replace(UNSAFE, " ").replace(/\s+/g, " ").trim().slice(0, NAME_CHARS);
  return name ? { name, state } : null;
}

// A session's steps in the order they were made; [] when it has none. A folder that isn't there is
// a session with no list. A file that is being written (cut short) is null in `read`, so the caller
// keeps what it had: { steps, whole }.
export async function readSteps(dir, io = fs) {
  let names;
  try { names = await io.readdir(dir); } catch { return { steps: [], whole: true }; }
  const files = names.filter((n) => /^\d{1,6}\.json$/.test(n)).sort((a, b) => parseInt(a, 10) - parseInt(b, 10)).slice(0, MAX_STEPS);
  const texts = await Promise.all(files.map((n) => io.readFile(`${dir}/${n}`, "utf8").catch(() => "")));
  const whole = texts.every((text) => { try { JSON.parse(text); return true; } catch { return false; } });
  return { steps: texts.map(parseStep).filter(Boolean), whole };
}

// Reads the lists of the agents that may have changed: one that is working or waiting, one whose
// status moved since its last read, and one never read. `had` is the last answer, `seen` (a Map this
// keeps) the status each was read at. Resolves with the new answer, or null when nothing changed.
export async function pollSteps(agents, terminals, had, seen, io = fs) {
  const labels = new Map(terminals.map((x) => [x?.address, x?.labels?.transcript_path]));
  const next = {};
  await Promise.all(agents.map(async (a) => {
    const dir = a.address.includes("/") ? null : tasksDir(labels.get(a.address));
    if (!dir) return;
    const mark = `${a.status} ${dir}`;
    const old = had?.[a.address];
    if (a.status !== "working" && a.status !== "blocked" && seen.get(a.address) === mark) {
      if (old) next[a.address] = old;
      return;
    }
    const { steps, whole } = await readSteps(dir, io);
    if (whole) seen.set(a.address, mark);
    const list = whole ? steps : old ?? [];
    if (list.length) next[a.address] = list;
  }));
  for (const address of seen.keys()) if (!agents.some((a) => a.address === address)) seen.delete(address);
  const sorted = (o) => JSON.stringify(Object.entries(o ?? {}).sort(([a], [b]) => (a < b ? -1 : 1)));
  return sorted(next) === sorted(had) ? null : next;
}
