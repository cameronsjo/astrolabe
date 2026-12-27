// FORK(astrolabe-trouble): when something breaks, say what happened, what is safe, and the
// next step (Linear CAM-2391). Pure: no herdr import, so scripts/fork-mods.test.ts runs every
// function here on plain fixtures. main.js feeds it agents(), panes(), terminals() and machines().
//
// Shared "astrolabe.trouble", published by the background copy:
//   { crashed: { [pane]: Crash }, offline: [machine name], at }
//   Crash: { pane, terminal, name, app, program, space, tab, cwd, status, at }
// The pane header (sheet-pane/trouble.js) and the sidebar (astrolabe-agents/trouble.js) draw it.

// An agent was working or waiting on you, then stopped reporting while its pane stayed.
const LIVE = new Set(["working", "blocked"]);

// What the background copy remembers of each pane's agent, from one look at agents().
function snapshot(a, pane, process) {
  return {
    pane: a.pane,
    terminal: a.address,
    name: a.pane_name || pane?.name || null,
    app: a.app ?? null,
    program: a.program?.name ?? null,
    key: a.program?.key ?? null,
    space: a.space ?? null,
    tab: a.tab ?? null,
    cwd: pane?.cwd ?? null,
    status: a.status,
    process,
  };
}

// The process in front in a terminal, as one string: the same pid with the same command line is the
// same program, still running. The command line matters because the app's wrapper turns into a shell
// under the pid it had. Null when the core doesn't say.
function inFront(t) {
  const f = t?.foreground;
  return Number.isInteger(f?.pid) && Array.isArray(f.argv) && f.argv.length ? JSON.stringify([f.pid, f.argv]) : null;
}

// Whether a program that reports a status is a coding agent. One the program table doesn't list gets
// the table's stand-in key: forgectl's Desk, say, which reports only while something waits on you and
// takes its report back when nothing does, or when you quit it.
const isAgent = (was) => was.key !== "agent";

// One look. `memory`: the last look's agents by pane; `crashed`: the crashes still shown.
// → { memory, crashed, changed }: changed is true when `crashed` differs from the one given.
//
// A pane's agent that vanished while working or blocked, with the pane still showing the same
// terminal, crashed. It must be gone for two looks in a row (`missing`), so a list that is empty
// for one look (right after a start, a core reconnect) marks nothing. Only this computer's
// agents: a remote one vanishes when its machine goes away, which is the offline state, not a
// crash. A crash clears when an agent reports in that pane again, when the pane closes, or when
// its terminal changes.
//
// Not a crash: a program that took its report back and still runs (`terminals`: the same process is in
// front at the second look), and a program that is no coding agent (isAgent).
export function track(memory, crashed, agents, panes, terminals, now) {
  const byPane = new Map((Array.isArray(panes) ? panes : []).map((p) => [p.pane, p]));
  const front = new Map((Array.isArray(terminals) ? terminals : []).map((t) => [t?.address, inFront(t)]));
  const next = {};
  const out = { ...crashed };
  let changed = false;
  for (const a of Array.isArray(agents) ? agents : []) {
    if (!a?.pane || typeof a.address !== "string") continue;
    next[a.pane] = snapshot(a, byPane.get(a.pane), front.get(a.address) ?? null);
    if (out[a.pane]) { delete out[a.pane]; changed = true; }
  }
  for (const [pane, was] of Object.entries(memory ?? {})) {
    if (next[pane]) continue;
    const p = byPane.get(pane);
    if (!p || p.terminal !== was.terminal || was.terminal.includes("/")) continue;
    if (!LIVE.has(was.status) || !isAgent(was)) continue;
    if (!was.missing) { next[pane] = { ...was, missing: 1 }; continue; }
    if (was.process && front.get(was.terminal) === was.process) continue;
    const { missing: _, process: _process, key: _key, ...rest } = was;
    out[pane] = { ...rest, cwd: p.cwd ?? was.cwd, at: now };
    changed = true;
  }
  for (const [pane, c] of Object.entries(out)) {
    const p = byPane.get(pane);
    if (p && p.terminal === c.terminal) continue;
    delete out[pane];
    changed = true;
  }
  return { memory: next, crashed: out, changed };
}

