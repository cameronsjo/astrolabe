// FORK(say): a bar you talk to (docs/fork/say-it.md). ⌘E opens it and listens; every sentence can
// be typed instead. It answers in one line and opens things beside the work.
//
// What it does by itself: show, open and switch, each with Undo. What it asks first: starting an
// agent (it reads the job back and waits for "go"). What it holds: words for an agent, for 8
// seconds, with Take it back. What it never does: approve, deny, merge, end or close; those need a
// click, so it opens the place where the button is.
//
// Two kinds of copy, which share this module's `bar`:
// - the background copy (src/window/fork_mods.rs) takes `talk`, `needs` and `aloud` and opens the bar;
// - the bar (props { ask }), one window at the bottom. The app's microphone (src/fork/voice.rs)
//   sends it `<ear>:heard:<words>` and `<ear>:mic:<code>`. `<ear>` is a number this copy picked for
//   that turn, so a command from elsewhere (the control socket) can't put words in your mouth.

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { agents, checking, closeOverlay, execStoppable, focused, hc, knownAgents, nextCommand, openOverlay, panes, props, run, setShared, shared, spaces, theme, window } from "herdr";
import { TEXT, RADIUS, rise, riseSoon, lift, liftText, sink, dim, dimMore } from "astrolabe/tokens.js";
import { PANES, agentName, clean, clickLine, micLine, nameOf, needsLine, parse, plain, stateOf, tellBlock } from "./say.js";

const ALOUD = "astrolabe.say.aloud", STATE = "astrolabe.state", SCENES = "astrolabe.scenes.now";
const WIDTH = 560, FROM_BOTTOM = 24, ROWS = 5, TICK_MS = 100;
const HOLD_MS = 8000; // how long words for an agent wait
const PAUSE_MS = 1200; // a pause this long ends a sentence
const SILENCE_MS = 8000; // nothing said: stop listening
const STAY_MS = 6000, READ_MS = 30_000; // how long an answer stays: a line, or a list
const GRAB_MS = 700; // how long a new bar asks for the keyboard
const BARS = [6, 12, 16, 10, 6];

// The bar on screen, or null.
let bar = null;

export default class Say extends View {
  init(_props, cx) {
    this.ask = props()?.ask ?? null;
    if (checking()) return;
    if (this.ask) return void this.start(cx);
    cx.spawn(async () => {
      for (;;) this.command(await nextCommand());
    });
  }

  // ---- the background copy

  command(name) {
    if (name === "aloud") return void this.aloud();
    if (name !== "talk" && name !== "needs") return;
    if (bar) return void (name === "talk" ? bar.talk() : bar.said("What needs me?"));
    openOverlay({ mod: "astrolabe-say", kind: "window", frame: "none", at: "top", offset: -FROM_BOTTOM, width: WIDTH, props: { ask: name } });
  }

  aloud(on = shared(ALOUD) !== true) {
    setShared(ALOUD, on);
    if (!on) bar?.hush();
  }

  // ---- the bar

  start(cx) {
    bar = this;
    riseSoon(this, cx);
    this.ear = null; // this turn's number while the microphone is on
    this.words = ""; // what it heard so far
    this.at = 0; // when that last changed
    this.answer = null; // { heard, line, more, rows, buttons }
    this.ctx = null; // what "go", "the first one" or "never mind" is about
    this.back = null; // Undo: { voice, run }
    this.sending = null; // { address, name, words, until }
    this.until = 0; // when the bar goes by itself; 0: it stays
    this.turn = 0;
    this.input = InputState.new({ placeholder: "Say it, or type it" });
    this.input.on("change", (_e, cx) => {
      // Typing takes over from the microphone.
      if (this.ear && this.input.value() !== this.words) this.deafen();
      if (this.input.value()) this.until = 0;
      cx.notify();
    });
    this.input.on("submit", () => this.typed());
    this.input.on("focus", () => { this.typing = true; });
    this.input.on("blur", () => { this.typing = false; });
    // The app takes the keyboard back from an input it hasn't drawn yet, and says nothing about it,
    // so ask for a moment, as the prompt does.
    this.typing = true;
    this.grab = Date.now() + GRAB_MS;
    this.input.focus();
    this.handle = cx.focus_handle();
    cx.spawn(async (cx) => {
      for (;;) { this.hear(String(await nextCommand())); cx.notify(); }
    });
    cx.timer.every(TICK_MS, (cx) => { if (this.tick(Date.now())) cx.notify(); });
    if (this.ask === "needs") this.said("What needs me?"); else this.talk();
  }

