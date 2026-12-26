// FORK(parked-end): ending an idle parked agent and bringing it back. Pure: no herdr import, so
// scripts/fork/parked-agents.test.ts runs every function here on plain fixtures.
//
// Only an agent that can come back is ended: Claude Code, on this computer, whose terminal has the
// `transcript_path` label its status line sets (it names the session), started in the folder that
// session belongs to, because `claude --resume <id>` finds a session only from there.
//
// Shared `parked-end.ended`, newest first:
//   [{ session, name, cwd, program, argv, terminal, pid, at, opening? }]
// `opening` is when it was last asked back. A record goes once its session runs in a terminal again.

export const ENDED = "parked-end.ended";
const MOST = 50; // records kept; an older session still comes back with `claude --resume`
const OPENING_MS = 30_000; // a second press this soon is the same press

const TRANSCRIPT = /^\/.+\/projects\/([^/]+)\/([0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})\.jsonl$/;
const MODEL = /^[A-Za-z0-9][A-Za-z0-9._:/\[\]-]{0,79}$/;
const FLAGS = {
  "--model": (v) => MODEL.test(v),
  "--effort": (v) => ["low", "medium", "high", "xhigh", "max"].includes(v),
  // Never a bypass mode: such an agent comes back in the mode `claude` starts in.
  "--permission-mode": (v) => ["manual", "default", "plan", "acceptEdits", "auto"].includes(v),
};

const idOf = (t) => t?.address ?? t?.terminal ?? t?.id ?? null;
const live = (t) => (t?.state ?? "live") === "live";

// { path, folder, session } from a terminal's label, or null.
export function transcriptOf(t) {
  const raw = t?.labels?.transcript_path;
  const path = typeof raw === "string" ? raw.trim() : "";
  const m = path.split("/").includes("..") ? null : TRANSCRIPT.exec(path);
  return m ? { path, folder: m[1], session: m[2].toLowerCase() } : null;
}

// What starts the agent again, from what runs now: its model, effort and mode, then --resume.
// `command claude` when the app started it that way, else plain `claude`, so a shell function of
// that name (a launcher) runs again as it did when the person typed it.
export function backArgv(t, session) {
  const own = Array.isArray(t.argv) && t.argv.some((w, i) => w === "command" && t.argv[i + 1] === "claude");
  const words = own ? ["command", "claude"] : ["claude"];
  const argv = Array.isArray(t.foreground?.argv) ? t.foreground.argv.map(String) : [];
  const found = {};
  for (let i = 1; i < argv.length && argv[i] !== "--"; i++) {
    const eq = argv[i].startsWith("--") ? argv[i].indexOf("=") : -1;
    const flag = eq < 0 ? argv[i] : argv[i].slice(0, eq);
    if (!Object.hasOwn(FLAGS, flag)) continue;
    const value = eq < 0 ? argv[++i] : argv[i].slice(eq + 1);
    delete found[flag]; // the last one wins, as in Claude Code
    if (value !== undefined && FLAGS[flag](value)) found[flag] = value;
  }
  for (const [flag, value] of Object.entries(found)) words.push(flag, value);
  return [...words, "--resume", session];
}

const plain = (s) => String(s ?? "").replace(/[\p{Cc}\p{Cf}]/gu, "").replace(/^[^\p{L}\p{N}]+/u, "").trim();

// The record to keep for an agent at rest that can come back, or { why } it is left alone.
// null: not an agent at rest at all, so nothing to say. `parents`: ids that have sub-agents.
export function resting(t, parents) {
  if (t.status !== "idle" && t.status !== "done") return null;
  if (t.parent || parents.has(idOf(t))) return { why: "it works with other agents" };
  if (t.labels?.["herdr.pinned"]) return { why: "it is pinned" };
  if (t.labels?.["herdr.attention"]) return { why: "it needs you" };
  if (t.labels?.["astrolabe.session"]) return { why: "Chat owns it" };
  return comeback(t);
}

