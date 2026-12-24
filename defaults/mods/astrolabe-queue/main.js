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
import { agents, appHome, checking, exec, focused, props, readTextFile, run, settings, shared, theme } from "herdr";
import {
  HARNESS_LABEL, HARNESS_MODE, STATES, STATE_LABEL, agentFor, agentWords, counts, fill, handOff, ordered, parseConfig, parseTasks,
  prWords, projectFrom, projectOf, stateWords, tidy,
} from "./queue.js";
import { look, spaceHue } from "./parts.js";
import { queueLook } from "./queuelook.js";
import { TEXT, RADIUS, lift, sink, dimMore, STATE, brighten, quiet } from "./tokens.js";

// Column widths. A narrow pane shrinks the State and "Hand to" columns (the buttons wrap) before the title,
// which keeps a floor so it never squeezes to nothing.
// The floors sum to about 490 px with padding and gaps: a half-width pane.
const COL = { title: 140, state: 180, stateMin: 80, hand: 280, handMin: 120 };
const ABSOLUTE = /^\//;
const HARNESSES = ["claude", "pi", "codex"];

export default class Queue extends View {
  init(_props, cx) {
    const p = props() ?? {};
    this.folder = typeof p.folder === "string" && ABSOLUTE.test(p.folder) ? p.folder : null;
    this.on = typeof p.on === "string" && p.on ? p.on : null;
    this.project = projectOf(this.folder);
    this.rooted = false;
    this.config = null; this.error = null; this.tasks = null; this.dropped = 0;
    this.only = null; this.busy = new Set(); this.status = null; this.reading = false; this.asked = false;
    if (checking()) return;
    this.refresh(cx);
    cx.timer.every(60000, (cx) => this.refresh(cx));
  }

  path() { return `${appHome()}/astrolabe/queue.json`; }

  // Reads queue.json each time, so an edit shows on the next refresh.
  refresh(cx) {
    // No folder, no project: nothing to ask the tracker for, so queue.json isn't read either.
    if (!this.folder) { this.error = "This pane has no project folder."; this.asked = false; return; }
    if (this.reading) return;
    this.reading = true;
    // True once the tracker itself is asked: only its failures are worth "Try again". Stored with
    // the result in `finally`, so a refresh in flight never relabels the error on screen.
    let asked = false;
    cx.spawn(async (cx) => {
      try {
        const parsed = parseConfig(await readTextFile(this.path()).catch(() => null));
        this.config = parsed.config ?? null;
        if (parsed.error) { this.error = parsed.error === "missing" ? null : parsed.error; this.tasks = null; return; }
        if (!this.rooted && this.folder) await this.root();
        if (!this.project) { this.error = "This pane has no project folder."; this.tasks = null; return; }
        const argv = fill(this.config.list, { project: this.project });
        if (!argv) { this.error = `The project name "${tidy(this.project, 40)}" can't go in the tracker command.`; return; }
        asked = true;
        const res = await exec(argv[0], argv.slice(1), { timeout: 30000 });
        if (res.code !== 0) { this.error = `The tracker command failed: ${tidy(res.stderr || res.stdout, 160) || `exit ${res.code}`}`; return; }
        const out = parseTasks(res.stdout);
        if (out.error) { this.error = out.error; return; }
        this.error = null; this.tasks = out.tasks; this.dropped = out.dropped;
      } catch (e) {
        this.error = `${asked ? "The tracker command didn't start" : "The queue setup didn't read"}: ${tidy(e?.message ?? e, 160)}`;
      } finally {
        this.reading = false;
        this.asked = asked;
        cx.notify();
      }
    });
  }

  // Once: the repo the pane's folder is in, so a terminal in src/ or a linked checkout still
  // names its project and hands off at the checkout's root.
  async root() {
    this.rooted = true;
    const res = await exec("git", ["rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir"], { cwd: this.folder, on: this.on, timeout: 10000 }).catch(() => null);
    if (res?.code === 0) ({ folder: this.folder, project: this.project } = projectFrom(this.folder, res.stdout));
  }