  // The app calls this too when the window goes some other way (a layout switch).
  close() {
    if (!this.ask || this.closed) return;
    this.closed = true;
    this.deafen();
    this.hush();
    // Words still held go nowhere: nobody could take them back any more.
    this.sending = null;
    if (bar === this) bar = null;
    // The keyboard goes back to the pane it was in, unless something took it already.
    const pane = focused()?.pane;
    closeOverlay(props()?.overlay);
    if (this.typing && pane) run("pane.focus", { pane });
  }

  // Listens. Pressed again while listening, it takes what was said so far.
  talk() {
    if (this.ear && this.words) return void this.finish();
    this.hush();
    this.input.focus();
    this.listen();
  }

  listen() {
    if (this.closed) return;
    this.ear = `${Math.random().toString(36).slice(2)}${Math.random().toString(36).slice(2)}`;
    this.words = "";
    this.at = Date.now();
    this.until = 0;
    this.input.set_value("");
    run("voice.listen", { on: true, ear: this.ear, words: [...this.people(), ...this.projects()].map((p) => p.name).slice(0, 60) });
  }

  deafen() {
    if (!this.ear) return;
    this.ear = null;
    run("voice.listen", { on: false });
  }

  // What the microphone sent, for this turn only.
  hear(text) {
    if (!this.ear || !text.startsWith(`${this.ear}:`)) return;
    const [, kind, rest] = /^(heard|mic):([^]*)$/.exec(text.slice(this.ear.length + 1)) ?? [];
    if (kind === "heard") {
      const now = clean(rest);
      if (!now || now === this.words) return;
      this.words = now;
      this.at = Date.now();
      this.input.set_value(now);
    } else if (kind === "mic" && rest === "end") {
      if (this.words) this.finish(); else this.rest();
    } else if (kind === "mic") {
      this.ear = null;
      const [line, more] = micLine(rest);
      if (line) this.say({ line, more });
    }
  }

  finish() {
    const words = this.words;
    this.deafen();
    this.input.set_value("");
    this.said(words, true);
  }

  // Nothing was said: stop listening, and leave what is on screen a little longer.
  rest() {
    this.deafen();
    if (!this.ctx) this.until = Date.now() + STAY_MS;
  }

  typed() {
    const text = clean(this.input.value());
    this.deafen();
    if (!text) return;
    this.input.set_value("");
    this.said(text);
  }

  // Returns whether anything on screen changed.
  tick(now) {
    if (this.closed) return false;
    let changed = this.fresh;
    this.fresh = false;
    if (now < this.grab) this.input.focus();
    if (this.ear) {
      if (this.words && now - this.at >= PAUSE_MS) { this.finish(); changed = true; }
      else if (!this.words && now - this.at >= SILENCE_MS) { this.rest(); changed = true; }
    }
    if (this.sending) {
      const left = Math.ceil((this.sending.until - now) / 1000);
      if (left <= 0) this.send();
      if (left !== this.left) { this.left = left; changed = true; }
    }
    if (this.until && now >= this.until && !this.held && !this.sending && !this.ear && !this.input.value()) this.close();
    return changed;
  }

  // ---- what can be named

