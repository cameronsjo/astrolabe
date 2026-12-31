// FORK(astrolabe-queue): the Work queue pane (CAM-2388, screen 10). The tracker's tasks for this
// project: Ready, In progress and In review, with a count chip each. A Ready row hands its task
// to Claude, Pi or Codex in a new tab in this space, with the task as the first message; a task
// that needs a spec offers "Write the spec first" (Claude in plan mode). An in-progress row
// links to its agent, an in-review row to its PR.
//
// The tracker is never read here: `<app home>/astrolabe/queue.json` names the command that lists
// tasks and the one that marks a task started (queue.js parseConfig). Each Mac has its own file,
// so each reads its own tracker, and the tracker's key stays with that command.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { agents, appHome, checking, copyShown, focused, props, readTextFile, run, settings, shared, theme } from "herdr";
import {
  HARNESS_LABEL, HARNESS_MODE, STATES, STATE_LABEL, agentFor, agentWords, counts, fill, handOff, ordered, parseConfig, parseTasks,
  prWords, projectFrom, projectOf, stateWords, tidy,
} from "./queue.js";
import { look, spaceHue } from "astrolabe/parts.js";
import { QUEUE_CUTS, queueLook } from "./queuelook.js";
import { queueKeys, taskRows } from "./queuerows.js";
import { actions, commands, failure, load } from "astrolabe/actions.js";
import { headRow, mainButton, paneName, segments, toolRow } from "astrolabe/toolbar.js";
import { TEXT, RADIUS, lift, sink, dimMore, STATE, brighten, quiet, widthFits } from "astrolabe/tokens.js";

// Column widths. A narrow pane shrinks the State and "Hand to" columns (the buttons wrap) before the title,
// which keeps a floor so it never squeezes to nothing.
// The floors sum to about 490 px with padding and gaps: a half-width pane.
const COL = { title: 140, state: 180, stateMin: 80, hand: 280, handMin: 120 };
const ABSOLUTE = /^\//;
const NO_ANSWER = "The tracker didn't answer.";
const HARNESSES = ["claude", "pi", "codex"];

export default class Queue extends View {
  init(_props, cx) {
    commands(cx, queueKeys(this, cx)); // Tab, ⌘. and the rows' keys reach it from the start
    const p = props() ?? {};
    this.folder = typeof p.folder === "string" && ABSOLUTE.test(p.folder) ? p.folder : null;
    this.on = typeof p.on === "string" && p.on ? p.on : null;
    this.project = projectOf(this.folder);
    this.rooted = false;
    this.config = null; this.error = null; this.missing = false; this.tasks = null; this.dropped = 0;
    this.only = null; this.status = null;
    this.handed = new Map(); // task id -> when it went; its buttons stay away until the tracker has caught up
    this.went = new Set(); this.pause = null; // every task sent from here, and the one Start next just sent
    const tell = { limit: 60000, stopped: "Nothing was sent." };
    this.reads = load({ id: "queue-read", doing: "Reading the tracker", limit: 60000, failed: NO_ANSWER, run: (go) => this.read(go) });
    this.starts = actions({ ...tell, id: "queue-start", label: "Update the tracker", doing: "Updating the tracker", run: (go, id, argv) => this.tell(go, id, argv, "Started, but the tracker wasn't updated.", "Started, but couldn't tell if the tracker was updated.") });
    this.sends = actions({ ...tell, id: "queue-factory", label: "Factory", doing: "Sending to Factory", run: async (go, id, argv) => {
      await this.tell(go, id, argv, "Factory didn't take it.", "Couldn't tell if Factory took it. Look there before you send it again.");
      this.status = { text: `Sent ${id} to Factory.`, level: "info" };
    } });
    if (checking()) return;
    this.refresh(cx);
    cx.timer.every(60000, (cx) => { if (typeof copyShown !== "function" || copyShown()) this.refresh(cx); });
  }

  path() { return `${appHome()}/astrolabe/queue.json`; }

  refresh(cx) {
    // No folder, no project: nothing to ask the tracker for, so queue.json isn't read either.
    if (!this.folder) { this.error = "This pane has no project folder."; return; }
    // With no rows to keep, it is a first read again: it fills the pane.
    if (this.tasks === null) this.reads.at = null;
    this.reads.tick(cx);
  }