// Remote machines whose core does not answer: machines() reports layout "unavailable".
// This computer (name null) is never offline: the app talks to its core directly.
export function offline(list) {
  return (Array.isArray(list) ? list : [])
    .filter((m) => m && typeof m.name === "string" && m.name && m.layout === "unavailable")
    .map((m) => m.name)
    .sort();
}

// The banner's words for the offline machines.
export function bannerText(names) {
  if (!names?.length) return null;
  const who = names.length === 1 ? names[0] : `${names.length} machines`;
  return {
    title: `${who} unreachable.`,
    body: "Remote sessions and the Factory are paused, not lost. Local work is fine.",
  };
}

// ---- restart where it left off ----

// The four wrappers the app puts around an agent's argv (src/window.rs unix_agent_argv):
// the shell runs the agent, then stays. argv = [sh, flag, WRAPPER, sh, ...cmd].
const WRAPPERS = new Set([
  '"$@"; exec "$0" -i',
  '"$@"; exec "$0" -li',
  "command $argv[2..]; exec $argv[1] -i",
  "command $argv[2..]; exec $argv[1] -li",
]);

// Claude Code's modes as projects.json allows them (astrolabe-projects/projects.js HARNESSES,
// pinned equal by scripts/fork-mods.test.ts). No bypass mode is in it.
export const CLAUDE_MODES = ["manual", "plan", "acceptEdits", "default"];
const MODEL = /^[A-Za-z0-9][A-Za-z0-9._:/\[\]-]{0,79}$/;

// The argv that starts a crashed agent again where it left off, from the argv the app started
// it with: { argv } or { why }. Only an argv the app's own start built is accepted: `command
// claude`, then only `--model <name>` and `--permission-mode <allowed mode>`, then at most one
// first message (the task), which is not sent again. So the new argv holds only checked words
// and never reaches a bypass mode. It starts in a new tab (`tab.new`), never typed into the old
// shell: nothing is pasted, and no Enter lands on whatever runs there now. `--continue` picks up
// the folder's most recent Claude session, which is this agent's unless another Claude ran there
// since. Codex and Pi have no resume this can rely on.
export function resumeArgv(argv, app) {
  const cannot = (who) => ({ why: `${who} can't resume here. Start a new one from the palette.` });
  const notOurs = { why: "Herdr did not start this agent, so it can't restart it." };
  if (!Array.isArray(argv) || argv.length < 6 || !argv.every((x) => typeof x === "string")) return notOurs;
  if (!["-c", "-lc", "-ic", "-lic"].includes(argv[1]) || !WRAPPERS.has(argv[2]) || argv[3] !== argv[0]) return notOurs;
  const cmd = argv.slice(4);
  if (cmd[0] !== "command") return notOurs;
  if (cmd[1] === "codex") return cannot("Codex");
  if (cmd[1] === "pi") return cannot("Pi");
  if (cmd[1] !== "claude") return cannot(app || "This agent");
  const words = ["command", "claude"];
  let mode = null;
  let i = 2;
  while (i < cmd.length) {
    const [flag, value] = [cmd[i], cmd[i + 1]];
    if (flag === "--model" && typeof value === "string" && MODEL.test(value) && !words.includes("--model")) {
      words.push(flag, value);
      i += 2;
    } else if (flag === "--permission-mode" && CLAUDE_MODES.includes(value) && mode === null) {
      mode = value;
      words.push(flag, value);
      i += 2;
    } else if (i === cmd.length - 1 && !flag.startsWith("-")) {
      i += 1; // the first message: not sent again
    } else {
      return { why: "It was started with options Herdr doesn't give, so it won't restart it." };
    }
  }
  if (mode === null) return { why: "It was started without a permission mode, so it won't restart it." };
  return { argv: [...words, "--continue"] };
}

// `astrolabe-trouble.<command>`: restart:<pane>, dismiss:<pane>, retry:<machine>.
// → { action, id } or null. Ids are the app's own: p12, a machine name.
const PANE = /^[A-Za-z0-9_-]{1,64}$/;
const MACHINE = /^[A-Za-z0-9._-]{1,64}$/;
export function commandOf(text) {
  const s = String(text ?? "");
  const [action, id, ...rest] = s.split(":");
  if (rest.length) return null;
  if ((action === "restart" || action === "dismiss") && PANE.test(id ?? "")) return { action, id };
  if (action === "retry" && MACHINE.test(id ?? "")) return { action, id };
  return null;
}
