// FORK(astrolabe-studio): the Studio pane (Linear CAM-2996): a board of parts and wires, drawn by hand.
// Boards are files in Cadence Studio's own format (board.js) under `<app home>/astrolabe/studio/boards`, so an agent
// can read and write them too, and what it writes shows here at once.
//
// Open it with `pane.split {direction, pane, mod: "astrolabe-studio", props: {board?, agent?, folder?}}`;
// the tab row's Studio toggle does.
//
// Hands: drag a part to move it by quarter cells, its right-hand knob to wire it (onto nothing: pick a new part
// there), a picked wire's middle to bend it and its ends to move them, the board to pan; scroll pans, a pinch or
// Cmd and scroll zooms; double-click an empty spot for a part, or a part or wire to name it. With Shift, a click
// picks one more and a drag picks all in the frame.
// Keys: arrows move what is picked, with Shift by a quarter cell; Tab goes to the next, Enter names it, Delete,
// T tidies the board or what is picked, Cmd-Z, Shift-Cmd-Z, Cmd-A for all, and Cmd-C, X, V and D for parts, also from Cadence Studio's own page.
import { View, div } from "gpui-kit";
import { Input, InputState, v_flex } from "gpui-base";
import { agents, appHome, checking, exec, focused, hc, home, props, readTextFile, run, settings, shared, spaces, terminals, theme, watchFolder, window, writeTextFile } from "herdr";
import { TEXT, RADIUS, WIDTH, quiet, reaches } from "astrolabe/tokens.js";
import { look, spaceHue } from "astrolabe/parts.js";
import { addLink, addPart, boardId, boardText, boxed, copyParts, newBoard, partOf, pasteParts, refusal, remove, resize, setBoard, setKind, setLink, setNode, sized, tidy, unplaced } from "./board.js";
import * as core from "./core-board.js";
import { FINE, LIMITS, freeCell, isBox, isId, within } from "./core-board.js";
import { CELL, PART, STEP, ZOOM, bendBy, cellAt, dropAt, fit, hit, inside, knobsOf, onWay, placeOf, reveal, snap, tidied, wires, zoomAt } from "./plan.js";
import { OpenBoard, listBoards } from "./files.js";
import { boardList, boardLook, head, hintCard, hintColor, hintId, hintPlaces, lineOf, liveCard, manyCard, noteBar, partCard, partsFor, picker, tray, wireCard } from "./boardlook.js";
import { besideAgent, agentAt, readHints, sameAgent, sendRefusal, sendText, takeHint, withoutHints } from "./suggest.js";
import { LABEL, crewOf, moved, others, place, startText, startsOn, ways } from "./live.js";
import { iconsPath, pluginParts } from "./plugin.js";

const FOLDER = "astrolabe/studio"; // under the app's home: boards/, and icons/ from the plugin
const LAST = "board"; // this pane's own storage: the board it showed last
const NONE = [];
const SLOP = 4; // a press that moves less than this is a click
const WINDOWS = () => window()?.platform === "windows";