  // Reads queue.json each time, so an edit shows on the next refresh. A setup that can't work is
  // `error`: only what the tracker itself does wrong is worth Try again.
  async read(go) {
    const at = Date.now();
    const setup = (error) => { this.error = error; this.tasks = null; };
    let text;
    try { text = await readTextFile(this.path()); } catch { text = null; }
    const parsed = parseConfig(text);
    this.config = parsed.config ?? null;
    this.missing = parsed.error === "missing";
    if (parsed.error) return setup(this.missing ? null : parsed.error);
    if (!this.rooted) await this.root(go);
    if (!this.project) return setup("This pane has no project folder.");
    const argv = fill(this.config.list, { project: this.project });
    if (!argv) return setup(`The project name "${tidy(this.project, 40)}" can't go in the tracker command.`);
    this.error = null;
    const res = await go.must(argv[0], argv.slice(1), {}, NO_ANSWER);
    const out = parseTasks(res.stdout);
    if (out.error) throw failure(out.error, res.stdout);
    this.tasks = out.tasks; this.dropped = out.dropped;
    // A task handed off before this read began is now wherever the tracker says it is.
    for (const [id, since] of this.handed) if (since <= at) this.handed.delete(id);
    // One that moved on has nothing left to tell the tracker or Factory.
    for (const task of out.tasks) if (task.state !== "ready") this.forget(task.id);
  }

  // Once: the repo the pane's folder is in, so a terminal in src/ or a linked checkout still
  // names its project and hands off at the checkout's root.
  async root(go) {
    const res = await go.exec("git", ["rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir"], { cwd: this.folder, on: this.on, timeout: 10000 }).catch(() => null);
    go.check();
    this.rooted = true;
    if (res?.code === 0) ({ folder: this.folder, project: this.project } = projectFrom(this.folder, res.stdout));
  }

  // Whether this task is on its way somewhere: one task, one worker.
  away(id) { return this.handed.has(id) || this.starts.of(id).busy() || this.sends.of(id).busy(); }

  // Drops what went wrong the last time, so its Try again can't act on a task that has gone elsewhere.
  forget(id) {
    for (const last of [this.starts.of(id), this.sends.of(id)]) if (!last.busy()) last.drop();
  }

  // One click: a new tab in this space, in the project folder, with the task as its first
  // message. Then the tracker's start command marks it started, and the list reads again.
  hand(task, harness, cx) {
    const space = focused()?.space ?? null;
    const args = handOff(task, harness, space, this.folder);
    if (this.away(task.id)) return;
    if (!args) {
      this.status = { text: `Couldn't hand off ${task.id}: ${space ? "this pane has no project folder" : "no space is shown"}.`, level: "error" };
      cx.notify();
      return;
    }
    run("tab.new", args);
    this.forget(task.id);
    this.handed.set(task.id, Date.now()); this.went.add(task.id);
    this.status = { text: `Started ${HARNESS_LABEL[harness]} (${HARNESS_MODE[harness]}) on ${task.id} in a new tab.`, level: "info" };
    const start = this.config?.start ? fill(this.config.start, { id: task.id, project: this.project ?? "", harness }) : null;
    if (this.config?.start && !start) this.status = { text: `${task.id} started, but the tracker's start command can't take these values; the tracker wasn't updated.`, level: "error" };
    if (start) this.starts.of(task.id).start(cx, task.id, start);
    else this.refresh(cx);
    cx.notify();
  }

  // Factory (CAM-2364) has no pane yet: a configured command takes the task instead.
  factory(task, cx) {
    const argv = this.config?.factory ? fill(this.config.factory, { id: task.id, project: this.project ?? "" }) : null;
    if (!argv || this.away(task.id)) return;
    this.forget(task.id);
    this.status = null;
    this.sends.of(task.id).start(cx, task.id, argv);
  }

  // Tells the tracker, or Factory, by the command queue.json names. It may have done its work by the
  // time it could be ended, so it has no Stop. Try again runs only this, never a second agent.
  //   says: it answered no. unsure: it never answered, so it may have done it.
  async tell(go, id, argv, says, unsure) {
    go.commit();
    let res;
    try { res = await go.exec(argv[0], argv.slice(1), { timeout: 30000 }); } catch (e) {
      const why = String(e?.message ?? e);
      if (why.includes("cannot run ")) throw failure(says, why); // it never started
      this.handed.set(id, Date.now()); this.went.add(id); // it may be taken: no second worker until the tracker is read again
      throw failure(unsure, why);
    }
    if (res.code !== 0) throw failure(says, (res.stderr || res.stdout).trim() || `exit ${res.code}`);
    this.handed.set(id, Date.now()); this.went.add(id);
    this.refresh(go.cx);
  }

  // ---- drawing ----

  link(t, id, text, onClick) {
    return div().id(id).truncate().cursor_pointer().text_color(t.muted).hover(brighten(t)).active(dimMore).on_click((_e, cx) => onClick(cx)).child(text);
  }

