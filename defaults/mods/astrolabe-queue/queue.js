// FORK(astrolabe-queue): the Work queue's rules (CAM-2388). Pure: no herdr import, so every rule
// here is tested in bun without a host.
//
// The tracker is read through a command the person names in `<app home>/astrolabe/queue.json`,
// never from the mod: a mod can't keep a secret, so the tracker's key stays with that command.

export const STATES = ["ready", "in_progress", "in_review"];
export const STATE_LABEL = { ready: "Ready", in_progress: "In progress", in_review: "In review" };

// What each harness button starts. Only flags the projects file also allows (astrolabe-projects
// HARNESSES): a hand-off never reaches bypass. `command` keeps a shell function named like the
// harness from running instead.
export const HARNESS_ARGV = Object.freeze({
  claude: Object.freeze(["command", "claude", "--permission-mode", "manual"]),
  pi: Object.freeze(["command", "pi"]),
  codex: Object.freeze(["command", "codex", "--no-daemon", "--sandbox", "workspace-write", "--ask-for-approval", "on-request"]),
});
export const SPEC_ARGV = Object.freeze(["command", "claude", "--permission-mode", "plan"]);
export const HARNESS_LABEL = { claude: "Claude", pi: "Pi", codex: "Codex", spec: "Claude" };
// What each start may do without asking, in the projects file's words (astrolabe-projects
// modeShown): the button's hover and the status line say it, above all Pi's.
export const HARNESS_MODE = { claude: "asks first", pi: "no permission control", codex: "writes as Codex config allows", spec: "plan only" };

const ID = /^[A-Za-z][A-Za-z0-9_]{0,15}-\d{1,7}$/;
const PLACEHOLDER = /\{(project|id|harness)\}/g;