  people() { return agents().map((a) => ({ id: a.address, name: agentName(a) })); }
  projects() { return spaces().map((s) => ({ id: s.id, name: clean(s.name, 40) })); }
  scenes() { const s = shared(SCENES); return Array.isArray(s?.scenes) ? s.scenes.map((x) => String(x?.name ?? "")).filter(Boolean) : []; }
  agent(address) { return agents().find((a) => a.address === address) ?? null; }

  // ---- answers

  // line: the answer. read: what is read aloud, when it says more than the line.
  say({ line, more = "", rows = [], buttons = [], ctx = null, read = line, stay = null }) {
    this.answer = { heard: this.heard ?? "", line, more, rows, buttons };
    this.ctx = ctx;
    this.fresh = true; // drawn at the next tick: an answer can come after a wait, with no event to draw on
    // One that waits for you stays; it also listens, if you were talking.
    this.until = ctx?.wait ? 0 : Date.now() + (stay ?? (rows.length ? READ_MS : STAY_MS));
    const turn = this.turn, again = this.spoken && Boolean(ctx);
    this.read(read).then(() => {
      if (again && turn === this.turn && !this.closed && !this.ear) this.listen();
    });
  }

  // Reads an answer aloud when that is on, with macOS's own voice.
  async read(text) {
    if (shared(ALOUD) !== true || window()?.platform !== "macos" || !text) return;
    this.hush();
    const voice = execStoppable("/usr/bin/say", ["-f", "-"], { stdin: text, timeout: 60_000 }); // raw-exec: the voice reading an answer; ⌘E or a new sentence stops it
    this.voice = voice;
    await voice.catch(() => null);
    if (this.voice === voice) this.voice = null;
  }

  hush() {
    this.voice?.cancel();
    this.voice = null;
  }

  // ---- a sentence

  said(text, spoken = false) {
    const was = this.ctx;
    this.turn++;
    this.spoken = spoken;
    this.heard = clean(text);
    this.hush();
    const r = parse(text, { people: this.people(), projects: this.projects(), scenes: this.scenes() });
    // "To do what?" takes the next sentence whole, unless it says no.
    if (was?.brief && !["no", "undo"].includes(r.do)) return void this.begin({ ...was.brief, brief: clean(text, 2000) });
    this[`do_${r.do}`](r, was);
  }

  do_huh() { this.say({ line: "I didn't get that.", more: "I can show you something, start an agent, tell one something, or say what needs you." }); }

  do_undo() {
    if (this.sending) return void this.unsend();
    const back = this.back;
    if (!back) return void this.say({ line: "Nothing to undo." });
    if (!back.voice) return void this.say({ line: "Ending it needs your click.", buttons: [this.undo("Put it away")] });
    this.takeBack();
  }

  do_no(_r, was) {
    if (this.sending) return void this.unsend();
    if (was?.wait) return void this.say({ line: "Okay, nothing started." });
    this.close();
  }

  do_yes(_r, was) {
    if (was?.start) return void this.launch(was.start);
    if (was?.maybe?.length === 1) return void was.then(was.maybe[0]);
    this.say({ line: "Yes to what? Nothing is waiting on a yes." });
  }

  do_nth(r, was) {
    const list = was?.maybe ?? was?.list;
    if (!list) return void this.do_huh();
    if (!list[r.at]) return void this.say({ line: "There isn't one.", ctx: was, rows: this.answer?.rows });
    was.then(list[r.at]);
  }

  do_aloud(r) {
    this.aloud(r.on);
    this.say({ line: r.on ? "I'll read answers aloud." : "I'll stay quiet." });
  }

