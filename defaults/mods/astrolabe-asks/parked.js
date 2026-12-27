// FORK(move): what Parked lists. Pure: no herdr import, so the tests run it on fixtures.
//
// Parked: terminals on this computer that are running with no pane, the ones park-pane (Cmd+W) put
// away, plus any sub-agent nobody gave a pane. A remote address is "<machine>/<id>".
// FORK(parked-end): and the agents that ended and can come back with their conversation.

import { clean } from "./rows.js";

const HOUR = 3_600_000;
export const idOf = (t) => t.address ?? t.terminal ?? t.id ?? null;
const local = (id) => !String(id).includes("/");
const live = (t) => (t.state ?? "live") === "live";
const listed = (x) => (Array.isArray(x) ? x : []);

// FORK(row-picks): the ids of what waits for an answer now, itself or a helper under it, which ends with it.
export function waiting(all) {
  const by = new Map(all.map((t) => [idOf(t), t])), out = new Set();
  for (const t of all) if (t.status === "blocked" && live(t)) for (let at = t; at && !out.has(idOf(at)); at = by.get(at.parent)) out.add(idOf(at));
  return out;
}

const tilde = (p, home) => (p && home && (p === home || p.startsWith(`${home}/`)) ? `~${p.slice(home.length)}` : p ?? "");
// "Claude · astrolabe": the program, and the folder an agent works in by its name alone.
const about = (program, cwd, home) => {
  const agent = Boolean(program?.agent);
  const name = program?.shell ? "shell" : String(program?.name ?? "").replace(/^Claude Code$/, "Claude");
  return [name, agent ? tilde(cwd, home).split("/").pop() : tilde(cwd, home)].filter(Boolean).join(" · ");
};

// The running ones → [{ id, status, shell, kids, title, sub }]. `ending`: shared `parked-end.ending`; an
// agent in its last seconds is listed as ended already.
// FORK(held-close): `held` is shared "fork.held": a listed hold's terminals come back with held.reopen;
// one whose hold is lost (held.json gone) shows here, so it never runs unseen.
export function parkedRows(terminals, panes, ending, home, held = null) {
  const holding = new Set(listed(held?.items).flatMap((i) => i.terminals ?? []));
  const shown = new Set(listed(panes).map((p) => p.terminal).filter(Boolean));
  const all = listed(terminals);
  const parents = new Set(all.map((t) => t.parent).filter(Boolean));
  return all
    .filter((t) => idOf(t) && local(idOf(t)) && live(t) && !shown.has(idOf(t)) && !ending?.[idOf(t)] && !holding.has(idOf(t)))
    .map((t) => ({
      id: idOf(t), status: t.status ?? null, shell: t.program?.shell === true, kids: parents.has(idOf(t)),
      title: clean(t.name || t.template || t.title || t.program?.name || idOf(t), 80),
      sub: clean([about(t.program, t.cwd, home), t.parent ? `under ${t.parent}` : ""].filter(Boolean).join(" · ")),
    }));
}

// The ended ones (shared `parked-end.ended`), newest first → [{ id: session, ended: when, title, sub }].
// One whose terminal is still going away isn't listed until it is gone, unless Undo can still keep it.
export function endedRows(ended, terminals, ending, home) {
  const running = new Map(listed(terminals).filter(live).map((t) => [idOf(t), t.pid ?? null]));
  return listed(ended)
    .filter((r) => r && typeof r === "object")
    .filter((r) => ending?.[r.terminal]?.session === r.session || !(running.has(r.terminal) && running.get(r.terminal) === r.pid))
    .map((r) => ({ id: r.session, ended: r.at, title: clean(r.name, 80), sub: clean(about({ agent: true, ...r.program }, typeof r.cwd === "string" ? r.cwd : "", home)) }));
}

// "6m", "2h", "3d", for the right end of a row; "" under a minute.
export function shortAge(ms) {
  const m = Math.max(0, Math.floor((Number(ms) || 0) / 60_000));
  if (m < 60) return m ? `${m}m` : "";
  return m < 2880 ? `${Math.floor(m / 60)}h` : `${Math.floor(m / 1440)}d`;
}

export const endedAgo = (at, now) => (shortAge(now - at) ? `ended ${shortAge(now - at)} ago` : "ended just now");

// parked-end's limit (ms) from the layout option, or null when off. A copy of parked-end's `limitMs`
// (pinned equal by scripts/fork-mods.test.ts).
export function limitMs(options, key = "parked_auto_end") {
  const hours = Number(options?.[key]);
  return Number.isFinite(hours) && hours > 0 ? hours * HOUR : null;
}

// "ends in 3h" for a terminal parked-end keeps a clock for (shared `parked-end.since`), else null.
export function endsIn(clock, limit, now) {
  if (!limit || !clock || typeof clock.at !== "number") return null;
  const left = Math.max(0, limit - (now - clock.at));
  if (left === 0 && clock.why) return `stays: ${clean(clock.why)}`; // an agent parked-end checked and left
  const m = Math.ceil(left / 60_000);
  if (m < 1) return "ends soon";
  return m < 60 ? `ends in ${m}m` : `ends in ${Math.round(m / 60)}h`;
}

// Idle shells: the ones parked-end keeps a clock for. This many get one button for all of them.
export const SWEEP_FROM = 3;
export const idleShells = (rows, clocks) => rows.filter((r) => r.shell && !r.status && clocks?.[r.id]);

// Why parked-end won't end this agent without asking (shared `parked-end.cant`), or null once another agent,
// or another session, runs in that terminal: the reason was about the one before.
export function refusal(cant, id, terminals) {
  if (!cant || cant.terminal !== id) return null;
  const t = listed(terminals).find((x) => idOf(x) === id);
  return t && (t.foreground?.pid ?? null) === cant.agent && (t.labels?.transcript_path ?? null) === cant.path ? cant.why : null;
}

// What End asks before it ends this row → { title, says }, or null when it can be undone: an agent that
// can come back. `cant`: why parked-end said it can't.
export function endAsk(row, cant = null) {
  if (cant) return { title: `End ${row.title}?`, says: `It can't be brought back: ${clean(cant)}.` };
  if (row.status && !row.kids) return null;
  if (row.kids) return { title: `End ${row.title} and its helpers?`, says: "The helpers can't be brought back." };
  return { title: `End ${row.title}?`, says: row.shell ? "A shell can't be brought back." : "It stops, and can't be brought back." };
}
