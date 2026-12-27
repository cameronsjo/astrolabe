// FORK(astrolabe-actions): the one way an Astrolabe pane runs something that takes time. A pane says
// what to run and what to call it; busy, Stop, the time limit, the error and Try again come with it.
// The rules are in docs/fork/interactions.md, and the Interaction guide pane draws every state from
// this file. Every mod that uses it keeps a byte-for-byte copy, as it does tokens.js
// (scripts/fork/astrolabe-actions.test.ts holds the copies equal).
//
//   this.recap = action({ id: "timeline-recap", label: "Recap", doing: "Recapping", done: "Recapped",
//     limit: 600_000, stopped: "Nothing was saved.", run: async (go) => { ... } });
//   in render: this.recap.view(t)
//
// `run(go, ...args)` runs its commands through `go`:
//   go.exec(cmd, args, opts)        exec, ended by Stop, by the limit and by the pane closing.
//   go.must(cmd, args, opts, says)  the same, and a failed command fails the action with `says`.
//   go.commit()                     from here on it saves: Stop and the limit go away, and closing the
//                                   pane lets the command in hand finish. Nothing after that command
//                                   runs then, so make a save one step.
//   go.check()                      call it after other slow work: a stopped run goes no further.
//   go.cx                           the run's context, for `sleep` and `notify`.
// Throw `failure(says, details)` for an error with a plain sentence. `on` (another machine) works, but
// a command there can't be ended from here, so while one runs there is no Stop.

import { div, svg } from "gpui-kit";
import { copyId, exec, execStoppable, nextCommand, settings } from "herdr";
import { TEXT, RADIUS, PRESS, STATE, lift, liftText, sink, dim, dimMore } from "./tokens.js";

// The clock (ms), the same for every action. A quick one never flashes a spinner, and a slow one
// always shows it is alive.
//   spin: the spinner and Stop appear. time: the elapsed time appears. done: how long the tick stays.
//   ending: how long to wait for work that won't end before calling it stopped.
export const CLOCK = Object.freeze({ spin: 300, time: 5_000, done: 2_000, ending: 3_000, stopped: 8_000 });

const SPINNER = "mods/workspace-chrome/spinner.svg";
const EXEC_MAX = 600_000; // the longest the app lets a command run (EXEC_MAX in src/mods.rs)
const DETAILS_MAX = 4_000; // characters of raw output kept for Details
const ENDED = Symbol("ended"); // thrown inside a run that was stopped, so nothing after it happens

// An error that reads as one plain sentence, with the raw output kept apart for Details.
export function failure(says, details = "") {
  return Object.assign(new Error(says), { says, details: String(details) });
}

// Text without what a person can't see: colour codes, control characters, and marks that hide or turn
// text around. What a command printed is drawn and can be copied into a terminal.
const inked = (text) => String(text).replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "")
  .replace(/(?![\n\t])[\p{Cc}\p{Cf}\p{Cs}\p{Co}\p{Cn}\p{Zl}\p{Zp}\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2800\u3164\ufe00-\ufe0f\uffa0\u{e0100}-\u{e01ef}]/gu, "");