  do_needs() {
    const all = agents(), need = all.filter((a) => a.status === "blocked"), done = all.filter((a) => a.status === "done");
    const counted = Number(shared(STATE)?.pendingCount);
    // The app's own count also has approvals and questions that belong to no agent here.
    const others = Number.isFinite(counted) ? Math.max(0, counted - need.length) : 0;
    const list = [...need, ...done], shown = list.slice(0, ROWS), more = need.length - shown.filter((a) => a.status === "blocked").length + others;
    const line = needsLine(need.length + others, done.length);
    if (!list.length && !others) return void this.say({ line });
    const rows = shown.map((a) => this.row(a));
    if (more) rows.push({ id: "more", text: `${more} more in Needs you`, run: () => { run("astrolabe-needs-you.open", {}); this.close(); } });
    this.say({ line, rows, ctx: { list: shown.map((a) => a.address), then: (id) => this.show(id) }, read: `${line} ${shown.map((a) => `${agentName(a)} ${stateOf(a)}.`).join(" ")}` });
  }

  do_show(r) { this.which(r, (id) => this.show(id)); }

  do_pane(r) {
    if (r.maybe) return void this.which(r, (id) => this.open(r.pane, id));
    const here = agents().find((a) => a.pane === focused()?.pane) ?? agents().find((a) => a.tab === focused()?.tab);
    this.open(r.pane, r.who ?? here?.address ?? null);
  }

  do_tell(r) {
    const it = r.it ? agents().find((a) => a.pane === focused()?.pane)?.address ?? this.last ?? null : null;
    if (!r.who && !r.maybe && !it) return void this.say({ line: "Tell which agent?", more: "Start with its name, like “tell release notes to use main”." });
    if (!r.words) return void this.say({ line: "Tell it what?", more: "Say it in one go, like “tell release notes to use main”." });
    this.which(it ? { who: it } : r, (id) => this.hold(id, r.words));
  }

  // Never done by words. It opens the place where the button is.
  do_click(r) {
    const line = clickLine(r.verb);
    const waiting = agents().filter((a) => a.status === "blocked");
    const target = r.who ?? (/^(approve|allow|accept|deny|refuse|reject)$/.test(r.verb) && !r.maybe && waiting.length === 1 ? waiting[0].address : null);
    if (r.maybe) return void this.which(r, (id) => this.show(id, line));
    if (target) return void this.show(target, line);
    this.say({ line, more: "Say what to show and I'll open it." });
  }

  do_scene(r) {
    const now = shared(SCENES);
    if (now?.at === r.scene) return void this.say({ line: `${r.scene} is already up.` });
    const tab = now?.tab;
    run("scene.show", { index: r.scene, ...(tab ? { tab } : {}) });
    this.back = { voice: true, run: () => run("scene.back", tab ? { tab } : {}) };
    this.say({ line: `${r.scene} is up.`, buttons: [this.undo()] });
  }

  do_project(r) {
    const project = spaces().find((s) => s.id === r.project);
    if (!project) return void this.do_huh();
    const there = this.here();
    run("space.select", { id: project.id });
    this.back = { voice: true, run: there };
    this.say({ line: `Here's ${clean(project.name, 40)}.`, buttons: [this.undo()] });
  }

  do_start(r) {
    if (r.unknown || r.projects) {
      const list = (r.projects ? spaces().filter((s) => r.projects.includes(s.id)) : spaces()).slice(0, ROWS);
      const pick = (id) => this.begin({ project: id, harness: r.harness, brief: r.brief });
      return void this.say({
        line: r.projects?.length === 1 ? `Did you mean ${clean(list[0]?.name, 40)}?` : "Which project?",
        rows: list.map((s) => ({ id: s.id, text: clean(s.name, 40), run: () => pick(s.id) })),
        ctx: { wait: true, maybe: list.map((s) => s.id), then: pick },
      });
    }
    this.begin({ project: r.project ?? null, harness: r.harness, brief: r.brief });
  }

