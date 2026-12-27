// FORK(parked-end): ending an idle parked agent and bringing it back. Pure: no herdr import, so
// scripts/fork/parked-agents.test.ts runs every function here on plain fixtures.
//
// Only an agent that can come back is ended: Claude Code, on this computer, whose terminal has the
// `transcript_path` label its status line sets (it names the session), started in the folder that
// session belongs to, because `claude --resume <id>` finds a session only from there.
//
// Shared `parked-end.ended`, newest first:
//   [{ session, path, name, cwd, program, argv, terminal, pid, at, opening? }]
// `opening` is when it was last asked back. A record goes once its session runs in a terminal again.

export const ENDED = "parked-end.ended";
// Shared, the agents ended by hand that can still be kept: { [terminal]: { session, at } }.
export const ENDING = "parked-end.ending";
// Shared, the last agent asked to end that can't come back: { terminal, why, at }. The tray asks first.
export const CANT = "parked-end.cant";
export const UNDO_MS = 8000; // docs/fork/interactions.md
const MOST = 50; // records kept; an older session still comes back with `claude --resume`
const DYING_MS = 10_000; // how long a terminal may take to go after its end
const OPENING_MS = 30_000; // a second press this soon is the same press

const TRANSCRIPT = /^\/.+\/projects\/([^/]+)\/([0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})\.jsonl$/;
const MODEL = /^[A-Za-z0-9][A-Za-z0-9._:/\[\]-]{0,79}$/;
const MODES = ["manual", "default", "plan", "acceptEdits", "auto", "dontAsk"]; // no bypass mode
const oneOf = (values) => (v) => values.includes(v);
// Flags that start it again as they were, if the value is one of these.
const KEEP = { "--model": (v) => MODEL.test(v), "--effort": oneOf(["low", "medium", "high", "xhigh", "max"]), "--permission-mode": oneOf(MODES) };
// Flags left out: which session it was, and leave to skip permissions. true: a value follows.
const DROP = {
  "-c": false, "--continue": false, "-r": true, "--resume": true, "--session-id": true, "--fork-session": false,
  "--allow-dangerously-skip-permissions": false, "--dangerously-skip-permissions": false, "--verbose": false, "--ide": false,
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

// Whether Claude Code itself is the terminal's foreground process. A label, and maybe a status,
// outlive it: after Ctrl-Z or an exit, something else runs there.
export function inFront(t) {
  const argv = Array.isArray(t?.foreground?.argv) ? t.foreground.argv.map(String) : [];
  const isClaude = (w) => /(^|\/)claude(\.exe)?$|\/claude\/versions\/[^/]+$|\/claude-code\/cli\.js$/.test(w ?? "");
  return Number.isInteger(t?.foreground?.pid) && (isClaude(argv[0]) || (/(^|\/)(node|bun)$/.test(argv[0] ?? "") && isClaude(argv[1])));
}

// What starts the agent again, from what runs now: { argv }, or { why } it can't be the same agent.
// Its first message is not sent again. A flag not named above may be a limit on it (a tool list,
// a settings file), so such an agent stays. `command claude` when the app started it that way, else
// plain `claude`, so a shell function of that name (a launcher) runs again as when it was typed.
export function backArgv(t, session) {
  const own = Array.isArray(t.argv) && t.argv.some((w, i) => w === "command" && t.argv[i + 1] === "claude");
  const all = t.foreground.argv.map(String), words = all.slice(/(^|\/)(node|bun)$/.test(all[0]) ? 2 : 1);
  const found = {}, dirs = [];
  for (let i = 0; i < words.length && words[i] !== "--"; i++) {
    if (!words[i].startsWith("-")) continue;
    const eq = words[i].startsWith("--") ? words[i].indexOf("=") : -1;
    const flag = eq < 0 ? words[i] : words[i].slice(0, eq);
    if (flag === "--add-dir") {
      if (eq > 0) {
        const dir = words[i].slice(eq + 1);
        if (dir.startsWith("-")) return { why: "it was started with an added folder that can't be passed on" }; // it would read as a flag
        dirs.push(dir);
      }
      else while (i + 1 < words.length && !words[i + 1].startsWith("-")) dirs.push(words[++i]);
    } else if (Object.hasOwn(KEEP, flag)) {
      const value = eq < 0 ? words[++i] : words[i].slice(eq + 1);
      delete found[flag]; // the last one wins, as in Claude Code
      if (value !== undefined && KEEP[flag](value)) found[flag] = value;
    } else if (Object.hasOwn(DROP, flag)) {
      if (DROP[flag] && eq < 0 && !words[i + 1]?.startsWith("-")) i++;
    } else {
      return { why: `it was started with ${plain(flag).slice(0, 40)}, which would be lost` };
    }
  }
  return { argv: [...(own ? ["command", "claude"] : ["claude"]), ...(dirs.length ? ["--add-dir", ...dirs] : []), ...Object.entries(found).flat(), "--resume", session] };
}

// The record with the permission mode the session was last in, which may be stricter than the one
// it was started with. A bypass mode is left out. `look`: LOOK's result.
export function inMode(record, look) {
  const mode = /^mode "permissionMode":"([A-Za-z]+)"$/m.exec(look?.stdout ?? "")?.[1];
  if (!mode) return record;
  const at = record.argv.indexOf("--permission-mode");
  const argv = at < 0 ? [...record.argv] : record.argv.filter((_, i) => i !== at && i !== at + 1);
  if (MODES.includes(mode)) argv.splice(argv.indexOf("--resume"), 0, "--permission-mode", mode);
  return { ...record, argv };
}

const plain = (s) => String(s ?? "").replace(/[\p{Cc}\p{Cf}]/gu, "").trim();
const unmarked = (s) => plain(s).replace(/^[^\p{L}\p{N}]+/u, ""); // Claude's title starts with a mark

// FORK(row-picks): the ids of what waits for an answer now, itself or a helper under it, which ends with it.
export function waiting(all) {
  const by = new Map(all.map((t) => [idOf(t), t])), out = new Set();
  for (const t of all) if (t.status === "blocked" && live(t)) for (let at = t; at && !out.has(idOf(at)); at = by.get(at.parent)) out.add(idOf(at));
  return out;
}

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
  if (!inFront(t)) return { why: "something else runs in front of it" };
  const pid = t.foreground.pid;
  const said = transcriptOf(t);
  if (!said) return { why: "its status line sets no transcript_path label, so its session is not known" };
  const cwd = t.foreground?.cwd || t.cwd;
  if (typeof cwd !== "string" || cwd.replace(/[^A-Za-z0-9]/g, "-") !== said.folder) return { why: "it is not in the folder its session belongs to" };
  const back = backArgv(t, said.session);
  if (back.why) return back;
  const name = [t.name, t.labels?.topic, t.title, t.template].map(unmarked).find(Boolean) || "Claude Code";
  return {
    path: said.path, agent: pid,
    record: { session: said.session, path: said.path, name: Array.from(name).slice(0, 60).join(""), cwd, program: t.program ?? null, argv: back.argv, terminal: idOf(t), pid: t.pid ?? null },
  };
}

