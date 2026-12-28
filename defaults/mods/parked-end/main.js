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
// an agent status (agents have their own rule, below), a sub-agent (it has a parent), a terminal with sub-agents (ending it
// ends them), and a pinned one. An end is quiet: it is logged, and
// nothing was running. The clock starts the first time a look finds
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
//
// Agents: a parked Claude Code agent idle for the option `parked_agent_end` (hours, default 1)
// ends too, and can come back with its conversation (agents.js says which ones and why). Its
// clock also restarts when it takes another turn (core's `turn`). Before an end it is checked
// once more: nothing it started may still run, and its session must have been quiet that long.
// One that has to stay is asked again ten minutes later, and its clock carries `why`. What is
// lost: the scrollback, text typed but not sent, and jobs left in the background of its shell. An ended agent is a record in shared
// `parked-end.ended`, which the parked list shows. Commands:
//   parked-end.restore:<session>   starts it again in a new tab, or shows it if it runs already
//   parked-end.end:<terminal>      the tray's End on an agent (it may be working; the person asked).
//                                  It is listed as ended at once and ends 8 s later, so Undo loses
//                                  nothing. One that can't come back isn't ended: shared
//                                  `parked-end.cant` says why, and the tray asks first.
//   parked-end.undo:<terminal>     keeps an agent in those 8 s
//   parked-end.forget:<session>    drops the record; the conversation stays on disk
//   parked-end.unforget:<session>  puts it back
//                                  FORK(row-picks): end, undo, forget and unforget take several (a,b,c), with
//                                  one notice and one Undo for all of them.
//   parked-end.sweep               ends every parked idle shell now

import { View, div } from "gpui-kit";
import { terminals, panes, focused, layoutOptions, run, notify, shared, setShared, checking, exec, nextCommand, spaces } from "herdr";
import { CANT, ENDED, ENDING, LOOK, PS, UNDO_MS, add, bringBack, comeback, commandOf, forget, holds, inMode, prune, resting, waiting } from "./agents.js";

const KEY = "parked-end.since";
const EVERY = 60_000;
const HOUR = 3_600_000;
const LEFT = 20_000; // an end by hand this old was left behind: its window closed or the app quit
const AGAIN = 10 * 60_000; // how long an agent that had to stay is left before the next check

const idOf = (t) => t.address ?? t.terminal ?? t.id ?? null;
const local = (id) => !String(id).includes("/");
// FORK(held-close): a held space's or tab's terminals (shared "fork.held") wait for held.reopen or
// their hold's own deadline, so they are never parked ones to clock, end or sweep. Only as candidates:
// a held helper still ends with the terminal that started it, so `every` below is all of them, held too.
const unheld = (all) => {
  const items = shared("fork.held")?.items;
  const holding = new Set((Array.isArray(items) ? items : []).flatMap((i) => i.terminals ?? []));
  return (Array.isArray(all) ? all : []).filter((t) => !holding.has(idOf(t)));
};