// How an agent comes back: { path, agent, record }, or { why } it can't.
export function comeback(t) {
  if (!["claude-code", "claude"].includes(t.report?.app)) return { why: "only Claude Code can come back" };
  const pid = t.foreground?.pid;
  if (!Number.isInteger(pid)) return { why: "its process is not known" };
  const said = transcriptOf(t);
  if (!said) return { why: "its status line sets no transcript_path label, so its session is not known" };
  const cwd = t.foreground?.cwd || t.cwd;
  if (typeof cwd !== "string" || cwd.replace(/[^A-Za-z0-9]/g, "-") !== said.folder) return { why: "it is not in the folder its session belongs to" };
  const name = [t.name, t.labels?.topic, t.title, t.template].map(plain).find(Boolean) || "Claude Code";
  return {
    path: said.path, agent: pid,
    record: { session: said.session, name: Array.from(name).slice(0, 60).join(""), cwd, program: t.program ?? null, argv: backArgv(t, said.session), terminal: idOf(t), pid: t.pid ?? null },
  };
}

// The question asked before an end, for `sh -c LOOK sh <transcript> <minutes>`. Exit 3: nothing to
// resume. "recent": the session, or a helper it started, wrote something within the limit.
// "cron": it scheduled work that only runs while it does.
export const LOOK = 'test -s "$1" || exit 3; '
  + 'test -z "$(find "$1" "${1%.jsonl}" -type f -mmin "-$2" 2>/dev/null | head -n 1)" || echo recent; '
  + 'if grep -q \'"name":"CronCreate"\' "$1"; then echo cron; fi';
export const PS = ["-axww", "-o", "pid=,ppid=,command="];

// Why the agent must stay after all, or null. `look` and `ps`: those commands' results.
export function holds(look, ps, agent) {
  if (look?.code === 3) return "its session was never saved";
  if (look?.code !== 0 || ps?.code !== 0) return "it could not be checked";
  const said = look.stdout.split("\n");
  if (said.includes("recent")) return "it was active a moment ago";
  if (said.includes("cron")) return "it has scheduled work";
  const all = new Map();
  for (const line of ps.stdout.split("\n")) {
    const m = /^\s*(\d+)\s+(\d+)\s+(.*)$/.exec(line);
    if (m) all.set(Number(m[1]), { up: Number(m[2]), command: m[3] });
  }
  if (!all.has(agent)) return "it could not be checked";
  // A command Claude Code runs is a shell that loads its snapshot. Its MCP servers aren't.
  for (const [pid, p] of all) {
    if (!p.command.includes("/shell-snapshots/snapshot-")) continue;
    for (let at = pid, left = 64; all.has(at) && left > 0; at = all.get(at).up, left--) {
      if (at === agent) return "a command it started is still running";
    }
  }
  return null;
}

const list = (ended) => (Array.isArray(ended) ? ended : []).filter((r) => r && typeof r.session === "string" && Array.isArray(r.argv));

// The terminal a session runs in now, or undefined. Not the one just ended, until it is gone.
export function runningIn(record, all) {
  return (all ?? []).find((t) => live(t) && !String(idOf(t)).includes("/") && transcriptOf(t)?.session === record.session
    && !(idOf(t) === record.terminal && (t.pid ?? null) === record.pid));
}

export function add(ended, record, now) {
  return [{ ...record, at: now }, ...list(ended).filter((r) => r.session !== record.session)].slice(0, MOST);
}

// The records whose session isn't running again.
export const prune = (ended, all) => list(ended).filter((r) => !runningIn(r, all));

export const forget = (ended, session) => list(ended).filter((r) => r.session !== session);

// One ask to bring a session back → { act: "none" | "busy" | "show" | "start", ... }.
export function bringBack(ended, all, session, now) {
  const record = list(ended).find((r) => r.session === session);
  if (!record) return { act: "none" };
  if (typeof record.opening === "number" && now - record.opening >= 0 && now - record.opening < OPENING_MS) return { act: "busy" };
  const there = runningIn(record, all) ?? all.find((t) => live(t) && idOf(t) === record.terminal && (t.pid ?? null) === record.pid);
  if (there) return { act: "show", terminal: idOf(there), ended: forget(ended, session) };
  return { act: "start", record, ended: list(ended).map((r) => (r === record ? { ...r, opening: now } : r)) };
}

// `restore:<session>`, `forget:<session>` and `end:<terminal>` → { action, session | terminal }, else null.
export function commandOf(text) {
  const end = /^end:([A-Za-z0-9_-]{1,64})$/.exec(String(text ?? ""));
  if (end) return { action: "end", terminal: end[1] };
  const m = /^(restore|forget):([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})$/.exec(String(text ?? ""));
  return m ? { action: m[1], session: m[2] } : null;
}