  button(t, id, text, enabled, onClick, tip) {
    return h_flex().id(id).when(Boolean(tip), (el) => el.tooltip(tip)).h(32).px(12).flex_none().items_center().rounded(RADIUS.control).border_1().border_color(t.border).text_size(TEXT.meta).font_medium()
      .text_color(t.foreground).when(!enabled, (el) => el.opacity(STATE.disabled))
      .when(enabled, (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click((_e, cx) => onClick(cx)))
      .child(text);
  }

  // The task Start next hands to Claude: the first ready one with a spec that was never sent from here.
  // A tracker nobody told still calls that one ready; its own row can send it again.
  next() { return ordered(this.tasks ?? [], "ready").find((task) => !task.needsSpec && !this.away(task.id) && !this.went.has(task.id)) ?? null; }

  // The button names the next task at once, so it rests for 3 s: a double press can't start two.
  startNext(cx) {
    const task = this.next();
    if (this.pause || !task) return;
    this.hand(task, "claude", cx);
    if (!this.went.has(task.id)) return;
    this.pause = task.id;
    cx.timer.after(3000, (cx) => { this.pause = null; cx.notify(); });
  }

  // The two rows at the top: how much is open and where it comes from, then which tasks show and Start next.
  rows(t) {
    const tasks = this.tasks ?? [], n = counts(tasks), next = this.next();
    const from = this.config ? `${this.project ?? "This project"}, from ${this.config.tracker}` : "";
    const show = (id, label, state) => ({ id: `queue-chip-${id}`, label: `${label} ${state ? n[state] : tasks.length}`, on: this.only === state, press: () => { this.only = state; } });
    const head = headRow(t, "queue-head").children(paneName(t, "Queue", [this.tasks !== null && `${tasks.length} open`, from].filter(Boolean).join(" · ")));
    if (this.tasks === null) return [head];
    // Built only where it shows: Tab counts every button that is built.
    const start = this.pause ? div().flex_none().text_color(t.dim).child(`Started ${this.pause}`)
      : next && mainButton(t, "queue-next", "Start next", (cx) => this.startNext(cx)).tooltip(`${next.id} ${next.title}: Claude, ${HARNESS_MODE.claude}`);
    return [head, toolRow(t, "queue-bar")
      .child(segments(t, "queue-filter", [show("all", "All", null), ...STATES.map((s) => show(s, STATE_LABEL[s], s))]))
      .child(div().flex_1())
      .children(start ? [start] : [])];
  }

  cells(t, id, task, state, hand) {
    return h_flex().id(id).gap(12).px(16).py(12).items_center().border_b(1).border_color(t.border)
      .child(div().w(90).flex_none().font_family("monospace").text_size(TEXT.mono).child(this.filter.text(t, task.id)))
      .child(div().flex_1().min_w(COL.title).child(this.filter.text(t, task.title)))
      .child(div().w(COL.state).min_w(COL.stateMin).flex_shrink(1).truncate().when(state.tone === "need", (el) => el.text_color(t.blocked).font_semibold())
        .when(state.tone === "work", (el) => el.text_color(t.working)).child(state.text))
      .child(h_flex().w(COL.hand).min_w(COL.handMin).flex_shrink(1).flex_wrap().gap(8).items_center().overflow_hidden().children(hand));
  }

  // The buttons that hand a ready task off.
  offers(t, task, order = HARNESSES) {
    const id = `queue-row-${task.id}`, start = this.starts.of(task.id), send = this.sends.of(task.id);
    // Handed off: what is happening to it, or what went wrong, stands where its buttons were.
    if (start.spinning()) return [start.button(t, { small: true })];
    if (send.busy()) return [send.button(t, { small: true })];
    const failed = [start, send].filter((last) => last.state === "failed").map((last) => div().w_full().child(last.line(t)));
    if (this.away(task.id)) return failed.length ? failed : [div().text_color(t.dim).text_size(TEXT.meta).child("Handed off")];
    // The tracker was read since and still says Ready, so it can be handed off again.
    if (task.needsSpec) return [this.button(t, `${id}-spec`, "Write the spec first", true, (cx) => this.hand(task, "spec", cx), `Claude, ${HARNESS_MODE.spec}`), ...failed];
    const out = order.map((h) => this.button(t, `${id}-${h}`, HARNESS_LABEL[h], true, (cx) => this.hand(task, h, cx), `${HARNESS_LABEL[h]}, ${HARNESS_MODE[h]}`));
    if (this.config?.factory && send.state !== "failed") out.push(this.button(t, `${id}-factory`, "Factory", true, (cx) => this.factory(task, cx)));
    return [...out, ...failed];
  }

  openPr(task) { run("browser.open", { url: task.pr.url, place: "right" }); }
  openAgent(agent) { run("pane.focus", { terminal: agent.address }); }

  row(t, task, all) {
    const id = `queue-row-${task.id}`;
    const agent = task.state === "ready" ? null : agentFor(task, all);
    const state = stateWords(task, agent);
    let hand = [];
    if (task.state === "ready") hand = this.offers(t, task);
    else if (task.state === "in_review" && task.pr) {
      hand = [this.link(t, `${id}-pr`, prWords(task, agent), () => this.openPr(task))];
    } else if (agent) {
      hand = [this.link(t, `${id}-agent`, agentWords(task, agent), () => this.openAgent(agent))];
    }
    const el = this.cells(t, id, task, state, hand).on_click(this.list.click(task.id));
    return this.list.row(t, task.id, task.state === "ready" ? el : el.bg(t.surface));
  }

  empty(t) {
    if (this.error) {
      return quiet(div, t, { id: "queue-error", error: true, title: "The queue isn't set up", hint: this.error });
    }
    if (this.missing) {
      return quiet(div, t, { id: "queue-setup", title: "No tracker on this Mac yet.",
        hint: `Name the command that lists tasks in ${this.path()}: {"tracker": "Linear", "list": ["queue-linear", "list", "{project}"], "start": ["queue-linear", "start", "{id}"]}.` });
    }
    return this.reads.pane(t) ?? div();
  }

  render(_cx) {
    this.list.start(this.project ?? "");
    this.filter.keep(this.project ?? ""); // FORK(filter)
    this.places.clear();
    const t = theme(), own = look(t);
    const skipped = this.dropped > 0 ? `${this.dropped} task${this.dropped === 1 ? "" : "s"} skipped: no id or a state this pane doesn't show.` : null;
    const { shown, bar } = this.tasks === null ? {} : taskRows(this, t);
    if (own && this.tasks !== null) {
      const fits = widthFits((this.width ?? 720) / (settings().zoom || 1), QUEUE_CUTS, this.fits);
      if (this.width) this.fits = fits; // a guess before the first layout is no answer to hold to
      return this.filter.area(v_flex().id("astrolabe-queue")).size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
        .on_size_change(({ width }, cx) => { if (width !== this.width) { this.width = width; cx.notify(); } })
        .child(queueLook(t, {
          shown, bar, filter: this.filter, list: this.list, places: this.places, scroll: this.scroll,
          rows: this.rows(t), tasks: this.tasks, only: this.only, all: agents(), foot: skipped,
          fits, mono: settings().font_family ?? "monospace", hue: spaceHue(t, focused()?.space, shared("space.colors")) ?? own.hues[0],
          notes: [this.status && { id: "queue-status", text: this.status.text, error: this.status.level === "error" }].filter(Boolean), stale: this.reads.stale(t),
          offers: (task) => this.offers(t, task, ["claude", "codex", "pi"]), prLabel: prWords, agentTip: agentWords, onPr: (task) => this.openPr(task), onAgent: (agent) => this.openAgent(agent),
        }));
    }
    const root = this.filter.area(v_flex().id("astrolabe-queue")).size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body).children(this.rows(t));
    if (this.tasks === null) return root.child(this.empty(t));
    const all = agents(), stale = this.reads.stale(t);
    shown.forEach((task, i) => this.places.set(task.id, i));
    return root
      .when(Boolean(this.status), (el) => el.child(div().id("queue-status").flex_none().px(16).py(8).text_size(TEXT.meta)
        .text_color(this.status.level === "error" ? t.blocked : t.dim).child(this.status.text)))
      .when(stale !== null, (el) => el.child(div().id("queue-stale").flex_none().px(16).py(8).child(stale)))
      .child(h_flex().id("queue-cols").gap(12).px(16).py(12).border_b(1).border_color(t.border).text_size(TEXT.meta).text_color(t.dim)
        .child(div().w(90).flex_none().child("Task")).child(div().flex_1().min_w(COL.title).child("Title"))
        .child(div().w(COL.state).min_w(COL.stateMin).flex_shrink(1).child("State")).child(div().w(COL.hand).min_w(COL.handMin).flex_shrink(1).child("Hand to")))
      .children(bar)
      .child(this.list.area(v_flex().id("queue-rows")).track_scroll(this.scroll).flex_1().min_h(0).overflow_y_scrollbar()
        .children(shown.length ? shown.map((task) => this.row(t, task, all)) : this.filter.words ? [this.filter.none(t, "name or number")] : [div().p(16).text_color(t.dim).child(this.only ? `Nothing ${STATE_LABEL[this.only].toLowerCase()}.` : "No tasks for this project.")])
        .when(skipped !== null, (el) => el.child(div().px(16).py(8).text_size(TEXT.meta).text_color(t.dim).child(skipped))));
  }
}