// The option's hours as ms, or null (off, missing, not a number).
function limitMs(options, key = "parked_auto_end") {
  const hours = Number(options?.[key]);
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

const parentsOf = (all) => new Set(all.map((t) => t.parent).filter(Boolean));

// The parked list's filter, minus what `focus` (focused()) says is on screen.
function away(all, shown, focus) {
  const onScreen = new Set((Array.isArray(shown) ? shown : []).map((p) => p.terminal).filter(Boolean));
  for (const id of [focus?.terminal, focus?.shown, focus?.agent]) if (id) onScreen.add(id);
  return (Array.isArray(all) ? all : [])
    .filter((t) => idOf(t) && local(idOf(t)) && (t.state ?? "live") === "live" && !onScreen.has(idOf(t)));
}

// The parked terminals auto-end may end. `every`: whose helpers count, those left out of `all` too.
function shells(all, shown, focus, every = all) {
  const list = away(all, shown, focus);
  const parents = parentsOf(Array.isArray(every) ? every : []);
  return list.filter((t) => !keeps(t, parents));
}

// → { since, end, parked }: the clocks to keep, the terminals whose time is up, and the
// ids found parked. `prev`: ids the last look found parked (only those may end); omitted, any may.
function plan(all, shown, since, limit, now, focus = null, prev = null, every = all) {
  const next = {};
  const end = [];
  const parked = [];
  if (!limit) return { since: next, end, parked };
  const old = since && typeof since === "object" ? since : {};
  for (const t of shells(all, shown, focus, every)) {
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

// `plan` for agents → { since, due, stay }: the clocks to keep, the agents to check and end
// ({ id, path, agent, record }), and the ids of agents at rest that never end, with why.
// A due agent keeps its clock: it goes when the agent does.
function planAgents(all, shown, since, limit, now, focus = null, prev = null, every = all) {
  const next = {}, due = [], stay = {};
  if (!limit) return { since: next, due, stay };
  const parents = parentsOf(every);
  for (const t of away(all, shown, focus)) {
    const id = idOf(t), r = resting(t, parents);
    if (!r) continue;
    if (r.why) { stay[id] = r.why; continue; }
    const pid = r.agent, turn = t.turn ?? null, was = since?.[id];
    const clock = was && typeof was.at === "number" && was.pid === pid && was.turn === turn ? was : { at: now, pid, turn };
    next[id] = clock;
    if (now - clock.at >= limit && !(clock.again > now) && prev?.has(id)) due.push({ id, ...r });
  }
  return { since: next, due, stay };
}

const same = (a, b) => JSON.stringify(a ?? {}) === JSON.stringify(b ?? {});

export default class ParkedEnd extends View {
  init(_props, cx) {
    this.prev = new Set();
    this.said = {}; // why each agent at rest stays, once in the log
    this.asking = new Set(); // agents being checked
    this.forgotten = new Map(); // records just forgotten, for Undo
    if (checking()) return;
    this.settle();
    cx.timer.every(EVERY, (cx) => this.tick(cx));
    cx.spawn(async (cx) => {
      for (;;) {
        const c = commandOf(await nextCommand());
        if (c?.action === "end") cx.spawn((cx) => this.endNow(c.ids, cx));
        if (c?.action === "endpicked") cx.spawn((cx) => this.endNow(c.ids, cx, true));
        if (c?.action === "undo") for (const terminal of c.ids) this.undo(terminal);
        if (c?.action === "restore") cx.spawn((cx) => this.restore(c.session, cx));
        if (c?.action === "forget") this.forget(c.ids);
        if (c?.action === "unforget") this.unforget(c.ids);
        if (c?.action === "sweep") cx.spawn(() => this.sweep(c.by));
      }
    });
  }

  // An end the app quit in the middle of never happened: that agent still runs, so it isn't an ended one.
  // A newer one may be another window's, which is still counting.
  settle() {
    const old = (x) => !(Date.now() - x?.at < LEFT);
    const all = shared(ENDING) ?? {}, left = Object.entries(all).filter(([, e]) => !old(e));
    if (left.length < Object.keys(all).length) {
      for (const e of Object.values(all)) if (old(e)) setShared(ENDED, forget(shared(ENDED), e?.session));
      setShared(ENDING, Object.fromEntries(left));
    }
    if (shared(CANT) && !(Date.now() - shared(CANT).at < HOUR)) setShared(CANT, null);
  }

  tick(cx) {
    this.settle();
    const before = shared(KEY);
    const limit = limitMs(layoutOptions());
    const ending = shared(ENDING) ?? {};
    const every = terminals(), all = unheld(every).filter((t) => !ending[idOf(t)]); // one ended by hand has its own few seconds; FORK(held-close): unheld
    const shown = panes(), focus = focused(), now = Date.now(), prev = this.prev ?? new Set();
    const { since: shellClocks, end, parked } = plan(all, shown, before, limit, now, focus, prev, every);
    const rest = planAgents(all, shown, before, limitMs(layoutOptions(), "parked_agent_end"), now, focus, prev, every);
    const since = { ...shellClocks, ...rest.since };
    this.prev = new Set([...parked, ...Object.keys(rest.since)]);
    for (const [id, why] of Object.entries(rest.stay)) if (this.said[id] !== why) console.log(`parked-end: agent ${id} stays: ${why}`);
    this.said = rest.stay;
    const ended = shared(ENDED), left = prune(ended, all);
    if (Array.isArray(ended) && left.length !== ended.length) setShared(ENDED, left);
    // Drop the clock first: another window's copy then has none to act on.
    if (!same(since, before)) setShared(KEY, since);
    for (const terminal of end) {
      const t = all.find((x) => idOf(x) === terminal);
      const name = t?.name || t?.title || terminal;
      // In the log only: nothing was running, and a notice per shell was noise (Cameron, 2026-12-25).
      // A refused kill is reported by the app.
      console.log(`parked-end: ending ${terminal} (${name}), an idle shell parked for ${limit / HOUR} h`);
      run("terminal.kill", { terminal });
    }
    const due = rest.due.filter((one) => !this.asking.has(one.id));
    for (const one of due) this.asking.add(one.id);
    if (due.length) cx.spawn(async () => {
      try { this.tell((await Promise.all(due.map((one) => this.endAgent(one)))).filter(Boolean)); }
      finally { for (const one of due) this.asking.delete(one.id); }
    });
  }

  // One notice for all the agents a look ended.
  tell(ended) {
    if (!ended.length) return;
    const [{ name, session, hours }] = ended;
    notify(ended.length === 1
      ? { title: `Ended ${name}, idle for ${hours} h`, level: "info", verb: "Bring back", action: { name: `parked-end.restore:${session}` } }
      : { title: `Ended ${ended.length} idle agents`, level: "info", verb: "Show", action: { name: "astrolabe-asks.parked" } });
  }

  // Every idle shell the tray counted: the ones with a clock, started no later than `by`, when its question
  // was drawn. One with a job in its background stays.
  async sweep(by = null) {
    const ps = await exec("ps", PS).catch(() => null);
    if (ps?.code !== 0) return void notify({ title: "Parked", body: "Couldn't check what the shells run, so none was ended.", level: "warning" });
    const parents = new Set(ps.stdout.split("\n").map((l) => Number(l.trim().split(/\s+/)[1])));
    const { ...clocks } = shared(KEY) ?? {};
    const every = terminals(), all = shells(unheld(every), panes(), focused(), every).filter((t) => { const c = clocks[idOf(t)]; return c && (by == null || c.at <= by); }); // FORK(held-close): unheld
    const ids = all.filter((t) => !parents.has(t.pid)).map(idOf), busy = all.length - ids.length;
    for (const id of ids) delete clocks[id];
    setShared(KEY, clocks);
    console.log(`parked-end: ending ${ids.length} idle shells, asked from the tray; ${busy} with a job stay`);
    for (const terminal of ids) run("terminal.kill", { terminal });
    if (busy) notify({ title: `Kept ${busy} ${busy === 1 ? "shell" : "shells"} with a job in the background`, level: "info" });
  }

  // One session, or several.
  forget(sessions) {
    const records = (shared(ENDED) ?? []).filter((r) => [sessions].flat().includes(r.session));
    if (!records.length) return;
    for (const record of records) {
      this.forgotten.set(record.session, record);
      setShared(ENDED, forget(shared(ENDED), record.session));
    }
    notify({ title: `Forgot ${records.length > 1 ? `${records.length} agents` : records[0].name}`, level: "info", timeout: 20_000, verb: "Undo", action: { name: `parked-end.unforget:${records.map((r) => r.session).join(",")}` } });
  }

  unforget(sessions) {
    for (const session of [sessions].flat()) {
      const record = this.forgotten.get(session);
      this.forgotten.delete(session);
      if (record) setShared(ENDED, add(shared(ENDED), record, record.at));
    }
  }

  look(path, limit) {
    return exec("sh", ["-c", LOOK, "sh", path, String(Math.ceil(limit / 60_000))], { timeout: 10_000 });
  }

  // Checks an agent whose time is up, then keeps its record and ends it → what to tell, or undefined.
  async endAgent({ id, path, agent }) {
    const limit = limitMs(layoutOptions(), "parked_agent_end");
    if (!limit) return;
    let why, look, ps;
    try {
      [look, ps] = await Promise.all([this.look(path, limit), exec("ps", PS)]);
      why = holds(look, ps, agent);
    } catch (e) {
      why = "it could not be checked";
      console.log(`parked-end: checking agent ${id} failed: ${String(e?.message ?? e)}`);
    }
    // The checks took a moment: it may have been opened, given work, or ended by another window.
    const now = Date.now(), since = shared(KEY) ?? {}, clock = since[id];
    const every = terminals(), one = planAgents(unheld(every), panes(), since, limitMs(layoutOptions(), "parked_agent_end"), now, focused(), new Set([id]), every).due.find((d) => d.id === id); // FORK(held-close): unheld
    if (!clock || !one || one.agent !== agent || one.path !== path) return;
    if (shared(ENDING)?.[id]) return; // End was pressed meanwhile: its Undo comes first
    if (why) {
      if (clock.why !== why) console.log(`parked-end: agent ${id} stays: ${why}`);
      setShared(KEY, { ...since, [id]: { ...clock, why, again: now + AGAIN } });
      return;
    }
    const { [id]: _, ...others } = since;
    setShared(KEY, others);
    setShared(ENDED, add(shared(ENDED), one.record, now)); // before the kill, so it can always come back
    const { name, session } = one.record;
    console.log(`parked-end: ending agent ${id} (session ${session}), idle and parked for ${limit / HOUR} h`);
    run("terminal.kill", { terminal: id });
    return { name, session, hours: limit / HOUR };
  }

  // One terminal, or several (`picked`: they were, whatever is left of them): then one notice says so, and one more how many it had to leave.
  async endNow(terminals, cx, picked = false) {
    const ids = [terminals].flat(), begun = await Promise.all(ids.map((id) => this.begin(id, picked || ids.length > 1)));
    const going = begun.filter((b) => b?.end), stay = begun.filter((b) => b?.stays).length, asks = begun.filter((b) => b?.asks).length;
    if (asks) notify({ title: `Kept ${asks} waiting for you`, level: "info" });
    if (stay) notify({ title: `Kept ${stay} that couldn't be brought back`, body: "To end one of them anyway, end it by itself.", level: "warning" });
    if (!going.length) return;
    notify({ title: `Ended ${going.length > 1 ? `${going.length} agents` : going[0].name}`, level: "info", timeout: UNDO_MS, verb: "Undo", action: { name: `parked-end.undo:${going.map((b) => b.terminal).join(",")}` } });
    await cx.sleep(UNDO_MS);
    for (const b of going) b.end();
  }

  // Lists an agent as ended → { terminal, name, end() once Undo's time is up }, { stays } or { asks } for one of `several` that can't come back or waits for an answer, or nothing.
  async begin(terminal, several) {
    const live = () => terminals().find((x) => idOf(x) === terminal && (x.state ?? "live") === "live");
    const shown = () => panes().some((p) => p.terminal === terminal);
    const t = live();
    if (!t || shown()) return;
    const r = comeback(t);
    // It may be brought back, or run another agent, while its session is read or before Undo runs out.
    const same = () => { const x = live(); return x?.pid === t.pid && !shown() && (r.path === undefined || (x.foreground?.pid === r.agent && comeback(x).path === r.path)); };
    if (r.record) {
      const look = await this.look(r.path, HOUR).catch(() => null);
      if (look?.code !== 0) r.why = "its session was never saved, or could not be read";
      else if (look.stdout.split("\n").includes("config")) r.why = "its session is in another config folder";
    }
    if (!same() || shared(ENDING)?.[terminal]) return; // or pressed twice
    const asks = () => several && waiting(terminals()).has(terminal); // nobody chose to end that one: it was one of many
    if (asks()) return { asks: true };
    if (r.why && several) return { stays: true };
    if (r.why) return void setShared(CANT, { terminal, why: r.why, at: Date.now(), agent: t.foreground?.pid ?? null, path: t.labels?.transcript_path ?? null });
    const { session, name } = r.record;
    const at = Date.now(); // names this press: End, Undo and End again is another
    setShared(ENDED, add(shared(ENDED), r.record, at));
    setShared(ENDING, { ...shared(ENDING), [terminal]: { session, at } });
    const end = () => {
      const { [terminal]: still, ...others } = shared(ENDING) ?? {};
      if (still?.session !== session || still.at !== at) return; // kept
      if (live() && asks()) notify({ title: `Kept ${name}: it is waiting for you`, level: "info" });
      if (live() && (!same() || asks())) return void this.undo(terminal);
      setShared(ENDING, others);
      if (!live()) return; // it ended by itself, and can come back all the same
      // Its time to go starts now (bringBack's "wait"), unless it was forgotten meanwhile.
      if ((shared(ENDED) ?? []).some((x) => x.session === session)) setShared(ENDED, add(shared(ENDED), r.record, Date.now()));
      console.log(`parked-end: ending ${terminal} (session ${session}), asked from the tray`);
      run("terminal.kill", { terminal });
    };
    return { terminal, name, end };
  }

  // Keeps an agent whose end hasn't happened yet. false: there is none.
  undo(terminal) {
    const { [terminal]: was, ...others } = shared(ENDING) ?? {};
    if (!was) return false;
    setShared(ENDING, others);
    setShared(ENDED, forget(shared(ENDED), was.session));
    return true;
  }

  // Starts an ended agent again in a new tab. Its record stays until the session is seen running,
  // so a start that fails can be tried again.
  async restore(session, cx) {
    const early = Object.entries(shared(ENDING) ?? {}).find(([, e]) => e?.session === session)?.[0];
    if (early && this.undo(early)) return this.show(early);
    let b;
    while ((b = bringBack(shared(ENDED), terminals(), session, Date.now())).act === "wait") await cx.sleep(500);
    if (b.act === "busy") return;
    if (b.act === "none") return void notify({ title: "Parked", body: "That agent is no longer in the list. `claude --resume` in its folder still finds it.", level: "warning" });
    const at = this.space();
    if (!at) return;
    setShared(ENDED, b.ended);
    if (b.act === "show") return this.show(b.terminal);
    // Read now, not at the end: Claude Code writes a mode changed after the last message as it closes.
    const look = await this.look(b.record.path, HOUR).catch(() => null);
    if (look?.code !== 0) { // starting it anyway could be in a looser mode; the row stays, to try again
      setShared(ENDED, prune(shared(ENDED), terminals()).map((r) => (r.session === session ? { ...r, opening: undefined } : r)));
      console.log(`parked-end: session ${session} could not be read at ${b.record.path}`);
      return void notify({ title: "Parked", body: `Couldn't read ${b.record.name}'s saved session, so it wasn't started.`, level: "error", timeout: 86_400_000, verb: "Try again", action: { name: `parked-end.restore:${session}` } });
    }
    const { name, cwd, argv } = inMode(b.record, look);
    console.log(`parked-end: bringing back session ${session} in ${cwd}: ${JSON.stringify(argv)}`);
    run("tab.new", { space: at.id, folder: cwd, name, argv });
  }

  // The space on this computer to open something in, or undefined, said.
  space() {
    const here = spaces(), at = here.find((s) => s.id === focused()?.space && !s.machine) ?? here.find((s) => !s.machine);
    if (!at) notify({ title: "Parked", body: "No space on this computer to open it in: open one, then try again.", level: "warning" });
    return at;
  }

  // Gives a running terminal the focus, in a new tab if no pane shows it.
  show(terminal) {
    if (panes().some((p) => p.terminal === terminal)) return void run("pane.focus", { terminal });
    const at = this.space();
    if (!at) return;
    if (focused()?.space !== at.id) run("space.select", { id: at.id });
    run("terminal.keep", { terminal, place: "tab" });
  }

  render() {
    return div();
  }
}