// Text from the tracker shows in the pane and goes into a first message and a tab name:
// one line, no control bytes or invisible marks, bounded.
// The set astrolabe-projects drops (control, format, bidi, invisible), plus variation selectors.
const INVISIBLE = /[\u{0}-\u{1f}\u{7f}-\u{9f}\u{ad}\u{34f}\u{61c}\u{115f}\u{1160}\u{180e}\u{200b}-\u{200f}\u{2028}-\u{202e}\u{2060}-\u{2064}\u{2066}-\u{206f}\u{3164}\u{fe00}-\u{fe0f}\u{feff}\u{ffa0}\u{fff9}-\u{fffb}\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/gu;
export const tidy = (s, max = 200) => [...String(s ?? "").replace(INVISIBLE, " ").replace(/\s+/g, " ").trim()].slice(0, max).join("");

// queue.json: {tracker?, list: argv, start?: argv, factory?: argv}. Each argv is an array of
// strings; `{project}`, `{id}` and `{harness}` fill whole or part words. Returns {config} or {error}.
export function parseConfig(text) {
  if (text == null) return { error: "missing" };
  let raw;
  try { raw = JSON.parse(text); } catch (e) { return { error: `queue.json is not JSON: ${e.message}` }; }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return { error: "queue.json must be an object" };
  const argv = (key, required) => {
    const v = raw[key];
    if (v == null) return required ? `queue.json needs "${key}"` : null;
    if (!Array.isArray(v) || !v.length || !v.every((x) => typeof x === "string" && x.length && !x.includes("\0"))) return `"${key}" must be a list of words`;
    return null;
  };
  for (const [key, required] of [["list", true], ["start", false], ["factory", false]]) {
    const e = argv(key, required);
    if (e) return { error: e };
  }
  const tracker = typeof raw.tracker === "string" && raw.tracker.trim() ? tidy(raw.tracker, 40) : "tracker";
  return { config: { tracker, list: raw.list, start: raw.start ?? null, factory: raw.factory ?? null } };
}

// The argv with its placeholders filled. A value that could read as an option, or an id that
// isn't one, refuses the whole command (null).
// Only the placeholders the argv names are checked, so a start that names only {id} runs
// whatever the project folder is called.
export function fill(argv, values) {
  const used = new Set(argv.flatMap((w) => [...w.matchAll(PLACEHOLDER)].map((m) => m[1])));
  for (const k of used) {
    const v = values[k];
    if (typeof v !== "string" || !v || v.startsWith("-") || /[\0\n]/.test(v)) return null;
    if (k === "id" && !ID.test(v)) return null;
  }
  return argv.map((w) => w.replace(PLACEHOLDER, (_, k) => values[k]));
}

// An issue's page as a link the pane may open or copy: https, a plain host, nothing hidden in it.
const webPage = (url) => (typeof url === "string" && url.length <= 500 && /^https:\/\/[A-Za-z0-9.-]+\/[\x21-\x7e]*$/.test(url) ? url : null);

// The list command's output: {"tasks": [{id, title, state, needs_spec?, url?, pr?: {number, url}}]}. `url` is the issue's own page.
// Rows with a bad id or state are dropped and counted.
export function parseTasks(stdout) {
  let raw;
  try { raw = JSON.parse(stdout); } catch { return { error: "The tracker command did not print JSON." }; }
  const list = Array.isArray(raw) ? raw : raw?.tasks;
  if (!Array.isArray(list)) return { error: 'The tracker command printed no "tasks" list.' };
  const tasks = [];
  let dropped = 0;
  for (const t of list.slice(0, 500)) {
    if (!t || typeof t !== "object" || typeof t.id !== "string" || !ID.test(t.id) || !STATES.includes(t.state)) { dropped++; continue; }
    const pr = t.pr && typeof t.pr.url === "string" && /^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/pull\/\d+$/.test(t.pr.url)
      ? { number: Number.isInteger(t.pr.number) ? t.pr.number : Number(t.pr.url.split("/").pop()), url: t.pr.url } : null;
    tasks.push({ id: t.id, title: tidy(t.title) || t.id, state: t.state, needsSpec: t.needs_spec === true, url: webPage(t.url), pr });
  }
  return { tasks, dropped };
}

export const counts = (tasks) => Object.fromEntries(STATES.map((s) => [s, tasks.filter((t) => t.state === s).length]));

// Ready first, then in progress, then in review; tracker order inside each.
export const ordered = (tasks, only) => STATES.filter((s) => !only || s === only).flatMap((s) => tasks.filter((t) => t.state === s));

// The tab a hand-off opens: named "<id> <title>", so the in-progress row finds its agent.
export const tabName = (task) => tidy(`${task.id} ${task.title}`, 60);

// The agent working a task: one in a tab named for it (a hand-off's), else one whose tab or
// task label starts with the id.
export function agentFor(task, agents) {
  const starts = (s) => typeof s === "string" && (s === task.id || s.startsWith(`${task.id} `) || s.startsWith(`${task.id}:`));
  return agents.find((a) => starts(a.tab_name)) ?? agents.find((a) => starts(a.pane_name)) ?? null;
}

// The first message a hand-off sends.
export function handMessage(task, kind) {
  const what = `${task.id}: ${tidy(task.title)}`;
  return kind === "spec"
    ? `Write the spec for ${what}. Read the task in the tracker first. Put the spec in a plan file and stop for review before any code.`
    : `Work on ${what}. Read the task in the tracker first.`;
}

// The tab.new arguments a hand-off runs, or null.
export function handOff(task, harness, space, folder) {
  const argv = harness === "spec" ? SPEC_ARGV : HARNESS_ARGV[harness];
  if (!argv || !space || !folder) return null;
  if (harness !== "spec" && task.state !== "ready") return null;
  return { name: tabName(task), space, folder, argv: [...argv], task: handMessage(task, harness === "spec" ? "spec" : "work") };
}

// The project name a tracker command is asked for: the space's folder name.
export const projectOf = (folder) => (folder ?? "").replace(/\/+$/, "").split("/").pop() || null;

// The project folder and name from `git rev-parse --show-toplevel --git-common-dir` run in the
// pane's folder: the checkout's root, named after the main repo (so a linked checkout or a
// terminal in src/ still asks for its repo). Not a repo: the folder as it is.
export function projectFrom(folder, gitOut) {
  const [top, common] = String(gitOut ?? "").split("\n").map((l) => l.trim());
  if (!top || !top.startsWith("/")) return { folder, project: projectOf(folder) };
  const main = common && common.startsWith("/") && /\/\.git\/?$/.test(common) ? common.replace(/\/\.git\/?$/, "") : top;
  return { folder: top, project: projectOf(main) };
}

const APP_LABEL = { "claude-code": "Claude Code", claude: "Claude Code", codex: "Codex", pi: "Pi" };
export const appLabel = (agent) => APP_LABEL[agent?.app] ?? (agent?.app ? tidy(agent.app, 20) : "agent");

// The State column: its words and a tone ("need", "work" or null).
export function stateWords(task, agent) {
  if (task.state === "ready") return { text: task.needsSpec ? "Ready · needs a spec" : "Ready", tone: null };
  if (task.state === "in_review") return { text: "In review", tone: null };
  if (!agent) return { text: "In progress", tone: null };
  if (agent.status === "blocked") return { text: "In progress · needs you", tone: "need" };
  if (agent.status === "working") return { text: "In progress · working", tone: "work" };
  return { text: `In progress · ${agent.status}`, tone: null };
}

// The words on an agent link: "<tab> · <program>", the tab name without the task id.
export function agentWords(task, agent) {
  const tab = tidy(String(agent.tab_name ?? "").replace(new RegExp(`^${task.id}[: ]\\s*`), ""), 30) || tidy(agent.pane_name, 30) || task.id;
  return `${tab} · ${appLabel(agent)}`;
}

export const prWords = (task, agent) => [`PR ${task.pr.number}`, agent ? agentWords(task, agent) : null].filter(Boolean).join(" · ");

// "Three ready to start": the count in words up to twelve, as a heading.
const WORDS = ["Nothing", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten", "Eleven", "Twelve"];
export const headline = (n) => `${WORDS[n] ?? n} ready to start`;

// A task's way through the three states, as the steps parts.js draws a line from.
export const trackOf = (state) => {
  const at = STATES.indexOf(state);
  return STATES.map((s, i) => ({ name: STATE_LABEL[s], state: i < at ? "done" : i === at ? "now" : "todo" }));
};