  // One name: goes on. Several, or one it only sounds like: asks.
  which(r, then) {
    if (r.who) return void then(r.who);
    const list = (r.maybe ?? []).map((id) => this.agent(id)).filter(Boolean);
    if (!list.length) return void this.do_huh();
    const pick = (id) => { this.turn++; then(id); };
    this.say({
      line: list.length === 1 ? `Did you mean ${agentName(list[0])}?` : "Which one did you mean?",
      rows: list.map((a) => this.row(a, () => pick(a.address))),
      ctx: { wait: true, maybe: list.map((a) => a.address), then: pick },
      read: list.length === 1 ? undefined : `Which one did you mean? ${list.map(agentName).join(", or ")}?`,
    });
  }

  // ---- showing and opening

  // Puts back the tab and pane that are up now.
  here() {
    this.grab = 0; // what comes up next takes the keyboard
    const f = focused();
    return () => {
      if (f?.tab) run("tab.select", { id: f.tab });
      if (f?.pane) run("pane.focus", { pane: f.pane });
    };
  }

  show(address, line = null) {
    const a = this.agent(address);
    if (!a) return void this.say({ line: "That agent is gone." });
    const back = this.here();
    this.last = address;
    run("agent.focus", { terminal: address });
    this.back = { voice: true, run: back };
    this.say({ line: line ?? `Here's ${agentName(a)}.`, more: line ? `The button is in ${agentName(a)}.` : "", buttons: [this.undo()] });
  }

  open(kind, address) {
    const pane = PANES.find((p) => p.kind === kind), a = address ? this.agent(address) : null, f = focused();
    const tab = a?.tab ?? f?.tab, target = a?.pane ?? f?.pane;
    if (!tab || !target) return void this.say({ line: "Open a tab first." });
    const back = this.here(), whose = a ? `${agentName(a)}'s ${pane.label}` : `the ${pane.label}`;
    const mine = () => panes().filter((p) => p.tab === tab && (pane.mod ? p.mod === pane.mod : kind === "web" ? Boolean(p.browser) : Boolean(p.terminal)));
    const had = mine();
    // Another terminal is a new one each time; anything else that is there already is shown.
    const there = kind === "terminal" ? null : had[had.length - 1];
    if (a && a.tab !== f?.tab) run("agent.focus", { terminal: a.address });
    if (there) run("pane.focus", { pane: there.pane });
    else if (kind === "web") run("browser.open", { url: "about:blank", place: "right", pane: target });
    else if (kind === "terminal") run("pane.split", { direction: "right", pane: target });
    else {
      const at = panes().find((p) => p.pane === target), space = spaces().find((s) => s.id === (a?.space ?? f?.space));
      const paneProps = { bare: true, folder: at?.cwd || space?.folder || null, on: space?.machine ?? null, ...(pane.agent ? { agent: a?.address ?? null } : {}) };
      run("pane.split", { direction: "right", pane: target, mod: pane.mod, props: paneProps });
    }
    // Undo closes only what this opened. A terminal opened here ends, so that one is a click.
    this.back = { voice: kind !== "terminal" || Boolean(there), run: () => {
      if (!there) for (const p of mine().filter((p) => !had.some((h) => h.pane === p.pane)).slice(-1)) run("pane.close", { pane: p.pane });
      back();
    } };
    this.say({ line: `Here's ${whose}.`, buttons: [this.undo()] });
  }

  takeBack() {
    const back = this.back;
    this.back = null;
    back?.run();
    this.say({ line: "Back to how it was." });
  }

  undo(label = "Undo") { return { id: "undo", label, run: () => { this.turn++; this.spoken = false; this.takeBack(); } }; }

  // ---- telling an agent

  hold(address, words) {
    const a = this.agent(address), block = this.block(a);
    if (block) return void (a ? this.show(address, block) : this.say({ line: block }));
    this.last = address;
    this.sending = { address, name: agentName(a), words, until: Date.now() + HOLD_MS };
    this.left = HOLD_MS / 1000;
    this.say({ line: `Telling ${agentName(a)}: ${words}`, ctx: { list: [], then() {} } });
  }

  block(a) { return tellBlock(a, a && panes().find((p) => p.pane === a.pane)?.mod === "astrolabe-session"); }

