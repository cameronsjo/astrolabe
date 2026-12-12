// FORK(parked-end): end a parked terminal that isn't an agent once it has been parked
// for the layout option `parked_auto_end` (hours; Settings › Look on the astrolabe
// layout, default 4). A layout without the option, or "off", ends nothing.
//
// "Parked" is the parked list's own test (on this computer, live, no pane shows it).
// Agents are never ended: a terminal with an agent status, a sub-agent (it has a
// parent), or a pinned one is left alone. The clock starts the first time a look finds
// the terminal parked and restarts when it gets a pane again or its process changes
// (pid), so a terminal id reused by a new core starts fresh. The clocks are kept in
// shared `parked-end.since` ({<address>: {at, pid}}), persisted, so a restart doesn't
// reset them, and the parked list reads them to show the time left.
//
// Runs in the background with no block of its own (src/window/fork_mods.rs) and looks
// once a minute; the first look waits a minute, so panes have loaded. With two windows
// each copy looks, but a copy drops a terminal's clock before ending it, so the other
// finds no clock and never ends it twice.

import { View, div } from "gpui-kit";
import { terminals, panes, layoutOptions, run, shared, setShared, checking } from "herdr";

const KEY = "parked-end.since";
const EVERY = 60_000;
const HOUR = 3_600_000;

const idOf = (t) => t.address ?? t.terminal ?? t.id ?? null;
const local = (id) => !String(id).includes("/");

// The option's hours as ms, or null (off, missing, not a number).
function limitMs(options) {
  const hours = Number(options?.parked_auto_end);
  return Number.isFinite(hours) && hours > 0 ? hours * HOUR : null;
}

// An agent, or something an agent runs or the person pinned: never auto-ended.
function keeps(t) {
  return t.status != null || Boolean(t.parent) || Boolean(t.labels?.["herdr.pinned"]);
}

// The parked terminals auto-end may end: the parked list's filter, minus `keeps`.
function shells(all, shown) {
  const inPane = new Set((Array.isArray(shown) ? shown : []).map((p) => p.terminal).filter(Boolean));
  return (Array.isArray(all) ? all : [])
    .filter((t) => idOf(t) && local(idOf(t)) && (t.state ?? "live") === "live" && !inPane.has(idOf(t)) && !keeps(t));
}

// → { since, end }: the clocks to keep and the terminals whose time is up.
function plan(all, shown, since, limit, now) {
  const next = {};
  const end = [];
  if (!limit) return { since: next, end };
  const old = since && typeof since === "object" ? since : {};
  for (const t of shells(all, shown)) {
    const id = idOf(t);
    const pid = t.pid ?? null;
    const prev = old[id];
    const at = prev && typeof prev.at === "number" && prev.pid === pid ? prev.at : now;
    if (now - at >= limit) end.push(id);
    else next[id] = { at, pid };
  }
  return { since: next, end };
}

const same = (a, b) => JSON.stringify(a ?? {}) === JSON.stringify(b ?? {});

export default class ParkedEnd extends View {
  init(_props, cx) {
    if (checking()) return;
    cx.timer.every(EVERY, () => this.tick());
  }

  tick() {
    const before = shared(KEY);
    const { since, end } = plan(terminals(), panes(), before, limitMs(layoutOptions()), Date.now());
    // Drop the clock first: another window's copy then has none to act on.
    if (!same(since, before)) setShared(KEY, since);
    for (const terminal of end) run("terminal.kill", { terminal });
  }

  render() {
    return div();
  }
}