// 42_000 → "0:42".
export function elapsed(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

// 600_000 → "10 minutes".
export function span(ms) {
  const [n, unit] = ms >= 86_400_000 ? [Math.round(ms / 86_400_000), "day"] : ms >= 3_600_000 ? [Math.round(ms / 3_600_000), "hour"] : ms >= 60_000 ? [Math.round(ms / 60_000), "minute"] : [Math.round(ms / 1000), "second"];
  return `${n} ${unit}${n === 1 ? "" : "s"}`;
}

// Redraws while something runs: when its spinner is due, then every second once its time shows.
export function pulse(cx, going) {
  const tick = (cx) => {
    if (!going()) return;
    cx.notify();
    cx.timer.after(1000, tick);
  };
  cx.timer?.after?.(CLOCK.spin, tick);
}

const WORDS = ["id", "label", "doing", "stopped"];

// One button's work. A missing word throws here, in the pane's init, so a pane can't ship without it.
//   id: its element id. label: the verb. doing: the "-ing" word, no dots. done: the past word, shown
//   for a moment; leave it out when the pane itself shows the result. limit: ms before it is stopped.
//   stopped: what a stop leaves behind ("Nothing was saved."). failed: the sentence for an error that
//   brings none of its own. again(cx): what Try again does, when it must start afresh (a message read
//   from its box) and not run again with the same `args`.
export function action(spec) {
  const missing = WORDS.filter((w) => typeof spec[w] !== "string" || !spec[w]);
  if (!(spec.limit > 0 && spec.limit <= EXEC_MAX)) missing.push("limit (at most 10 minutes)");
  if (typeof spec.run !== "function") missing.push("run");
  if (missing.length) throw new Error(`action ${spec.id ?? "?"} needs ${missing.join(", ")} (docs/fork/interactions.md)`);
  return new Action(spec);
}

// What a pane reads to fill itself: the same clock, drawn over the whole pane until the first answer.
//   id, doing ("Reading the tracker"), limit, failed ("The tracker didn't answer."), run(go) → value.
//   `value` keeps the last answer, so a failed refresh never empties the pane.
export function load(spec) {
  if (typeof spec.failed !== "string" || !spec.failed) throw new Error(`load ${spec.id ?? "?"} needs failed (docs/fork/interactions.md)`);
  return action({ label: "Try again", stopped: "Nothing was loaded.", stays: true, ...spec });
}

// The same action for many things (one per session, per task), each with its own lock.
//   alone: only one is on screen at a time, so they share the id.
export function actions(spec) {
  action(spec);
  const by = new Map();
  return {
    of(key) {
      if (!by.has(key)) by.set(key, action({ ...spec, id: spec.alone ? spec.id : `${spec.id}-${key}` }));
      return by.get(key);
    },
  };
}

// What each copy of the mod has: the runs whose Stop it drew, and whether it reads its commands. Two
// panes of one mod share this file's state, so it is per copy.
const COPIES = new Map();
function here() {
  // What is no longer on screen goes, or its runs would keep a closed pane.
  for (const { runs } of COPIES.values()) for (const run of runs) if (!shown(run)) runs.delete(run);
  return mine();
}

function mine() {
  const id = copyId();
  if (!COPIES.has(id)) COPIES.set(id, { runs: new Set(), reading: false, ids: [], drawing: false, handle: null, at: null, taking: false, held: false });
  return COPIES.get(id);
}

// A button the keyboard can reach. Tab goes through a pane's buttons in the order they were drawn,
// and Return presses the one with the ring. Only that one can take the keyboard: a click on any other
// is a click on the pane, as before. Build a button only where it is shown: Tab counts it either way.
// Exported for a clickable piece of a pane that isn't a pill, like a tab: `label` is its one child.
//   small: as for button(). The ring takes its width from the side padding, so nothing moves.
//   primary: filled in the ring's own color, so a gap parts the two.
export function reach(el, t, id, label, small = false, primary = false) {
  const copy = mine();
  // A draw is one piece of work, so the first button after it starts a new list.
  if (!copy.drawing) {
    copy.ids = [];
    copy.drawing = true;
    Promise.resolve().then(() => { copy.drawing = false; });
  }
  if (!copy.ids.includes(id)) copy.ids.push(id); // a pane may build a line twice to see if there is one
  if (!copy.handle || copy.at !== id) return el.child(label);
  copy.held = true;
  const inset = small ? 8 : 12;
  // "Ring" tells the app that Return is this button's, not the pane's rows' (src/window/fork_rows.rs).
  const ringed = el.key_context("Ring").track_focus(copy.handle).border(2).border_color("#00000000");
  if (!primary) return ringed.px(inset - 2).focus((s) => s.border_color(t.foreground)).child(label);
  return ringed.px(2).focus((s) => s.border_color(t.foreground).bg(t.background))
    .child(div().flex().items_center().h(small ? 16 : 20).px(inset - 4).rounded(RADIUS.control - 4).bg(t.solid).child(label));
}

// Tab (1) or Shift-Tab (-1), from the app: the ring goes to the next button, round and round.
// One that can't be shown soon after the press is dropped: the person may be typing elsewhere by then.
const SOON = 400;
function step(cx, copy, by, pressed) {
  if (!copy.ids.length) return;
  const has = copy.taking || Boolean(copy.handle?.is_focused());
  const from = has ? copy.ids.indexOf(copy.at) : -1;
  copy.at = copy.ids[from < 0 ? (by > 0 ? 0 : copy.ids.length - 1) : (from + by + copy.ids.length) % copy.ids.length];
  copy.handle ??= cx.focus_handle();
  cx.notify();
  if (has) return;
  // The app takes the keyboard back from a handle that isn't on screen, so the button is drawn first.
  copy.taking = true;
  copy.held = false;
  const take = () => cx.timer.after(20, () => {
    const late = Date.now() - pressed >= SOON;
    if (!copy.held && !late) return take();
    copy.taking = false;
    if (!late) copy.handle.focus();
  });
  take();
}

// Whether a run's Stop is on screen. A run redraws its pane every second (pulse), so one not drawn
// since belongs to something the pane no longer shows.
const shown = (run) => run.canStop() && Date.now() - (run.now.drawn ?? 0) < 1_500;

// Reads what the app sends this copy. `pane.stop` (⌘.) arrives as "stop:<when it was pressed>" and
// presses each Stop on screen; Tab arrives as "tab:<when>" or "back:<when>". `other(text, cx)` gets everything else. A copy has one reader, and the
// first run starts it, so a pane with commands of its own calls this in init() before any run.
export function commands(cx, other = null) {
  const copy = here();
  if (copy.reading && other) throw new Error("commands() must come before the pane's first run (docs/fork/interactions.md)");
  if (copy.reading) return;
  copy.reading = true;
  cx.spawn(async (cx) => {
    for (;;) {
      const text = String(await nextCommand());
      const [, key, when] = /^(stop|tab|back):(\d+)$/.exec(text) ?? [];
      // One failed command must not end the reader. A press can wait here until something runs: it was
      // never meant for that run.
      try {
        if (!key) await other?.(text, cx);
        else if (key === "stop") { for (const run of [...copy.runs]) if (shown(run) && run.now.at <= Number(when)) run.stop(cx); }
        else if (Date.now() - Number(when) < SOON) step(cx, copy, key === "tab" ? 1 : -1, Number(when));
      } catch (e) { console.log(`${text}: ${e?.message ?? e}`); }
    }
  });
}

class Action {
  constructor(spec) {
    this.spec = spec;
    this.state = "ready"; // ready, working, saving, stopping, stopped, done, failed
    this.now = null; // the run in hand; an older one that answers late is ignored
    this.error = null; // { says, details }
    this.value = undefined; // what the last good run returned
    this.at = null; // when it did
    this.open = false; // Details
    this.copied = false;
  }

  busy() {
    return this.state === "working" || this.state === "saving" || this.state === "stopping";
  }

  // Starts it, unless it is already going. `args` go to run(), now and on Try again.
  start(cx, ...args) {
    return this.begin(cx, args, false);
  }

  // Runs it on the pane's own clock. What the last run said stays until this one ends, so a failure
  // doesn't blink out and back each time.
  tick(cx, ...args) {
    return this.begin(cx, args, true);
  }

  begin(cx, args, quiet) {
    if (this.busy()) return false;
    const again = !quiet && (this.state === "failed" || this.state === "stopped");
    const now = { at: Date.now(), args, again, commands: new Set(), remote: 0, saving: false, over: null };
    this.now = now;
    this.state = "working";
    if (!quiet) {
      this.error = null;
      this.open = false;
    }
    commands(cx);
    cx.timer?.after?.(this.spec.limit, (cx) => this.end(cx, now, "late"));
    pulse(cx, () => this.now === now && this.busy());
    cx.notify();
    cx.spawn(async (cx) => {
      try {
        const value = await this.spec.run(this.go(cx, now), ...args);
        if (now.over) this.settle(cx, now);
        else if (this.now === now) this.finish(cx, now, value);
      } catch (e) {
        // A command cut off at the app's own limit fails at the same moment as this one's.
        if (!now.over && Date.now() - now.at >= this.spec.limit) this.end(cx, now, "late");
        if (now.over) this.settle(cx, now);
        else if (this.now === now) this.fail(cx, now, e);
      }
    });
    return true;
  }

  go(cx, now) {
    const check = () => { if (now.over) throw ENDED; };
    const run = async (command, args = [], { on = null, ...opts } = {}) => {
      check();
      const left = Math.max(1000, this.spec.limit - (Date.now() - now.at));
      // A little past the limit, so it is the limit that ends the command and says so.
      const timeout = opts.timeout ?? Math.min(EXEC_MAX, now.saving ? EXEC_MAX : left + 5_000);
      // A save finishes even if the pane closes, and nothing here can end a command on another machine.
      if (on || now.saving) {
        now.remote += 1;
        cx.notify();
        let out;
        try {
          out = await exec(command, args, { ...opts, on, timeout });
        } finally {
          now.remote -= 1;
          cx.notify();
        }
        check();
        return out;
      }
      const work = execStoppable(command, args, { ...opts, timeout });
      now.commands.add(work);
      try {
        const out = await work;
        check();
        if (out === null) throw ENDED;
        return out;
      } finally {
        now.commands.delete(work);
      }
    };
    return {
      cx,
      check,
      exec: run,
      must: async (command, args, opts, says) => {
        const out = await run(command, args, opts);
        if (out.code !== 0) throw failure(says, out.stderr.trim() || out.stdout.trim() || `${command} ended with code ${out.code}`);
        return out;
      },
      commit: () => {
        check();
        now.saving = true;
        this.state = "saving";
        cx.notify();
      },
    };
  }

  // The person pressed Stop.
  stop(cx) {
    if (this.canStop()) this.end(cx, this.now, "stopped");
  }

  canStop() {
    return this.state === "working" && this.now.remote === 0 && this.spec.limit > CLOCK.time;
  }

  // Ends a run, on Stop or at the limit. It reads "Stopping" until the work has really ended.
  end(cx, now, why) {
    if (this.now !== now || now.over || now.saving || this.state !== "working") return;
    now.over = why;
    now.away = now.remote > 0;
    this.state = "stopping";
    for (const work of now.commands) work.cancel();
    cx.timer?.after?.(CLOCK.ending, (cx) => this.settle(cx, now));
    cx.notify();
  }

  // Forgets a run nobody waits for any more: the pane moved on to something else. A save goes on.
  drop() {
    if (this.state === "saving") return;
    if (this.busy()) {
      this.now.over = "dropped";
      for (const work of this.now.commands) work.cancel();
    }
    this.now = null;
    this.state = "ready";
    this.error = null;
    this.open = false;
  }

  settle(cx, now) {
    if (this.now !== now || this.state !== "stopping") return;
    const { limit, stopped } = this.spec;
    this.state = now.over === "late" ? "failed" : "stopped";
    // What a stop left behind is news for a while. A pane that never loaded keeps saying it.
    if (now.over !== "late" && !this.spec.stays) cx.timer?.after?.(CLOCK.stopped, (cx) => { if (this.now === now && this.state === "stopped") { this.state = "ready"; cx.notify(); } });
    if (now.over === "late") this.error = { says: now.away ? `No answer in ${span(limit)}. It may still be running on the other machine.` : `Stopped after ${span(limit)}. ${stopped}`, details: "" };
    cx.notify();
  }

  finish(cx, now, value) {
    this.value = value;
    this.error = null;
    this.at = Date.now();
    this.state = this.spec.done ? "done" : "ready";
    if (this.spec.done) cx.timer?.after?.(CLOCK.done, (cx) => { if (this.now === now && this.state === "done") { this.state = "ready"; cx.notify(); } });
    cx.notify();
  }

  fail(cx, now, e) {
    // Whatever else it had started ends too, or it could overlap with Try again.
    now.over = "failed";
    for (const work of now.commands) work.cancel();
    this.report(e);
    cx.notify();
  }

  // Shows a failure as this action's own, with its Try again. For work the pane also does by itself,
  // such as a timed read, whose Try again is this action.
  report(e) {
    if (this.busy() && !this.now.over) return;
    const says = e?.says ?? this.spec.failed ?? `${this.spec.label} didn't work.`;
    const details = e === ENDED ? "" : e?.says ? e.details : String(e?.message ?? e);
    this.state = "failed";
    // Cut by whole characters, or half an emoji could make the pane throw.
    this.error = { says: inked(says), details: Array.from(inked(details)).slice(0, DETAILS_MAX).join("") };
  }

  // "Recapping", with the time once it has run a while.
  word() {
    if (this.state === "stopping") return "Stopping";
    return this.spec.doing;
  }

  spinning() {
    return this.state === "stopping" || (this.busy() && Date.now() - this.now.at >= CLOCK.spin);
  }

  time() {
    const ms = this.busy() && this.state !== "stopping" ? Date.now() - this.now.at : 0;
    return ms >= CLOCK.time ? elapsed(ms) : null;
  }

  retry(cx) {
    // The pane's own run is already on its way: show that one.
    if (this.busy()) { this.error = null; this.now.again = true; cx.notify(); return; }
    // The press was on its way when the pane dropped this run: nothing is left to try.
    if (!this.error && this.state !== "stopped") return;
    const args = this.now?.args ?? [];
    if (this.spec.again) this.spec.again(cx, ...args);
    else this.start(cx, ...args);
  }

  // The button, with Stop beside it while it runs. It keeps its height, so nothing jumps.
  //   primary: the pane's one filled button. args: what start() hands to run(). label: a label other
  //   than the action's own. why: the reason it can't be pressed, written beside it. off: it can't be
  //   pressed, and the pane says why itself. small: for a row of small controls. press(cx): what a
  //   press does, when the pane has something to check before start().
  button(t, { primary = false, args = [], label = this.spec.label, why = null, off = false, small = false, press = (cx) => this.start(cx, ...args) } = {}) {
    const { id } = this.spec;
    const size = (el) => (small ? el.h(24).px(8) : el);
    const row = div().flex().flex_none().items_center().gap(8);
    if (this.spinning()) {
      return row.child(size(working(t, `${id}-busy`, this.word(), this.time())).px(0))
        .when(this.canStop(), (el) => el.child(this.stopButton(t, small)));
    }
    if (this.state === "done") return row.child(size(pill(id)).text_color(t.done).child(`✓ ${this.spec.done}`));
    const face = size(pill(id)).font_medium().text_color(primary ? t.solid_foreground : t.foreground).bg(primary ? t.solid : t.raised);
    if (why || off) return row.child(face.opacity(STATE.disabled).child(label)).when(Boolean(why), (el) => el.child(note(t, why)));
    // Pressed: held down until the spinner, so a second press can't start two.
    if (this.busy()) return row.child((primary ? face.opacity(STATE.press) : face.bg(PRESS)).child(label));
    const live = primary ? face.hover(dim).active(dimMore) : face.hover(lift(t)).active(sink);
    return row.child(reach(live.cursor_pointer().on_click((_e, cx) => press(cx)), t, id, label, small, primary));
  }

  stopButton(t, small = false) {
    here().runs.add(this);
    this.now.drawn = Date.now();
    return plain(t, `${this.spec.id}-stop`, "Stop", (_e, cx) => this.stop(cx), false, small);
  }

  // What it says when it was stopped or failed, with Try again; null when there is nothing to say.
  // `why`: as for button(), the reason it can't run again now.
  line(t, { why = null } = {}) {
    const { id, stopped } = this.spec;
    if (this.state === "stopped") return div().id(`${id}-stopped`).child(note(t, `Stopped. ${stopped}`));
    if (!this.error) return null;
    return div().id(`${id}-failed`).flex().flex_col().gap(8).min_w(0)
      .child(div().flex().items_center().gap(8).min_w(0).text_size(TEXT.meta).text_color(t.foreground)
        .child(div().size(6).flex_none().rounded(RADIUS.pill).bg(t.blocked)).child(div().flex_1().min_w(0).child(this.error.says)))
      .child(div().flex().items_center().gap(4).children(this.ways(t, why)))
      .when(this.raw(t) !== null, (el) => el.child(this.raw(t)));
  }

  // The ways on from a failure or a stop: Try again, then Details and Copy when there is raw output.
  ways(t, why = null) {
    const { id } = this.spec;
    const again = why
      ? [pill(`${id}-again`).bg(t.raised).text_color(t.foreground).opacity(STATE.disabled).child("Try again"), note(t, why)]
      : [plain(t, `${id}-again`, "Try again", (_e, cx) => this.retry(cx))];
    if (!this.error?.details) return again;
    return [...again,
      plain(t, `${id}-details`, this.open ? "Hide details" : "Details", (_e, cx) => { this.open = !this.open; cx.notify(); }, true),
      ...(this.open ? [plain(t, `${id}-copy`, this.copied ? "Copied" : "Copy", (_e, cx) => this.copy(cx), true)] : [])];
  }

  raw(t) {
    if (!this.open || !this.error?.details) return null;
    return div().id(`${this.spec.id}-raw`).max_h(160).w_full().overflow_y_scrollbar().p(8).rounded(RADIUS.control)
      .bg(t.raised).font_family(settings().font_family).text_size(TEXT.mono).text_color(t.dim).child(this.error.details);
  }

  copy(cx) {
    cx.write_to_clipboard(this.error.details);
    this.copied = true;
    cx.timer?.after?.(CLOCK.done, (cx) => { this.copied = false; cx.notify(); });
    cx.notify();
  }

  // The button with its line under it, for a place with room for both. After a failure the line's
  // Try again is the button, so there is never a pair that does the same thing.
  view(t, options) {
    const line = this.line(t, options);
    return div().flex().flex_col().gap(8).items_start().min_w(0)
      .when(this.state !== "failed", (el) => el.child(this.button(t, options)))
      .when(line !== null, (el) => el.child(line));
  }

  // For load(): what fills the pane while there is no answer yet, or null once there is one.
  pane(t) {
    if (this.at !== null) return null;
    if (this.busy() && !this.error) {
      return waiting(t, this.spec.id, this.state === "stopping" ? null : this.spec.doing, this.now.at)
        .when(Boolean(this.time()) && this.canStop(), (el) => el.child(this.stopButton(t)));
    }
    const fill = middle(this.spec.id);
    if (this.state === "stopped") return fill.child(this.line(t)).child(plain(t, `${this.spec.id}-again`, "Try again", (_e, cx) => this.retry(cx)));
    return this.error ? fill.child(this.line(t)) : fill;
  }

  // For load(): a line over the rows, or null. It shows when the last refresh failed or was stopped,
  // while Try again runs, and when a refresh is slow. The rows stay.
  stale(t) {
    if (this.at === null) return null;
    const { id, failed } = this.spec;
    const row = div().id(`${id}-stale`).flex().items_center().gap(8);
    if (this.spinning() && !this.error) {
      if (!this.now.again && !this.time() && this.state !== "stopping") return null; // a routine refresh says nothing
      return row.child(working(t, `${id}-busy`, this.state === "stopping" ? "Stopping" : "Refreshing", this.time())).when(this.canStop(), (el) => el.child(this.stopButton(t)));
    }
    if (!this.error && this.state !== "stopped" && !(this.busy() && this.now.again)) return null;
    const ago = Date.now() - this.at;
    const from = `From ${ago < 60_000 ? "a moment" : ago < 3_600_000 ? `${Math.floor(ago / 60_000)} min` : `${Math.floor(ago / 3_600_000)} h`} ago.`;
    if (this.busy() && !this.error) return row.child(note(t, from));
    const why = this.state === "stopped" ? "Stopped refreshing." : this.error.says === failed ? "Couldn't refresh." : this.error.says;
    return div().flex().flex_col().gap(8).child(row.child(note(t, `${from} ${why}`)).children(this.ways(t)))
      .when(this.raw(t) !== null, (el) => el.child(this.raw(t)));
  }
}

// The middle of a pane that waits for something: nothing at first, then what it does, then for how long.
//   doing: "Reading the file", or null while it stops. at: when it began.
export function waiting(t, id, doing, at) {
  const ms = Date.now() - at;
  if (doing && ms < CLOCK.spin) return middle(id);
  const time = doing && ms >= CLOCK.time ? elapsed(ms) : null;
  return middle(id).child(working(t, `${id}-busy`, !doing ? "Stopping" : time ? `Still ${doing[0].toLowerCase()}${doing.slice(1)}` : doing, time));
}

const middle = (id) => div().id(`${id}-pane`).flex().flex_col().flex_1().min_h(0).items_center().justify_center().gap(8).p(24);
const pill = (id) => div().id(id).flex_none().h(28).px(12).gap(8).flex().items_center().rounded(RADIUS.control).text_size(TEXT.meta);
const note = (t, words) => div().min_w(0).text_size(TEXT.meta).text_color(t.dim).child(words);
const working = (t, id, word, time) => pill(id).px(0).text_color(t.muted ?? t.dim)
  .child(svg(SPINNER).id(`${id}-spin`).size(12).flex_none().text_color(t.working ?? t.dim).spin(900)).child(word)
  .when(Boolean(time), (el) => el.child(div().text_color(t.dim).child(time)));

// A quiet button. `ghost` has no fill until the pointer is on it. small: for a row of small controls.
export const plain = (t, id, label, onClick, ghost = false, small = false) => reach(pill(id).when(small, (el) => el.h(24).px(8)).when(!ghost, (el) => el.bg(t.raised)).text_color(ghost ? t.dim : t.foreground)
  .cursor_pointer().hover(ghost ? liftText(t) : lift(t)).active(sink).on_click(onClick), t, id, label, small);