  // One click: a new tab in this space, in the project folder, with the task as its first
  // message. Then the tracker's start command marks it started, and the list reads again.
  hand(task, harness, cx) {
    const space = focused()?.space ?? null;
    const args = handOff(task, harness, space, this.folder);
    if (this.busy.has(task.id)) return;
    if (!args) {
      this.status = { text: `Couldn't hand off ${task.id}: ${space ? "this pane has no project folder" : "no space is shown"}.`, level: "error" };
      cx.notify();
      return;
    }
    this.busy.add(task.id);
    run("tab.new", args);
    this.status = { text: `Started ${HARNESS_LABEL[harness]} (${HARNESS_MODE[harness]}) on ${task.id} in a new tab.`, level: "info" };
    cx.notify();
    const start = this.config?.start ? fill(this.config.start, { id: task.id, project: this.project ?? "", harness }) : null;
    if (this.config?.start && !start) this.status = { text: `${task.id} started, but the tracker's start command can't take these values; the tracker wasn't updated.`, level: "error" };
    cx.spawn(async (cx) => {
      try {
        if (start) {
          const res = await exec(start[0], start.slice(1), { timeout: 30000 }).catch((e) => ({ code: -1, stderr: String(e?.message ?? e), stdout: "" }));
          if (res.code !== 0) this.status = { text: `${task.id} started, but the tracker wasn't updated: ${tidy(res.stderr || res.stdout, 120) || `exit ${res.code}`}`, level: "error" };
        }
      } finally {
        this.busy.delete(task.id);
        this.refresh(cx);
        cx.notify();
      }
    });
  }