  unsend() {
    this.sending = null;
    this.turn++;
    this.say({ line: "Taken back. Nothing was sent." });
  }

  // The agent is looked at again when the wait is over: it may have moved on to an approval.
  async send() {
    const { address, name, words } = this.sending;
    this.sending = null;
    this.heard = "";
    const block = this.block(this.agent(address));
    if (block) return void this.say({ line: "Not sent.", more: block, stay: READ_MS });
    let r;
    try { r = await hc(["send", address, words]); } catch { r = null; }
    if (this.closed) return;
    if (!r) this.say({ line: `I couldn't tell if ${name} got it.`, more: "Look at its pane before you say it again.", stay: READ_MS });
    else if (r.code !== 0) this.say({ line: `${name} didn't take it.`, more: clean(r.stderr || r.stdout, 160), stay: READ_MS });
    else this.say({ line: `Told ${name}.`, read: "Sent." });
  }

  // ---- starting an agent

  async begin({ project, harness, brief }) {
    const turn = ++this.turn, space = spaces().find((s) => s.id === (project ?? focused()?.space));
    if (!space) return void this.say({ line: "Open a project first." });
    const place = clean(space.name, 40);
    if (!brief) return void this.say({ line: `Start one in ${place}. To do what?`, ctx: { wait: true, brief: { project: space.id, harness } } });
    // Asking the project's shell what is installed can take a second.
    this.answer = { heard: this.heard, line: `Looking at what's installed in ${place}`, more: "", rows: [], buttons: [] };
    this.fresh = true;
    this.until = 0;
    let known;
    try { known = await knownAgents({ on: space.machine }); } catch { known = []; }
    if (turn !== this.turn || this.closed) return;
    const ready = known.filter((k) => k.installed);
    const kind = harness ? ready.find((k) => [plain(k.key), plain(k.name)].includes(harness) || plain(k.name).startsWith(harness)) : ready[0];
    if (!kind) return void this.say({ line: harness ? `${harness[0].toUpperCase()}${harness.slice(1)} isn't installed there.` : "No agent is installed there." });
    const start = { space: space.id, argv: kind.run, brief, name: nameOf(brief) };
    this.say({
      line: `Start ${kind.name} in ${place}?`, more: brief,
      buttons: [{ id: "go", label: "Start it", solid: true, run: () => this.launch(start) }, { id: "no", label: "Not now", run: () => this.do_no(null, this.ctx) }],
      ctx: { wait: true, start }, read: `Start ${kind.name} in ${place}, to ${brief[0].toLowerCase()}${brief.slice(1)}?`,
    });
  }

  launch({ space, argv, brief, name }) {
    this.turn++;
    const back = this.here(), tabs = () => spaces().find((s) => s.id === space)?.tabs ?? [], had = tabs().map((t) => t.id);
    run("tab.new", { space, argv, task: brief, ...(name ? { name } : {}) });
    // Undo closes that tab as the person would: it is held, and can be reopened for a while.
    this.back = { voice: false, run: () => {
      const tab = tabs().filter((t) => !had.includes(t.id)).find((t) => !name || t.name === name);
      if (tab) run("tab.close", { id: tab.id });
      back();
    } };
    this.say({ line: "Started.", more: name, buttons: [this.undo("Put it away")] });
  }

  // ---- drawing

  row(a, then = () => this.show(a.address)) {
    return { id: a.address, text: agentName(a), note: stateOf(a), need: a.status === "blocked", run: () => { this.spoken = false; then(); } };
  }