// The files right in a folder, links left out; none when there is no folder yet.
async function namesIn(folder) {
  if (WINDOWS()) {
    const out = await exec("cmd", ["/d", "/c", "dir", "/b", "/a-d-l", folder.replace(/\//g, "\\")]).catch(() => null);
    return out?.code === 0 ? out.stdout.split(/\r?\n/) : [];
  }
  const out = await exec("find", [folder, "-mindepth", "1", "-maxdepth", "1", "-type", "f", "-name", "*.json", "-print0"]);
  return out.stdout.split("\0").map((p) => p.slice(p.lastIndexOf("/") + 1));
}

const io = { read: (path) => readTextFile(path), write: writeTextFile, list: namesIn };

export default class Studio extends View {
  init(_props, cx) {
    const p = props() ?? {};
    this.folder = `${appHome()}/${FOLDER}/boards`;
    this.open = null; // files.js OpenBoard
    this.boards = null; // the list, once read
    this.reading = true;
    this.view = null; // null: the whole board, however big the pane
    this.size = null;
    this.sel = null; this.hovered = null; this.gesture = null;
    this.also = new Set(); // the other picked parts, when more than one is
    this.pointer = null; // the cell under the pointer: where a paste goes
    this.menu = null; // "boards", or { family, from?, at?, change? } while a part is picked for a place, or a new kind for one
    this.name = null; // { kind: "part" | "wire" | "board", id, input, was, max }: the name being typed
    this.extra = []; // the plugin's parts
    this.trouble = null; // what went wrong outside a board
    this.agent = typeof p.agent === "string" ? p.agent : null; // the terminal of the agent it opened beside
    this.live = p.live === true; this.starting = null; // showing where the agents are; the part one is being started on
    this.folder0 = typeof p.folder === "string" ? p.folder : null; // where a started agent works
    this.sending = false; this.said = null; // what came of the last Send
    this.answered = new Map(); // what was kept (its part's or wire's id) or dropped (null), by its words
    this.swept = new Set(); // those taken out of the file
    this.stuck = null; // the file's text that couldn't be changed, so a write that fails isn't tried forever
    this.hintText = null; this.hints = []; // the suggestions file, and those the board can take
    this.keys = cx.focus_handle();
    this.find = InputState.new({ placeholder: "Find a part" });
    this.find.on("change", (_e, cx) => cx.notify());
    this.find.on("submit", (_e, cx) => { const [first] = this.choices(); if (first) this.add(first, cx); });
    if (checking()) return;
    cx.spawn(async (cx) => {
      await this.relist(cx);
      const last = isId(p.board) ? p.board : localStorage.getItem(LAST);
      const first = this.boards.find((b) => b.file === last) ?? this.boards.find((b) => !b.archived);
      if (first) await this.show(first.file, cx);
      this.reading = false;
      cx.notify();
      await this.follow(cx);
    });
    cx.spawn((cx) => this.loadPlugin(cx));
  }

  async relist(cx) {
    try { this.boards = await listBoards(io, this.folder); this.trouble = null; } catch (e) { this.boards ??= []; this.trouble = `The diagrams folder can't be read: ${tidy(String(e?.message ?? e), 160)}`; }
    cx.notify();
  }

  // Keeps the open board in step with its file.
  async follow(cx) {
    for (;;) {
      try {
        this.watch = watchFolder(this.folder);
        this.watch.catch?.(() => {}); // awaited below, after the read
        await this.open?.load();
        await this.readHints(cx);
        await this.watch;
        if (this.menu === "boards") await this.relist(cx);
      } catch {
        // No folder until the first board is saved, or no watch to be had: look again in a while.
        await new Promise((done) => cx.timer.after(5000, done));
      }
    }
  }

  // Parts from an installed Cadence Studio plugin. Without one, the parts that ship are all there are.
  async loadPlugin(cx) {
    try {
      const path = iconsPath((await readTextFile(`${home()}/.claude/plugins/installed_plugins.json`)) ?? "");
      const parts = path ? pluginParts((await readTextFile(path)) ?? "", `${FOLDER}/icons`) : [];
      for (const p of parts) {
        const file = `${appHome()}/${p.icon}`, was = await readTextFile(file);
        // Two panes opening at once can both write it; the first one's file is the same.
        if (was !== p.svg) await writeTextFile(file, p.svg, was).catch(() => {});
      }
      this.extra = parts.map(({ svg: _svg, ...p }) => p);
      cx.notify();
    } catch { /* a plugin that can't be read adds nothing */ }
  }

  // Saves what is open. False when it can't be: the board stays, with its note saying why.
  async leave(cx) {
    this.commitName();
    await this.open?.saving;
    if (!this.open?.unsaved) return true;
    this.menu = null;
    cx.notify();
    return false;
  }

  // ---- the agent beside it ----

  hintPath() { return `${this.folder}/${this.open.file}.suggest.json`; }

  // What the agent suggests for the open board, if anything.
  async readHints(cx) {
    const open = this.open;
    if (!open?.board) return;
    const text = await readTextFile(this.hintPath()).catch(() => null);
    if (this.open !== open) return;
    if (text === this.hintText) { if (text !== this.stuck) this.sweep(cx); return; }
    this.hintText = text;
    this.said = null;
    this.fresh();
    // Something new to answer comes into view, unless the board is in use. (A view of the whole board has it.)
    const known = this.known ?? new Set(), first = this.hints.find((h) => h.at && !known.has(h.key)), { width, height } = this.stage();
    const whole = text === null || readHints(text, open.board) !== null; // or half a file, mended by its next change
    if (whole) { this.known = new Set(this.hints.map((h) => h.key)); this.sweep(cx); }
    if (first && this.view && !this.live && !this.gesture && !this.menu && !this.sel) this.view = reveal(this.view, first.at, width, height);
    cx.notify();
    if (whole) return;
    // One that stays broken is worth saying.
    cx.spawn(async (cx) => {
      await cx.sleep(4000);
      if (this.open !== open || this.hintText !== text) return;
      this.said = { text: `The suggestions in ${open.file}.suggest.json can't be read: it isn't valid JSON.`, error: true };
      cx.notify();
    });
  }

  // The hints this board can take as it is now: one whose part went is left out.
  fresh() {
    const read = this.hintText !== null && this.board ? readHints(this.hintText, this.board) : [], on = (id) => Boolean(this.node(id));
    // While half a file is there, those already shown stay, but for one whose parts went.
    const all = read ?? (this.board ? this.hints.filter((h) => (h.wire ? [h.wire.from, h.wire.to] : h.between ?? []).every(on) && !(h.wire && this.board.links.some((l) => l.from === h.wire.from && l.to === h.wire.to))) : []);
    const next = all.filter((h) => !this.isAnswered(h.key));
    if (next.length !== this.hints.length || next.some((h, i) => h.key !== this.hints[i].key || h.at?.x !== this.hints[i].at?.x || h.at?.y !== this.hints[i].at?.y)) this.hints = next;
    if (this.sel?.startsWith("hint:") && !this.hint(this.sel)) this.sel = null;
  }
  // Whether it was answered. One that was kept, undone, and then suggested again waits again.
  isAnswered(key, answered = this.answered, board = this.board, swept = this.swept) {
    const id = answered.get(key), has = (list) => Boolean(list?.some((x) => x.id === id));
    return answered.has(key) && (id === null || !swept.has(key) || has(board?.nodes) || has(board?.links));
  }
  hint(id) { return this.hints.find((h) => hintId(h.id) === id) ?? null; }

  // Keeps a suggestion as one edit to undo, or drops it. Either way it leaves the file.
  answer(hint, keep, cx) {
    let kept = null;
    // The next one's card takes this one's place: a double-click answers only the first.
    if (Date.now() - (this.answeredAt ?? 0) < 400) return;
    this.answeredAt = Date.now();
    if (keep) {
      this.commitName();
      const made = takeHint(this.board, hint);
      if (!made) { this.trouble = "This diagram is full, so the suggestion can't go on it."; cx.notify(); return; }
      this.edit(made.board, cx);
      this.sel = null;
      kept = made.id;
    }
    this.answered.set(hint.key, kept);
    this.fresh();
    this.sweep(cx);
    cx.notify();
  }

  // Takes what was answered out of the suggestions file, once the board that holds it is saved. Tried again
  // after each save and each change to the file, so a failed save or half a file only puts it off.
  sweep(cx) {
    const open = this.open, answered = this.answered, swept = this.swept, path = open && this.hintPath();
    if (!answered.size) return;
    const job = async (cx) => {
      await open.saving;
      for (let tries = 0; tries < 3; tries++) {
        if (open.unsaved) return;
        const was = await readTextFile(path).catch(() => null), next = was && withoutHints(was, new Set([...answered.keys()].filter((key) => this.isAnswered(key, answered, open.board, swept))));
        if (!next) return; // nothing of it there, or half written
        this.stuck = was;
        try { await writeTextFile(path, next, was); this.stuck = null; for (const key of answered.keys()) swept.add(key); if (this.open === open) { this.hintText = next; this.fresh(); cx.notify(); } return; } catch { /* changed under it: again */ }
      }
      this.trouble = "The suggestion's file can't be changed, so it may come back.";
      cx.notify();
    };
    cx.spawn((cx) => (this.answering = Promise.resolve(this.answering).then(() => job(cx))));
  }

  // After the board went back to the file's: a suggestion kept only on the board that went waits again.
  unkeep() {
    for (const [key, id] of this.answered) if (id && !this.node(id) && !this.link(id)) this.answered.delete(key);
    this.fresh();
  }

  // ---- live ----

  crew() { return this.board ? crewOf(agents(), terminals(), this.open.file, this.board) : new Map(); }

  // The agents on this computer: one elsewhere can't read the board.
  near() { const far = new Set(spaces().filter((s) => s.machine).map((s) => s.id)); return agents().filter((a) => !far.has(a.space)); }

  setLive(on, cx) {
    if (this.live === on) return;
    this.commitName();
    this.live = on; this.menu = null; this.gesture = null; this.name = null; this.sel = null; this.also.clear(); this.hovered = null;
    cx.notify();
  }

  // Puts an agent on a part, or takes it off (no id): its terminal's label says so.
  async put(terminal, id, open) {
    const out = await hc(["label", terminal, `${LABEL}=${id ? place(open.file, id) : ""}`]);
    if (out.code !== 0) throw new Error(tidy(out.stderr || out.stdout, 160) || "the terminal took no label");
  }

  // What went wrong with one board, said over that board, or over the one open since with its name.
  tell(open, text) {
    if (this.open?.file === open.file) this.said = { text, error: true };
    else this.trouble = `${tidy(open.board?.board.title, 60) || open.file}: ${text}`;
  }

  bring(who, id, cx, then = () => {}) {
    const open = this.open;
    cx.spawn(async (cx) => {
      try { await this.put(who.terminal, id, open); if (this.open === open) then(cx); } catch (e) { this.tell(open, `${who.name} wasn't moved: ${tidy(String(e?.message ?? e), 160)}`); }
      cx.notify();
    });
  }

  // A new tab with Claude in it, whose first message says which part it is on. The app doesn't say which terminal
  // it made, so it is the agent in a tab of this name that wasn't there before. Its message also asks it to put
  // itself on the part, for when this pane closes first or the agent is slow to come up.
  start(id, cx) {
    if (this.starting) { this.said = { text: `Claude is still starting on ${this.starting.name}. Try again in a moment.`, error: false }; cx.notify(); return; }
    this.commitName();
    const open = this.open, name = `${tidy(this.node(id)?.label, 28) || id}`, space = focused()?.space ?? null, before = new Set(agents().map((a) => a.address));
    if (spaces().find((s) => s.id === space)?.machine) { this.said = { text: "This space is on another computer, and an agent there can't read this diagram.", error: false }; cx.notify(); return; }
    this.starting = { file: open.file, id, name }; this.said = null;
    cx.notify();
    cx.spawn(async (cx) => {
      let why = null;
      try {
        await open.saving;
        if (open.unsaved || open.problem || open.disk === null) throw new Error("the diagram isn't saved yet");
        run("tab.new", { ...(space ? { space } : {}), ...(this.folder0 ? { folder: this.folder0 } : {}), name, argv: ["claude"], task: startText(open.path, open.file, id), focus: false });
        let made = null, on = null;
        for (let i = 0; i < 40 && !made; i++) {
          await cx.sleep(500);
          // One with a place already is another pane's, or put itself here.
          on = new Map(terminals().map((x) => [x.address, x.labels?.[LABEL]]));
          made = agents().find((a) => !before.has(a.address) && a.tab_name === name && (!space || a.space === space) && [undefined, "", place(open.file, id)].includes(on.get(a.address)));
        }
        if (!made) { this.tell(open, `Claude isn't up yet on ${name}. Look at its new tab: it may be asking you something. It shows here once it runs.`); }
        else if (!on.get(made.address)) await this.put(made.address, id, open);
      } catch (e) { why = tidy(String(e?.message ?? e), 200); }
      this.starting = null;
      if (why) this.tell(open, `Not started: ${why}.`);
      cx.notify();
    });
  }

  beside() { return besideAgent(agents(), this.agent, focused()?.tab); }

  // Asks the agent to read the board. The board is on disk first, and the agent is still the one clicked for.
  send(cx) {
    if (this.sending || !this.board) return;
    this.commitName();
    const open = this.open, agent = this.beside(), no = sendRefusal(agent);
    if (no) { this.said = { text: no, error: false }; cx.notify(); return; }
    this.sending = true; this.said = null;
    cx.notify();
    cx.spawn(async (cx) => {
      let why = null;
      try {
        await open.saving;
        const now = agentAt(agents(), agent.terminal);
        const no = sendRefusal(now);
        if (open.unsaved || open.problem || open.disk === null) why = "the diagram isn't saved yet";
        else if (no) why = no.replace(/\.$/, "");
        else if (!sameAgent(agent, now)) why = `${agent.name} changed since you pressed. Try again`;
        else { const out = await hc(["send", agent.terminal, sendText(open.path, open.file)]); if (out.code !== 0) why = tidy(out.stderr || out.stdout, 160) || "the agent didn't take it"; }
      } catch (e) { why = tidy(String(e?.message ?? e), 160); }
      this.sending = false;
      if (this.open !== open) { if (why) this.trouble = `${tidy(open.board?.board.title, 60) || open.file} was not sent: ${why}.`; }
      else this.said = why ? { text: `Not sent: ${why}.`, error: true } : { text: `Sent to ${agent.name}. It answers in its own pane.`, error: false };
      cx.notify();
    });
  }

  async show(file, cx) {
    if (!(await this.leave(cx))) return false;
    this.sel = null; this.also.clear(); this.name = null; this.hovered = null; this.pointer = null; // a name still being typed is the old board's
    this.menu = null; this.view = null; this.gesture = null;
    this.hintText = null; this.hints = []; this.said = null; this.known = null; this.answered = new Map(); this.swept = new Set();
    const open = new OpenBoard(io, this.folder, file, () => { if (this.open === open) { this.settle(); if (!open.unsaved && !open.saving) this.sweep(cx); } cx.notify(); });
    this.open = open;
    localStorage.setItem(LAST, file);
    await open.load();
    await this.readHints(cx);
    cx.notify();
    return true;
  }

  create(cx) {
    cx.spawn(async (cx) => {
      if (!(await this.leave(cx))) return;
      await this.relist(cx); // another pane or an agent may have taken the name
      const taken = new Set(this.boards.map((b) => b.file)), n = this.boards.filter((b) => /^New diagram(?: \d+)?$/.test(b.title)).length;
      const title = n ? `New diagram ${n + 1}` : "New diagram", file = boardId(title, taken);
      try {
        await writeTextFile(`${this.folder}/${file}.json`, boardText(newBoard(file, title)), null);
      } catch (e) {
        this.trouble = `The diagram wasn't made: ${tidy(String(e?.message ?? e), 160)}`;
        cx.notify();
        return;
      }
      if (!(await this.show(file, cx))) return;
      await this.relist(cx);
      this.openBoards(cx); // its name is the first thing to give it
    });
  }

  async close() {
    this.watch?.cancel?.();
    this.commitName();
    await this.open?.saving;
    await this.answering;
  }

  // ---- what is picked, and its name ----

  get board() { return this.open?.board ?? null; }
  node(id) { return this.board?.nodes.find((n) => n.id === id) ?? null; }
  link(id) { return this.board?.links.find((l) => l.id === id) ?? null; }

  nameField(kind, id, was, max) {
    const input = InputState.new({ value: was, ...(kind === "wire" ? { placeholder: "Words on the wire" } : {}) });
    this.name = { kind, id, input, was, max };
    input.on("submit", (_e, cx) => { this.commitName(); this.menu = null; this.keys.focus(); cx.notify(); });
    input.on("blur", (_e, cx) => { this.commitName(); cx.notify(); });
  }

  pick(id) {
    if (this.sel === id && this.name?.id === id && !this.also.size) return;
    this.commitName();
    this.sel = id;
    this.also.clear();
    this.name = null;
    const node = this.node(id), link = node ? null : this.link(id);
    if (node) this.nameField("part", id, tidy(node.label, LIMITS.label), LIMITS.label);
    else if (link) this.nameField("wire", id, tidy(link.label, LIMITS.words), LIMITS.words);
  }

  // Every picked part, the one picked last first.
  picks() { return this.node(this.sel) ? [this.sel, ...this.also] : []; }
  pickAll(ids) {
    const [first = null, ...rest] = ids;
    this.pick(first);
    if (!rest.length) return;
    this.name = null;
    this.also = new Set(rest);
  }

  // Keeps a typed name. An empty one puts the old one back, but a wire needs no words.
  commitName() {
    const n = this.name;
    if (!n || !this.board) return;
    const typed = tidy(n.input.value(), n.max);
    if (!typed && n.kind !== "wire") { n.input.set_value(n.was); return; }
    if (n.input.value() !== typed) n.input.set_value(typed);
    if (typed === n.was) return;
    n.was = typed;
    if (n.kind === "board") this.open.edit(setBoard(this.board, { title: typed }));
    else if (this.node(n.id)) this.open.edit(setNode(this.board, n.id, { label: typed }));
    else if (this.link(n.id)) this.open.edit(setLink(this.board, n.id, { label: typed || undefined }));
  }

  // ---- edits ----

  // An edit that may be refused: { board } or { error }. What can't be seen on the board is said.
  place(made, cx, box = false) {
    const why = refusal(made, box);
    if (why || this.said?.refused) { this.said = why && { text: why, error: false, refused: true }; cx.notify(); }
    if (made.board) this.edit(made.board, cx);
  }

  edit(board, cx) {
    // The view stays put under an edit, even one that was following the whole board.
    this.view = this.now();
    if (this.said?.refused) this.said = null;
    const done = this.open.edit(board);
    cx.notify();
    return done;
  }

  // After any change to the board, from here or elsewhere: nothing stays picked or held that is gone,
  // and a name field nobody is typing in shows the name as it is now.
  settle() {
    this.fresh();
    const gone = (id) => id && !this.node(id) && !this.link(id) && !this.hint(id), n = this.name;
    const held = this.gesture?.node, now = held && this.node(held.id);
    // Moved elsewhere while held here: where it would land is anyone's guess, so let go.
    if (gone(this.gesture?.id) || (now && ["x", "y", "w", "h", "dx", "dy"].some((k) => now[k] !== held[k]))) this.gesture = null;
    if (this.gesture?.roots?.some((id) => !this.node(id))) this.gesture = null;
    for (const id of this.also) if (!this.node(id)) this.also.delete(id);
    if (gone(this.sel)) { const [next = null, ...rest] = this.also; this.also.clear(); this.sel = null; if (n && n.kind !== "board") this.name = null; if (next) this.pickAll([next, ...rest]); }
    if (!n || !this.board || n.input.value() !== n.was) return;
    const name = n.kind === "board" ? tidy(this.board.board.title, n.max) || this.open.file : tidy((this.node(n.id) ?? this.link(n.id))?.label, n.max);
    if (name !== n.was) { n.was = name; n.input.set_value(name); }
  }

  undo(cx, redo = false) {
    this.commitName();
    this.view = this.now();
    if (this.said?.refused) this.said = null;
    if (this.menu !== "boards") this.menu = null; // what a new part would follow may go
    if (redo ? this.open?.redo() : this.open?.undo()) cx.notify();
  }

  choices() { return partsFor(this.menu?.family, this.find.value(), this.extra); }

  // Opens the part picker. `place`: { at?: cell, from?: the part to wire it from }, or { change: the part to make another kind }.
  offer(family, place, cx) {
    this.commitName();
    this.menu = { family, ...place };
    this.find.set_value("");
    this.find.focus();
    cx.notify();
  }

  add(part, cx) {
    const { from = null, at = null, change = null } = this.menu ?? {};
    if (change) {
      this.menu = null;
      if (!this.node(change)) { cx.notify(); return; } // it went while the picker was open
      this.edit(setKind(this.board, change, part, this.extra), cx);
      this.sel = null; this.name = null; // its name may be another one now
      this.pick(change);
      this.keys.focus();
      return;
    }
    const next = from && this.node(from);
    // Beside the part it follows, else where it was asked for, else in the middle of what shows.
    const view = this.now(), size = this.stage();
    const middle = cellAt((size.width / 2 - view.x) / view.s, (size.height / 2 - 36 - view.y) / view.s);
    const spot = at ?? (next ? { x: next.x + (next.w ?? 1), y: next.y } : freeCell(this.board, middle.x, middle.y));
    const made = addPart(this.board, part, spot, next ? from : null);
    this.menu = null;
    if (!made) { this.trouble = `A diagram holds ${LIMITS.nodes} parts at most.`; cx.notify(); return; }
    this.edit(made.board, cx);
    this.pick(made.id);
    this.view = reveal(this.view, this.node(made.id), size.width, size.height);
    this.keys.focus();
    cx.notify();
  }

  removePicked(cx) {
    if (!this.sel) return;
    const hint = this.hint(this.sel);
    if (hint) this.answer(hint, false, cx);
    else this.drop([this.sel, ...this.also], cx);
  }

  drop(ids, cx) {
    this.name = null; this.sel = null; this.also.clear(); this.hovered = null;
    this.edit(ids.reduce((board, id) => remove(board, id), this.board), cx);
    this.keys.focus();
  }

  // ---- copy and paste: the text Cadence Studio's own page reads and writes too ----

  // What is picked as { text, ids }; null when it can't be copied, which is then said.
  copied(cx) {
    this.commitName();
    const made = copyParts(this.board, this.picks());
    if (made?.error) { this.said = { text: made.error, error: false }; cx.notify(); }
    return made?.text ? made : null;
  }

  copy(cx) { const made = this.copied(cx); if (made) cx.write_to_clipboard(made.text); return made; }

  // Takes away exactly what was copied: a box goes with what is in it.
  cut(cx) { const made = this.copy(cx); if (made) this.drop(made.ids, cx); }

  paste(text, at, cx) {
    this.commitName();
    const made = pasteParts(this.board, text, at);
    if (made.error) { this.said = { text: made.error, error: false }; cx.notify(); return; }
    this.said = null;
    this.edit(made.board, cx);
    this.pickAll(made.ids.filter((id) => !made.ids.some((o) => o !== id && within(this.board, o).includes(id))));
    const { width, height } = this.stage();
    this.view = reveal(this.view, this.node(this.sel), width, height);
    cx.notify();
  }

  duplicate(cx) { const made = this.copied(cx); if (made) this.paste(made.text, null, cx); }

  // ---- the hand ----

  zoomed() { return settings().zoom || 1; }
  stage() { return this.size ?? { width: 800, height: 560 }; }
  now() {
    if (this.view) return this.view;
    const { width, height } = this.stage(), board = this.board, was = this.whole, hints = this.live ? NONE : this.hints; // Live doesn't draw them
    if (!board) return { x: 0, y: 0, s: 1 };
    if (was?.board !== board || was.hints !== hints || was.width !== width || was.height !== height) {
      const all = { ...board, nodes: [...board.nodes, ...hints.filter((h) => h.at).map((h) => ({ id: hintId(h.id), ...h.at }))] };
      const wide = hints.length ? fit(all, width, height) : null;
      // One suggested far away doesn't shrink the board out of sight.
      this.whole = { board, hints, width, height, view: wide && wide.s > ZOOM.min ? wide : fit(board, width, height) };
    }
    return this.whole.view;
  }

  // A mouse event as a point on the stage, and on the board.
  point(e) {
    const z = this.zoomed(), view = this.now(), x = (e.local_position?.x ?? 0) / z, y = (e.local_position?.y ?? 0) / z;
    return { x, y, bx: (x - view.x) / view.s, by: (y - view.y) / view.s };
  }

  // How far a held part has come, in board pixels. Scrolling moves the board under the pointer, so
  // it is measured on the board, not on the screen.
  pulled(g) { const v = this.now(); return { bx: (g.to.x - v.x) / v.s, by: (g.to.y - v.y) / v.s, dx: (g.to.x - v.x) / v.s - g.at.bx, dy: (g.to.y - v.y) / v.s - g.at.by }; }

  // The view moved under a drag of the board itself: it goes on from here.
  regrip() { const g = this.gesture; if (g && (g.type === "pan" || g.type === "wire")) { g.at = g.to; g.view = this.view; } }

  handles() {
    if (this.live) return new Set(); // nothing to pull while it only shows
    return new Set([this.also.size ? null : this.sel, this.hovered].filter((id) => id && (this.node(id) || id === this.sel)));
  }

  // What is under a point of the board.
  under(at) { return hit(this.board, at.bx, at.by, { showPort: this.handles(), scale: this.now().s, drawn: wires(this.board), picked: !this.live && this.link(this.sel) ? this.sel : null }); }

  // How far the parts a drag holds go, in quarter cells: a box takes them all by whole cells.
  step(g, { dx, dy }) { return snap(g.node, dx, dy, g.roots.some((id) => isBox(this.node(id)))); }

  // The size a box is pulled to by its corner.
  grown(g, n, { dx, dy }) { return [g.id, (n.w ?? 1) + dx / CELL.w, (n.h ?? 1) + dy / CELL.h]; }

  // The board as a drag of a box's corner or a wire would leave it.
  tried(g, { bx, by, dx, dy }) {
    const n = this.node(g.id);
    if (g.type === "grip" && n) return resize(this.board, ...this.grown(g, n, { dx, dy }));
    if (g.type === "bend") return setLink(this.board, g.id, { bend: bendBy(g.wire, dx, dy, LIMITS.bend) || undefined });
    const to = g.type === "end" ? dropAt(this.board, bx, by) : null, link = to && this.link(g.id);
    if (!link || to === link.from || to === link.to) return this.board;
    const next = { from: link.from, to: link.to, [g.end]: to };
    return this.board.links.some((l) => l.id !== link.id && l.from === next.from && l.to === next.to) ? this.board : setLink(this.board, g.id, next);
  }

  down(e, cx) {
    this.keys.focus();
    this.commitName();
    if (!this.board) return;
    this.menu = null;
    const at = this.point(e), view = this.now(), found = this.under(at), shift = e.modifiers?.shift === true;
    this.view = view;
    if (this.live) {
      const id = found && found.type !== "wire" ? found.id : null;
      this.gesture = { type: "pan", id, node: this.node(id), at, view, moved: false, to: at, ids: null };
      cx.notify();
      return;
    }
    const solid = found && ["part", "box"].includes(found.type);
    if (shift && solid) {
      // One more, or one fewer.
      const ids = this.picks();
      this.gesture = null;
      this.pickAll(ids.includes(found.id) ? ids.filter((id) => id !== found.id) : [found.id, ...ids]);
      cx.notify();
      return;
    }
    if (shift) { this.gesture = { type: "frame", id: null, node: null, at, view, moved: false, to: at, ids: null }; cx.notify(); return; }
    const near = hintPlaces(this.board, this.hints).find(({ p, ways }) => (p ? Math.hypot(at.bx - p.x, at.by - p.y) <= PART.ring : !found && ways.some((w) => onWay(w.steps, at.bx, at.by, view.s))));
    if (near) { this.gesture = null; this.pick(hintId(near.hint.id)); cx.notify(); return; }
    if (!found && e.click_count === 2) { this.gesture = null; this.pick(null); this.offer("flow", { at: cellAt(at.bx, at.by) }, cx); return; }
    if (e.click_count === 2 && (solid || found.type === "wire" || found.type === "bend")) { this.gesture = null; this.pick(found.id); this.name?.input.focus(); cx.notify(); return; }
    // A picked part takes the other picked ones along.
    const picks = this.picks(), roots = solid ? (picks.includes(found.id) ? picks : [found.id]) : null;
    this.gesture = { type: found?.type ?? "pan", id: found?.id ?? null, end: found?.end ?? null, node: this.node(found?.id), at, view, moved: false, to: at, roots,
      wire: found?.type === "bend" ? wires(this.board).find((w) => w.link.id === found.id) : null, ids: roots && new Set(roots.flatMap((id) => [id, ...within(this.board, id)])) };
    cx.notify();
  }

  // The other button picks what is under it, and its card says what can be done.
  downRight(e, cx) {
    if (!this.board || this.gesture) return;
    this.keys.focus();
    this.commitName();
    this.menu = null;
    const at = this.point(e), found = this.under(at);
    this.view = this.now();
    if (!this.picks().includes(found?.id)) this.pick(found && !(this.live && this.link(found.id)) ? found.id : null);
    if (!found && !this.live) this.offer("flow", { at: cellAt(at.bx, at.by) }, cx);
    cx.notify();
  }

  drag(e, cx) {
    const g = this.gesture;
    if (!g) return;
    // Let go outside the window: nothing happened.
    if (e.pressed_button !== "left") { this.gesture = null; cx.notify(); return; }
    const to = this.point(e);
    if (!g.moved && Math.hypot(to.x - g.at.x, to.y - g.at.y) < SLOP) return;
    g.moved = true; g.to = to;
    if (g.type === "pan" || g.type === "wire") this.view = { ...g.view, x: g.view.x + to.x - g.at.x, y: g.view.y + to.y - g.at.y };
    cx.notify();
  }

  up(cx) {
    const g = this.gesture;
    if (!g) return;
    this.gesture = null;
    if (!g.moved) { if (g.type !== "frame") this.pick(g.id); cx.notify(); return; }
    const pulled = this.pulled(g), { bx, by } = pulled;
    if (g.type === "part" || g.type === "box") {
      this.place(core.moveAll(this.board, g.roots, ...this.step(g, pulled)), cx, g.roots.some((id) => isBox(this.node(id))));
      if (g.roots.length === 1) this.pick(g.id);
    } else if (g.type === "frame") {
      const ids = this.picks();
      this.pickAll([...new Set([...ids, ...inside(this.board, [g.at.bx, g.at.by], [bx, by])])]);
    } else if (g.type === "grip") {
      const n = this.node(g.id);
      if (n) this.place(sized(this.board, ...this.grown(g, n, pulled)), cx, true);
    } else if (["bend", "end"].includes(g.type)) {
      this.edit(this.tried(g, pulled), cx);
    } else if (g.type === "port") {
      const to = dropAt(this.board, bx, by);
      // Onto nothing: a new part there, with this wire to it.
      if (!to) { this.pick(g.id); this.offer("flow", { from: g.id, at: cellAt(bx, by) }, cx); return; }
      const made = addLink(this.board, g.id, to);
      if (made) { this.edit(made.board, cx); this.pick(made.id); }
      else if (this.board.links.length >= LIMITS.links) this.trouble = `A diagram holds ${LIMITS.links} wires at most.`;
    }
    cx.notify();
  }

  over(e, cx) {
    if (this.gesture || !this.board) return;
    const at = this.point(e), found = hit(this.board, at.bx, at.by, { showPort: this.handles(), scale: this.now().s, drawn: [] });
    const id = found?.id ?? null;
    this.pointer = cellAt(at.bx, at.by);
    if (id !== this.hovered) { this.hovered = id; cx.notify(); }
  }

  scroll(e, cx) {
    if (!this.board) return;
    const z = this.zoomed(), at = this.point(e), view = this.now();
    this.view = e.modifiers?.platform || e.modifiers?.control
      ? zoomAt(view, Math.exp((e.delta.y / z) * 0.004), at.x, at.y)
      : { ...view, x: view.x + e.delta.x / z, y: view.y + e.delta.y / z };
    this.regrip();
    cx.notify();
  }

  pinch(e, cx) {
    if (!this.board) return;
    const at = this.point(e);
    this.view = zoomAt(this.now(), Math.max(0.2, 1 + e.delta), at.x, at.y);
    this.regrip();
    cx.notify();
  }

  // The picked nodes one cell along, or a quarter. A box that would cut across another there goes on until it
  // doesn't, so the arrows take it in and out of a larger one.
  walk([x, y], fine, cx) {
    const ids = this.picks(), box = ids.some((id) => isBox(this.node(id))), by = fine && !box ? 1 : FINE;
    let made = core.moveAll(this.board, ids, x * by, y * by);
    const first = made;
    for (let n = 2; first.error === "partial-overlap" && made.error && n <= LIMITS.span * 2; n++) made = core.moveAll(this.board, ids, x * by * n, y * by * n);
    this.place(made.board ? made : first, cx, box);
  }

  // What Tidy acts on: several picked parts, or a picked box that holds some; null is the whole board.
  untidy() {
    const ids = this.picks();
    return ids.length > 1 || (ids.length && within(this.board, ids[0]).length) ? ids : null;
  }

  tidyUp(cx) {
    this.commitName();
    const ids = this.untidy(), { width, height } = this.stage(), made = tidied(this.board, ids, width, height);
    const say = (text) => { this.said = { text, error: false, refused: true }; cx.notify(); };
    if (made.error === "apart") return say("No two of these sit together in one box, so there is nothing to tidy.");
    if (made.error) return say(ids ? "There is no room here to tidy these, so nothing changed." : "This diagram can't be tidied, so nothing changed.");
    if (made.board === this.board) return say("Already tidy.");
    this.edit(made.board, cx);
    if (!ids) this.view = null; // a new picture of the whole board, so all of it shows
  }

  key(e, cx) {
    if (!this.board) return;
    const fine = e.keystroke.startsWith("shift-") && !this.live, step = { left: [-1, 0], right: [1, 0], up: [0, -1], down: [0, 1] }[fine ? e.keystroke.slice(6) : e.keystroke], picked = this.node(this.sel), { width, height } = this.stage();
    const show = (id) => { this.view = reveal(this.now(), this.node(id), width, height); this.regrip(); };
    if (this.live && !["escape", "tab", "shift-tab", "left", "right", "up", "down"].includes(e.keystroke)) return;
    if (e.keystroke === "cmd-z" || e.keystroke === "ctrl-z") this.undo(cx);
    else if (e.keystroke === "cmd-shift-z" || e.keystroke === "ctrl-shift-z") this.undo(cx, true);
    else if (e.keystroke === "escape") { if (this.gesture) this.gesture = null; else if (this.menu) this.menu = null; else this.pick(null); }
    else if (e.keystroke === "backspace" || e.keystroke === "delete") this.removePicked(cx);
    else if (e.keystroke === "t") { if (!this.gesture) this.tidyUp(cx); } // what is held would jump
    else if (e.keystroke === "enter" && this.name && this.name.kind !== "board") this.name.input.focus();
    else if (step && picked && !this.live) { this.walk(step, fine, cx); show(picked.id); }
    else if (/^(cmd|ctrl)-[acdvx]$/.test(e.keystroke)) {
      const does = e.keystroke.at(-1);
      if (does === "a") this.pickAll(this.board.nodes.filter((n) => placeOf(n)).map((n) => n.id));
      else if (does === "v") this.paste(cx.read_from_clipboard() ?? "", this.pointer, cx);
      else if (!picked) return; // nothing of ours to copy
      else if (does === "d") this.duplicate(cx);
      else if (does === "x") this.cut(cx);
      else this.copy(cx);
    }
    else if (step) { const view = this.now(); this.view = { ...view, x: view.x - step[0] * 60, y: view.y - step[1] * 60 }; this.regrip(); }
    else if (e.keystroke === "tab" || e.keystroke === "shift-tab") {
      const order = this.board.nodes.filter((n) => placeOf(n)).sort((a, b) => a.y - b.y || a.x - b.x);
      if (!order.length) return;
      const back = e.keystroke === "shift-tab", i = order.findIndex((n) => n.id === this.sel);
      const to = order.at(i < 0 ? (back ? -1 : 0) : (i + (back ? -1 : 1)) % order.length);
      this.pick(to.id);
      show(to.id);
    } else return;
    cx.stop_propagation();
    cx.notify();
  }

  // ---- drawing ----

  openBoards(cx) {
    this.commitName();
    this.pick(null);
    this.menu = "boards";
    if (this.board) { this.nameField("board", null, tidy(this.board.board.title, LIMITS.title) || this.open.file, LIMITS.title); this.name.input.focus(); }
    cx.notify();
  }

  toggleBoards(cx) {
    if (this.menu === "boards") { this.commitName(); this.name = null; this.menu = null; cx.notify(); return; }
    this.openBoards(cx);
    cx.spawn((cx) => this.relist(cx));
  }

  field(t, input, id) {
    return div().id(id).on_key_down((e, cx) => {
      if (e.keystroke !== "escape") return;
      cx.stop_propagation();
      if (this.name?.input === input) input.set_value(this.name.was);
      this.menu = null;
      this.keys.focus();
      cx.notify();
    }).child(Input.new(input).w_full().h(32).px(8).rounded(RADIUS.control).border(1).border_color(t.input ?? t.border).focus((s) => s.border_color(t.ring ?? t.accent)).bg(t.background).text_size(TEXT.body).text_color(t.foreground));
  }

  // The one thing to say over the board, the most pressing first.
  note() {
    const open = this.open;
    if (open?.clash != null) return { text: "This diagram changed on disk while you edited it.", error: true, actions: [{ id: "mine", label: "Keep mine", onClick: () => open.keepMine() }, { id: "theirs", label: "Use the new one", onClick: () => { const done = open.useTheirs(); this.unkeep(); return done; } }] };
    if (open?.failed) return { text: `Not saved: ${open.failed}`, error: true, actions: [{ id: "again", label: "Try again", onClick: () => open.save() }, ...(open.disk ? [{ id: "saved", label: "Use the saved one", onClick: () => { const done = open.useTheirs(); this.unkeep(); return done; } }] : [])] };
    if (open?.board && open.problem) return { text: `Showing the last good copy: ${open.problem}.`, error: true, actions: [] };
    if (this.trouble) return { text: this.trouble, error: true, actions: [{ id: "ok", label: "OK", onClick: (cx) => { this.trouble = null; cx.notify(); } }] };
    if (this.said) return { ...this.said, actions: [{ id: "ok", label: "OK", onClick: (cx) => { this.said = null; cx.notify(); } }] };
    const lost = this.board ? unplaced(this.board) : 0;
    return lost ? { text: `${lost} ${lost === 1 ? "part has" : "parts have"} no place on the diagram and can't be shown.`, error: false, actions: [] } : null;
  }

  card(t, roomy, hue, crew) {
    if (this.live) return this.liveCard(t, roomy, crew);
    const node = this.node(this.sel), link = node ? null : this.link(this.sel), ids = this.picks();
    const draw = (change, cx) => { this.commitName(); this.edit(setLink(this.board, link.id, change), cx); };
    const act = { remove: (cx) => this.removePicked(cx), copy: (cx) => this.duplicate(cx), arrange: (how, cx) => this.place(core.arrange(this.board, ids, how), cx, ids.some((id) => isBox(this.node(id)))),
      state: (state, cx) => { this.commitName(); this.edit(ids.reduce((board, id) => setNode(board, id, { state }), this.board), cx); }, verb: (verb, cx) => draw({ verb }, cx),
      // The usual way isn't written down; a line that is already the wire's own goes back to it.
      line: (line, cx) => draw({ line: line === link.line || line === lineOf({ verb: link.verb }) ? undefined : line }, cx), ends: (ends, cx) => draw({ ends: ends === "end" ? undefined : ends }, cx),
      route: (route, cx) => draw({ route: route === "curved" ? undefined : route }, cx), unbend: (cx) => draw({ bend: undefined }, cx),
      flip: (cx) => { if (!this.board.links.some((l) => l.from === link.to && l.to === link.from)) draw({ from: link.to, to: link.from }, cx); },
      next: (cx) => this.offer("flow", { from: node.id }, cx), change: (cx) => this.offer(partOf(node.kind, this.extra).family, { change: node.id }, cx),
      box: (cx) => { this.commitName(); this.place(isBox(node) ? sized(this.board, node.id, 1, 1) : boxed(this.board, node.id), cx, true); } };
    if (ids.length > 1) return manyCard(t, { board: this.board, nodes: ids.map((id) => this.node(id)), roomy, act });
    if (node && this.name?.id === node.id) return partCard(t, { board: this.board, node, isBox: isBox(node), roomy, extra: this.extra, input: this.field(t, this.name.input, "studio-name"), act });
    if (link && this.name?.id === link.id) return wireCard(t, { link, roomy, input: this.field(t, this.name.input, "studio-words"), act });
    const hint = this.hint(this.sel) ?? this.hints[0];
    return hint ? hintCard(t, { hint, more: this.hints.length - 1, color: hintColor(t, hue), roomy, extra: this.extra, act: { keep: (cx) => this.answer(hint, true, cx), drop: (cx) => this.answer(hint, false, cx) } }) : null;
  }

  // The picked part's card while live, else the one that waits for you.
  liveCard(t, roomy, crew) {
    const id = this.node(this.sel) ? this.sel : [...crew].find(([, list]) => list[0].state === "waiting")?.[0], node = this.node(id);
    if (!node) return null;
    const here = crew.get(id) ?? [], open = this.open;
    return liveCard(t, { node, here, ways: ways(this.board, id), others: others(this.near(), here, focused()?.space), starting: this.starting?.file === open.file && this.starting.id === id, roomy, extra: this.extra, hueOf: this.hueOf(t),
      act: { open: (who) => run("pane.focus", { terminal: who.terminal }), leave: (who, cx) => this.bring(who, null, cx), bring: (who, cx) => this.bring(who, id, cx),
        go: (who, way, cx) => this.bring(who, way.id, cx, (cx) => { if (this.open === open && this.node(id) && this.node(way.id)) { this.edit(moved(this.board, id, way), cx); if (this.live && (this.sel === id || !this.sel)) this.sel = way.id; } }) } });
  }

  // The head's button: it names the part Claude would start on, and picks it. A start on another board leaves it
  // pressable: the press then says what is still under way.
  startButton(crew, narrow) {
    const named = (id) => { const n = this.node(id); return `“${tidy(n?.label, narrow ? 10 : 20) || partOf(n?.kind, this.extra).label}”`; };
    if (this.starting?.file === this.open.file) return { label: `Starting${narrow ? "" : ` on ${named(this.starting.id)}`}…`, busy: true };
    const node = startsOn(this.board, this.sel, crew);
    return node && { label: `Start ${narrow ? "" : "Claude "}on ${named(node.id)}`, busy: false, onClick: (cx) => { this.sel = node.id; this.start(node.id, cx); } };
  }

  hueOf(t) { const colors = shared("space.colors"); return (space) => spaceHue(t, space, colors) ?? look(t)?.hues[0] ?? t.accent; }

  empty(t) {
    if (this.reading) return quiet(div, t, { id: "studio-reading", title: "Reading your diagrams…" });
    const make = { label: "New diagram", onClick: (cx) => this.create(cx) };
    if (this.trouble) return quiet(div, t, { id: "studio-trouble", error: true, title: this.trouble, action: make });
    if (this.open?.problem) return quiet(div, t, { id: "studio-problem", error: true, title: "This diagram can't open", hint: `${this.open.file}.json: ${this.open.problem}.`, action: make });
    return quiet(div, t, { id: "studio-first", title: "Draw how the work goes", hint: "A diagram is parts and the wires between them. Each one is a file that Claude can read too.", action: make });
  }

  render(_cx) {
    const t = theme(), z = this.zoomed(), board = this.board, { width, height } = this.stage();
    const roomy = reaches(width, WIDTH.medium, this.roomy);
    if (this.size) this.roomy = roomy; // a guess before the first layout is no answer to hold to
    const place = focused()?.space, hue = spaceHue(t, place, shared("space.colors")) ?? look(t)?.hues[0] ?? t.accent;
    const g = this.gesture, view = this.now(), agent = board && this.beside(), crew = board && this.live ? this.crew() : null;
    const root = v_flex().id("astrolabe-studio").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body);
    const title = board ? tidy(board.board.title, LIMITS.title) || this.open.file : this.open?.file ?? "Diagram";
    root.child(head(t, { title, open: this.menu === "boards", undo: !this.live && (this.open?.past.length ?? 0) > 0, tidy: board && !this.live && board.nodes.length > 1 ? (this.untidy() ? "Tidy these" : "Tidy up") : null, fit: board ? this.view !== null : null,
      start: crew && this.startButton(crew, !roomy),
      send: board && agent ? { label: this.sending ? "Sending…" : this.live && !roomy ? "Send" : `Send to ${agent.brand}`, busy: this.sending, onClick: (cx) => this.send(cx) } : null,
      live: this.live, narrow: !roomy, onLive: (on, cx) => this.setLive(on, cx), onBoards: (cx) => this.toggleBoards(cx), onUndo: (cx) => this.undo(cx), onTidy: (cx) => this.tidyUp(cx), onFit: (cx) => { this.view = null; cx.notify(); } }));
    const stage = div().id("studio-stage").relative().flex_1().min_h(0).w_full().overflow_hidden()
      .on_size_change((size, cx) => { this.size = { width: size.width / z, height: size.height / z }; cx.notify(); });
    if (!board) {
      return root.child(stage.flex().flex_col().child(this.empty(t))
        .when(this.menu === "boards", (el) => el.child(this.list(t, height))));
    }
    const pulled = g?.moved ? this.pulled(g) : null, by = pulled && g.ids ? this.step(g, pulled) : null;
    // What is held draws where it will land.
    const shift = by && { ids: g.ids, dx: by[0] * STEP.x, dy: by[1] * STEP.y }, shown = pulled ? this.tried(g, pulled) : board;
    const drawn = wires(shown, shift, board), lines = by ? this.lines(g, shift) : {};
    const surface = div().id("studio-board").absolute().top(0).left(0).size_full().track_focus(this.keys)
      .on_key_down((e, cx) => this.key(e, cx)).on_mouse_down("left", (e, cx) => this.down(e, cx)).on_mouse_down("right", (e, cx) => this.downRight(e, cx)).on_mouse_move((e, cx) => this.over(e, cx))
      .on_window_mouse_move((e, cx) => this.drag(e, cx)).on_window_mouse_up("left", (_e, cx) => this.up(cx))
      .on_scroll_wheel((e, cx) => this.scroll(e, cx)).on_pinch((e, cx) => this.pinch(e, cx))
      .children(boardLook(t, { board: shown, view, drawn, shift, width, height, sel: this.sel, picks: new Set(this.picks()), hovered: this.hovered, extra: this.extra, hue, hints: this.live ? [] : this.hints, live: crew, hueOf: this.hueOf(t),
        handles: g?.moved ? new Set() : this.handles(),
        lines, frame: pulled && g.type === "frame" ? [[g.at.bx * view.s + view.x, g.at.by * view.s + view.y], [g.to.x, g.to.y]] : null, pull: pulled && this.pulling(g, view) }));
    const picking = this.menu && this.menu !== "boards", note = this.note(), card = this.menu || g?.moved ? null : this.card(t, roomy, hue, crew);
    return root.child(stage.child(surface)
      .when(board.nodes.length === 0 && !this.menu && !this.live, (el) => el.child(div().absolute().top(0).left(0).size_full().flex().flex_col().items_center().justify_center().pb(48).text_color(t.dim).child("Pick a part below, or double-click where it should go.")))
      .children(card ? [card] : [])
      .children(picking ? [picker(t, { width, height, input: this.field(t, this.find, "studio-find"), parts: this.choices(), onPart: (p, cx) => this.add(p, cx) })] : [])
      .children(this.live ? [] : [tray(t, { roomy, open: picking ? this.menu.family : null, families: new Set(["construct", "work", "needs", "flow", ...this.extra.map((p) => p.family)]),
        onFamily: (id, cx) => { if (picking && this.menu.family === id) { this.menu = null; cx.notify(); } else this.offer(id, picking ? { from: this.menu.from, at: this.menu.at, change: this.menu.change } : { from: this.node(this.sel) ? this.sel : null }, cx); } })])
      .children(note ? [noteBar(t, note, card && roomy ? width - 288 : 440)] : [])
      .when(this.menu === "boards", (el) => el.child(this.list(t, height))));
  }

  // The loose wire of a drag: from a part's knob, or a wire's end from the part its other end is on.
  pulling(g, view) {
    const link = g.type === "end" ? this.link(g.id) : null, p = g.type === "port" ? placeOf(this.node(g.id)) : link && placeOf(this.node(g.end === "from" ? link.to : link.from));
    if (!p) return null;
    const [x, y] = link ? knobsOf(wires(this.board).find((w) => w.link.id === link.id))[g.end === "from" ? "to" : "from"] : p.box ? [p.x + p.w, p.y + p.h / 2] : [p.x + PART.ring, p.y];
    return { from: [x * view.s + view.x, y * view.s + view.y], to: [g.to.x, g.to.y] };
  }

  // Where a held part lines up with one that stays, so it can be seen while it is held.
  lines(g, shift) {
    const p = placeOf(g.node, shift), out = {};
    if (!p || p.box) return out;
    for (const n of this.board.nodes) {
      const o = isBox(n) || g.ids.has(n.id) ? null : placeOf(n);
      if (o && Math.abs(o.x - p.x) < 0.5) out.x = p.x;
      if (o && Math.abs(o.y - p.y) < 0.5) out.y = p.y;
    }
    return out;
  }

  list(t, height) {
    return boardList(t, { boards: this.boards, file: this.board ? this.open.file : null, archived: this.board?.board.archived === true, height,
      input: this.board && this.name?.kind === "board" ? this.field(t, this.name.input, "studio-board-name") : div(),
      act: { open: (file, cx) => cx.spawn((cx) => this.show(file, cx)), create: (cx) => this.create(cx),
        archive: (cx) => { this.commitName(); this.edit(setBoard(this.board, { archived: !this.board.board.archived }), cx); cx.spawn(async (cx) => { await this.open.saving; await this.relist(cx); }); } } });
  }
}