  // Factory (CAM-2364) has no pane yet: a configured command takes the task instead.
  factory(task, cx) {
    const argv = this.config?.factory ? fill(this.config.factory, { id: task.id, project: this.project ?? "" }) : null;
    if (!argv || this.busy.has(task.id)) return;
    this.busy.add(task.id);
    cx.notify();
    cx.spawn(async (cx) => {
      const res = await exec(argv[0], argv.slice(1), { timeout: 30000 }).catch((e) => ({ code: -1, stderr: String(e?.message ?? e), stdout: "" }));
      this.busy.delete(task.id);
      this.status = res.code === 0
        ? { text: `Sent ${task.id} to Factory.`, level: "info" }
        : { text: `Factory didn't take ${task.id}: ${tidy(res.stderr || res.stdout, 120) || `exit ${res.code}`}`, level: "error" };
      this.refresh(cx);
      cx.notify();
    });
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

  chip(t, state, n) {
    const on = this.only === state;
    return div().id(`queue-chip-${state}`).flex_none().px(12).py(4).rounded(RADIUS.pill).border_1().text_size(TEXT.meta).cursor_pointer()
      .border_color(on ? t.accent : t.border).when(on, (el) => el.bg(t.selected)).text_color(t.foreground)
      .on_click((_e, cx) => { this.only = on ? null : state; cx.notify(); })
      .child(`${STATE_LABEL[state]} ${n}`);
  }

  header(t) {
    const n = counts(this.tasks ?? []);
    const where = this.config ? `Tracker on this Mac: ${this.config.tracker}${this.project ? ` · project ${this.project}` : ""}` : "";
    return h_flex().id("queue-head").h(44).flex_none().px(16).gap(8).items_center().text_size(TEXT.meta).font_medium()
      .child(div().flex_none().text_size(TEXT.body).child("Work queue"))
      .child(div().flex_1().min_w(0).truncate().font_normal().text_color(t.dim).child(where))
      .when(this.tasks !== null, (el) => el.children(STATES.map((s) => this.chip(t, s, n[s]))));
  }

  cells(t, id, task, state, hand) {
    return h_flex().id(id).gap(12).px(16).py(12).items_center().border_b(1).border_color(t.border)
      .child(div().w(90).flex_none().font_family("monospace").text_size(TEXT.mono).child(task.id))
      .child(div().flex_1().min_w(COL.title).truncate().child(task.title))
      .child(div().w(COL.state).min_w(COL.stateMin).flex_shrink(1).truncate().when(state.tone === "need", (el) => el.text_color(t.blocked).font_semibold())
        .when(state.tone === "work", (el) => el.text_color(t.accent)).child(state.text))
      .child(h_flex().w(COL.hand).min_w(COL.handMin).flex_shrink(1).flex_wrap().gap(8).items_center().overflow_hidden().children(hand));
  }

  // The buttons that hand a ready task off.
  offers(t, task, order = HARNESSES) {
    const id = `queue-row-${task.id}`, busy = this.busy.has(task.id);
    if (task.needsSpec) return [this.button(t, `${id}-spec`, "Write the spec first", !busy, (cx) => this.hand(task, "spec", cx), `Claude, ${HARNESS_MODE.spec}`)];
    const out = order.map((h) => this.button(t, `${id}-${h}`, HARNESS_LABEL[h], !busy, (cx) => this.hand(task, h, cx), `${HARNESS_LABEL[h]}, ${HARNESS_MODE[h]}`));
    if (this.config?.factory) out.push(this.button(t, `${id}-factory`, "Factory", !busy, (cx) => this.factory(task, cx)));
    return out;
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
    const el = this.cells(t, id, task, state, hand);
    return task.state === "ready" ? el : el.bg(t.surface);
  }

  empty(t) {
    if (this.error) {
      return quiet(div, t, this.asked
        ? { id: "queue-error", error: true, title: "The tracker didn't answer", hint: this.error, action: { label: "Try again", onClick: (cx) => this.refresh(cx) } }
        : { id: "queue-error", error: true, title: "The queue isn't set up", hint: this.error });
    }
    if (!this.config) {
      return quiet(div, t, { id: "queue-setup", title: "No tracker on this Mac yet.",
        hint: `Name the command that lists tasks in ${this.path()}: {"tracker": "Linear", "list": ["queue-linear", "list", "{project}"], "start": ["queue-linear", "start", "{id}"]}.` });
    }
    return quiet(div, t, { id: "queue-loading", title: "Reading the tracker…" });
  }

  render(_cx) {
    const t = theme(), own = look(t);
    const skipped = this.dropped > 0 ? `${this.dropped} task${this.dropped === 1 ? "" : "s"} skipped: no id or a state this pane doesn't show.` : null;
    if (own && this.tasks !== null) {
      return v_flex().id("astrolabe-queue").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
        .on_size_change(({ width }, cx) => { if (width !== this.width) { this.width = width; cx.notify(); } })
        .child(queueLook(t, {
          tasks: this.tasks, only: this.only, onFilter: (state, cx) => { this.only = state; cx.notify(); }, all: agents(), foot: skipped,
          width: (this.width ?? 720) / (settings().zoom || 1), mono: settings().font_family ?? "monospace", hue: spaceHue(t, focused()?.space, shared("space.colors")) ?? own.hues[0],
          where: `${this.project ?? "This project"}${this.config?.tracker ? `, from ${this.config.tracker}` : ""}`,
          notes: [this.status && { id: "queue-status", text: this.status.text, error: this.status.level === "error" }, this.error && { id: "queue-stale", text: this.error, error: true }].filter(Boolean),
          offers: (task) => this.offers(t, task, ["claude", "codex", "pi"]), prLabel: prWords, agentTip: agentWords, onPr: (task) => this.openPr(task), onAgent: (agent) => this.openAgent(agent),
        }));
    }
    const root = v_flex().id("astrolabe-queue").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body).child(this.header(t));
    if (this.tasks === null) return root.child(this.empty(t));
    const all = agents();
    const rows = ordered(this.tasks, this.only);
    return root
      .when(Boolean(this.status), (el) => el.child(div().id("queue-status").flex_none().px(16).py(8).text_size(TEXT.meta)
        .text_color(this.status.level === "error" ? t.blocked : t.dim).child(this.status.text)))
      .when(Boolean(this.error), (el) => el.child(div().id("queue-stale").flex_none().px(16).py(8).text_size(TEXT.meta).text_color(t.blocked).child(this.error)))
      .child(h_flex().id("queue-cols").gap(12).px(16).py(12).border_b(1).border_color(t.border).text_size(TEXT.meta).text_color(t.dim)
        .child(div().w(90).flex_none().child("Task")).child(div().flex_1().min_w(COL.title).child("Title"))
        .child(div().w(COL.state).min_w(COL.stateMin).flex_shrink(1).child("State")).child(div().w(COL.hand).min_w(COL.handMin).flex_shrink(1).child("Hand to")))
      .child(v_flex().id("queue-rows").flex_1().min_h(0).overflow_y_scrollbar()
        .children(rows.length ? rows.map((task) => this.row(t, task, all)) : [div().p(16).text_color(t.dim).child(this.only ? `Nothing ${STATE_LABEL[this.only].toLowerCase()}.` : "No tasks for this project.")])
        .when(skipped !== null, (el) => el.child(div().px(16).py(8).text_size(TEXT.meta).text_color(t.dim).child(skipped))));
  }
}