  render() {
    if (!this.ask) return div();
    const t = theme(), a = this.answer, on = Boolean(this.ear);
    return rise(v_flex().id("say").track_focus(this.handle).w(WIDTH).gap(12).p(12).bg(t.popover).border_1().border_color(t.border).rounded(RADIUS.card).shadow_lg()
      .on_key_down((e, cx) => { if (e.key === "escape") { cx.stop_propagation(); this.close(); } })
      .on_hover((over) => {
        this.held = over;
        if (!over && this.until) this.until = Math.max(this.until, Date.now() + STAY_MS / 2);
      })
      .when(Boolean(a), (el) => el.child(this.reply(t, a)))
      .when(Boolean(this.sending), (el) => el.child(h_flex().gap(12).items_center().text_size(TEXT.body)
        .child(div().flex_1().text_color(t.muted).child(`Sends in ${Math.max(1, this.left)}`))
        .child(this.button(t, { id: "unsend", label: "Take it back", run: () => { this.spoken = false; this.unsend(); } }))))
      .child(h_flex().gap(8).items_center()
        .child(this.ears(t, on))
        .child(Input.new(this.input).flex_1().h(32).px(8).rounded(RADIUS.control).border_1().border_color(t.input).bg(t.background).text_size(TEXT.body).text_color(t.foreground))
        .child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(on ? "Listening" : window()?.platform === "macos" ? "⌘E to talk" : "Enter"))
        .child(div().id("say-close").flex_none().size(24).flex().items_center().justify_center().rounded(RADIUS.control).text_color(t.muted)
          .cursor_pointer().tooltip("Close").hover(liftText(t)).active(sink).on_click((_e, cx) => { cx.stop_propagation(); this.close(); }).child(svg("mods/workspace-chrome/x.svg").size(12)))), this.risen);
  }

  // Five small bars: bright while it listens. Pressing them is ⌘E.
  ears(t, on) {
    return h_flex().id("say-talk").flex_none().size(32).gap(2).items_center().justify_center().rounded(RADIUS.control).cursor_pointer()
      .tooltip(on ? "Listening" : "Talk").hover(lift(t)).active(sink)
      .on_click((_e, cx) => { cx.stop_propagation(); this.talk(); cx.notify(); })
      .children(BARS.map((h) => div().flex_none().w(2).h(on ? h : 4).rounded(RADIUS.pill).bg(on ? t.foreground : t.dim)));
  }

  reply(t, a) {
    return v_flex().gap(8).px(4)
      .when(Boolean(a.heard), (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(`“${a.heard}”`)))
      .child(div().text_size(TEXT.title).font_semibold().text_color(t.foreground).child(a.line))
      .when(Boolean(a.more), (el) => el.child(div().text_size(TEXT.body).text_color(t.muted).child(a.more)))
      .when(a.rows.length > 0, (el) => el.child(v_flex().gap(4).children(a.rows.map((r, i) => this.line(t, r, i)))))
      .when(a.buttons.length > 0, (el) => el.child(h_flex().gap(8).children(a.buttons.map((b) => this.button(t, b)))));
  }

  line(t, r, i) {
    return h_flex().id(`say-row-${i}`).h(32).px(8).gap(8).items_center().rounded(RADIUS.control).bg(t.raised).cursor_pointer().hover(lift(t)).active(sink)
      .on_click((_e, cx) => { cx.stop_propagation(); r.run(); cx.notify(); })
      .child(div().flex_none().size(8).rounded(RADIUS.pill).bg(r.need ? t.accent : t.dim))
      .child(div().flex_none().max_w(WIDTH / 2).truncate().text_size(TEXT.body).font_medium().text_color(t.foreground).child(r.text))
      .when(Boolean(r.note), (el) => el.child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(t.muted).child(r.note)));
  }

  button(t, { id, label, solid, run: go }) {
    return div().id(`say-${id}`).flex_none().h(28).px(12).flex().items_center().rounded(RADIUS.control).bg(solid ? t.solid : t.raised)
      .text_size(TEXT.meta).font_medium().text_color(solid ? t.solid_foreground : t.foreground).cursor_pointer().hover(solid ? dim : lift(t)).active(solid ? dimMore : sink)
      .on_click((_e, cx) => { cx.stop_propagation(); go(); cx.notify(); })
      .child(label);
  }
}
