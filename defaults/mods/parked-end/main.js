// FORK(parked-end): end a parked idle shell once it has been parked for the layout
// option `parked_auto_end` (hours; Settings › Look on the astrolabe layout, default 4).
// A layout without the option, or "off", ends nothing.
//
// "Parked" is the parked list's own test (on this computer, live, no pane shows it),
// and not the focused terminal or a shown replacement. "Idle shell": core's foreground
// process is the terminal's own process (same pid, so not a subshell or a script it
// forked), the app resolves it as a shell (`program.shell`), and its arguments are only
// flags with no `-c` or script (`bash x.sh` is a running script). So a dev server, an
// editor, ssh, a script or an agent that hasn't reported yet is never ended. Not seen,
// so ended with the shell: a job left in the background (`cmd &`, a Ctrl-Z), and the
// shell itself busy in a builtin (`wait`, `read` in a sourced script). Brought back and
// parked again within one look keeps its old clock. Also left alone: anything with
// an agent status, a sub-agent (it has a parent), a terminal with sub-agents (ending it
// ends them), and a pinned one. Each end posts a notice naming it. The clock starts the first time a look finds
// the terminal parked and restarts when it gets a pane again or its process changes
// (pid), so a terminal id reused by a new core starts fresh. The clocks are kept in
// shared `parked-end.since` ({<address>: {at, pid}}), persisted, so a restart doesn't
// reset them, and the parked list reads them to show the time left.
//
// Runs in the background with no block of its own (src/window/fork_mods.rs) and looks
// once a minute; the first look waits a minute, and a terminal ends only when this copy's
// last look also found it parked, so a stale clock can't end one before panes load. With two windows
// each copy looks, but a copy drops a terminal's clock before ending it, so the other
// finds no clock and never ends it twice.

import { View, div } from "gpui-kit";
import { terminals, panes, focused, layoutOptions, run, notify, shared, setShared, checking } from "herdr";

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

// The shell itself at its prompt: core's foreground process is the terminal's own, and
// its argv is a shell name with flags only (`-zsh`, `bash -l`), no `-c` and no script.
function atPrompt(t) {
  const fg = t.foreground;
  const argv = Array.isArray(fg?.argv) ? fg.argv : [];
  if (!argv.length || fg.pid == null || fg.pid !== t.pid) return false;
  // Short flags without `c`; long flags without a value or a command (fish's `--command=`).
  return argv.slice(1).every((a) => typeof a === "string" && (a.startsWith("--")
    ? !a.includes("=") && !/command/i.test(a)
    : a.startsWith("-") && !a.includes("c")));
}

// Anything but an idle shell nobody pinned: never auto-ended. `parents`: ids that have sub-agents.
function keeps(t, parents) {
  return t.status != null || Boolean(t.parent) || parents.has(idOf(t)) || Boolean(t.labels?.["herdr.pinned"])
    || !atPrompt(t) || t.program?.shell !== true || t.program?.agent === true;
}

// The parked terminals auto-end may end: the parked list's filter, minus `keeps` and
// what `focus` (focused()) says is on screen.
function shells(all, shown, focus) {
  const list = Array.isArray(all) ? all : [];
  const onScreen = new Set((Array.isArray(shown) ? shown : []).map((p) => p.terminal).filter(Boolean));
  for (const id of [focus?.terminal, focus?.shown]) if (id) onScreen.add(id);
  const parents = new Set(list.map((t) => t.parent).filter(Boolean));
  return list
    .filter((t) => idOf(t) && local(idOf(t)) && (t.state ?? "live") === "live" && !onScreen.has(idOf(t)) && !keeps(t, parents));
}

// → { since, end, parked }: the clocks to keep, the terminals whose time is up, and the
// ids found parked. `prev`: ids the last look found parked (only those may end); omitted, any may.
function plan(all, shown, since, limit, now, focus = null, prev = null) {
  const next = {};
  const end = [];
  const parked = [];
  if (!limit) return { since: next, end, parked };
  const old = since && typeof since === "object" ? since : {};
  for (const t of shells(all, shown, focus)) {
    const id = idOf(t);
    const pid = t.pid ?? null;
    const clock = old[id];
    const at = clock && typeof clock.at === "number" && clock.pid === pid ? clock.at : now;
    parked.push(id);
    if (now - at >= limit && (!prev || prev.has(id))) end.push(id);
    else next[id] = { at, pid };
  }
  return { since: next, end, parked };
}

const same = (a, b) => JSON.stringify(a ?? {}) === JSON.stringify(b ?? {});

export default class ParkedEnd extends View {
  init(_props, cx) {
    this.prev = new Set();
    if (checking()) return;
    cx.timer.every(EVERY, () => this.tick());
  }

  tick() {
    const before = shared(KEY);
    const limit = limitMs(layoutOptions());
    const all = terminals();
    const { since, end, parked } = plan(all, panes(), before, limit, Date.now(), focused(), this.prev ?? new Set());
    this.prev = new Set(parked);
    // Drop the clock first: another window's copy then has none to act on.
    if (!same(since, before)) setShared(KEY, since);
    for (const terminal of end) {
      const t = all.find((x) => idOf(x) === terminal);
      const name = t?.name || t?.title || terminal;
      // Says who ended it: otherwise a terminal just vanishes. A refused kill is reported by the app.
      console.log(`parked-end: ending ${terminal} (${name}), an idle shell parked for ${limit / HOUR} h`);
      notify({ title: "Parked", body: `Ended ${name} (${terminal}): an idle shell parked for ${limit / HOUR} h.`, level: "info" });
      run("terminal.kill", { terminal });
    }
  }

  render() {
    return div();
  }
}