// The question asked before an end, for `sh -c LOOK sh <transcript> <minutes>`. Exit 3: nothing to
// resume. "recent": the session, or a helper it started, wrote something within the limit.
// "cron": it scheduled work that only runs while it does. "config": its session is not in the
// config folder a new `claude` would look in. "mode …": the permission mode of its last message.
export const LOOK = 'test -s "$1" || exit 3; '
  + 'test -z "$(find "$1" "${1%.jsonl}" -type f -mmin "-$2" 2>/dev/null | head -n 1)" || echo recent; '
  + 'if grep -q \'"name":"CronCreate"\' "$1"; then echo cron; fi; '
  + 'c=${CLAUDE_CONFIG_DIR:-$HOME/.claude}; test "${1%/projects/*}" = "${c%/}" || echo config; '
  + 'm=$(grep -o \'"permissionMode":"[A-Za-z]*"\' "$1" | tail -n 1); test -z "$m" || echo "mode $m"';
export const PS = ["-axww", "-o", "pid=,ppid=,command="];

// Why the agent must stay after all, or null. `look` and `ps`: those commands' results.
export function holds(look, ps, agent) {
  if (look?.code === 3) return "its session was never saved";
  if (look?.code !== 0 || ps?.code !== 0) return "it could not be checked";
  const said = look.stdout.split("\n");
  if (said.includes("config")) return "its session is in another config folder";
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
  return (all ?? []).find((t) => live(t) && inFront(t) && !String(idOf(t)).includes("/") && transcriptOf(t)?.session === record.session
    && !(idOf(t) === record.terminal && (t.pid ?? null) === record.pid));
}

export function add(ended, record, now) {
  return [{ ...record, at: now }, ...list(ended).filter((r) => r.session !== record.session)].slice(0, MOST);
}

// The records whose session isn't running again.
export const prune = (ended, all) => list(ended).filter((r) => !runningIn(r, all));

export const forget = (ended, session) => list(ended).filter((r) => r.session !== session);

// One ask to bring a session back → { act: "none" | "busy" | "wait" | "show" | "start", ... }.
// "wait": its old terminal is still going away; ask again in a moment.
export function bringBack(ended, all, session, now) {
  const record = list(ended).find((r) => r.session === session);
  if (!record) return { act: "none" };
  if (typeof record.opening === "number" && now - record.opening >= 0 && now - record.opening < OPENING_MS) return { act: "busy" };
  const old = all.find((t) => live(t) && idOf(t) === record.terminal && (t.pid ?? null) === record.pid);
  if (old && now - record.at < DYING_MS) return { act: "wait" };
  const there = runningIn(record, all) ?? old; // the end was refused
  if (there) return { act: "show", terminal: idOf(there), ended: forget(ended, session) };
  return { act: "start", record, ended: list(ended).map((r) => (r === record ? { ...r, opening: now } : r)) };
}

// `end:<terminal>`, `undo:<terminal>`, `restore:<session>`, `forget:<session>`, `unforget:<session>` and
// `sweep` or `sweep:<ms>` → { action, ids | session | by }, else null. FORK(row-picks): end, undo, forget and
// unforget take several, with commas between. `endpicked:` is `end:` for what was picked as one of many: it leaves
// alone what can't come back or waits for an answer.
const TERMINAL = /^[A-Za-z0-9_-]{1,64}$/;
export function commandOf(text) {
  const sweep = /^sweep(?::(\d{1,15}))?$/.exec(String(text ?? ""));
  if (sweep) return { action: "sweep", by: sweep[1] ? Number(sweep[1]) : null };
  const [, action, rest] = /^([a-z]+):(.+)$/.exec(String(text ?? "")) ?? [];
  const session = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
  if (action === "restore") return session.test(rest) ? { action, session: rest } : null;
  const one = new Map([["end", TERMINAL], ["endpicked", TERMINAL], ["undo", TERMINAL], ["forget", session], ["unforget", session]]).get(action), ids = one ? [...new Set(rest.split(","))] : [];
  return ids.length && ids.every((id) => one.test(id)) ? { action, ids } : null;
}
