// FORK(astrolabe-capture): the Capture box (Linear CAM-2387, design screen 5). One key
// (`mod.open:astrolabe-capture`, also in the palette) opens a box over the work. The person
// types one thought, picks where it goes (Inbox by default), and Enter files it; Esc closes
// the box, and what was typed is there the next time.
// Either way the box closes and the pane they were in gets the keyboard back.
//
// Where things go on this Mac: <app home>/astrolabe/capture.json (capture.js `settingsOf`),
// else inbox.md, tasks.md and notes/ beside it. Inside the app home the box writes with
// writeTextFile (compare-and-swap); outside it, through /bin/sh with the text and paths as
// positional parameters only. "Hand to an agent" starts a new agent through astrolabe-projects
// (its `capture` command): it never types into a running agent, whose Enter could answer a
// permission prompt, and no key may approve anything.

import { View, div } from "gpui-kit";
import { h_flex, v_flex, TextareaState, Textarea } from "gpui-base";
import { agents, appHome, checking, closeOverlay, focused, home, notify, panes, props, readTextFile, run, setShared, shared, theme, window, writeTextFile } from "herdr";
import { APPEND, DESTINATIONS, HANDOFF_KEY, NEW, agentLabel, clip, entryOf, expandHome, noteOf, settingsOf, targetOf, thoughtCheck, thoughtOf, withoutEnter } from "./capture.js";
import { action, commands, failure, plain, span } from "astrolabe/actions.js";
import { TEXT, RADIUS, rise, riseSoon, brighten, dimMore } from "astrolabe/tokens.js";

// What was typed when the box closed without filing it: { text, dest, at, maybe }. `maybe`: where it
// may already be, when a write never answered. Shared values are kept on disk, so a restart keeps it.
const DRAFT = "astrolabe.capture.draft";

const MONO = "JetBrains Mono";
// Where the box hangs below the window top: a layout offset, not spacing, so it sits off the SPACE grid.
const HANG = 150;
// Enter is ignored this long after the box opens, so a key still held from opening files nothing.
const ENTER_GUARD_MS = 250;
// After filing, the box stays until Enter is let go (and quiet a moment), so a held (repeating)
// or doubled Enter can't reach the pane that gets the keyboard back, where it could answer a
// prompt. If no key-up arrives, it waits for a quiet spell longer than any usual delay before
// a held key starts repeating (macOS allows up to about 1.8 s).
const ENTER_QUIET_MS = 150;
const ENTER_QUIET_NO_KEY_UP_MS = 2000;

export default class Capture extends View {
  init(_props, cx) {
    commands(cx); // Tab and ⌘. reach it from the start
    const f = focused();
    // Where the person was: the pane to give the keyboard back to, and its agent if any.
    this.pane = f?.pane ?? null;
    this.terminal = f?.terminal ?? null;
    this.dest = "inbox";
    this.problem = null;
    this.done = false; // the box is closing
    this.filed = null; // the thought last filed
    this.maybe = null; // { thought, where }: what a write in hand, or one that never answered, may have put there
    // A write can't be called back, so there is no Stop. Try again files what the box says now.
    this.files = action({ id: "capture-file", label: "File it", doing: "Filing", limit: 60000, stopped: "Nothing was filed.", failed: "Can't file that.",
      run: (go, thought) => this.send(go, thought), again: (cx) => this.file(cx) });
    this.opened = Date.now();
    this.lastEnter = 0;
    this.enterUp = true;
    this.input = TextareaState.new({ placeholder: "", rows: 3 });
    this.input.set_soft_wrap(true);
    this.input.on("change", (_e, cx) => {
      // Enter's own line break is no edit; it comes here before "submit".
      this.touched ||= thoughtOf(this.input.value()) !== thoughtOf(this.draft?.text);
      this.problem = null;
      if (this.files.state === "failed") this.files.drop();
      cx.notify();
    });
    this.input.on("submit", (e, cx) => {
      // Enter files; Shift+Enter and Cmd+Enter keep the line break the textarea just put in.
      if (e?.shift || e?.secondary) return;
      this.lastEnter = Date.now();
      this.enterUp = false;
      const at = this.input.selected_range()?.start ?? 0;
      const typed = this.input.value(), kept = withoutEnter(typed, at);
      this.input.set_value(kept);
      // Setting the text moves the cursor to the start.
      const back = at - (typed.length - kept.length);
      this.input.set_selected_range({ start: back, end: back });
      const quiet = Date.now() - this.opened;
      // A draft is there to file from the start, so an Enter still held from opening files nothing
      // until it is let go, or quiet for longer than a held key ever is.
      if (this.draft && !this.touched && quiet < ENTER_QUIET_NO_KEY_UP_MS) { this.opened = Date.now(); return; }
      if (quiet < ENTER_GUARD_MS) return;
      this.file(cx);
    });
    if (checking()) return;
    const draft = shared(DRAFT);
    if (typeof draft?.text === "string" && draft.text) {
      this.draft = draft;
      if (draft.maybe) this.maybe = { thought: thoughtOf(draft.text), where: draft.maybe };
      this.input.set_value(draft.text);
      this.input.set_selected_range({ start: draft.text.length, end: draft.text.length });
      // Not "agent": that starts one in the project the person is in now, maybe another than before.
      if (["task", "note"].includes(draft.dest)) this.dest = draft.dest;
    }
    this.input.focus();
    riseSoon(this, cx);
  }

  // The agent the person was in, read fresh: its status can change while the box is open.
  agent() {
    return this.terminal ? (agents() ?? []).find((a) => a.address === this.terminal) ?? null : null;
  }

  // Whether the person was in an agent on this computer (a remote one has a "/" in its address).
  local() {
    const a = this.agent();
    return Boolean(a && /^[A-Za-z0-9_-]{1,64}$/.test(a.address));
  }

  // The project "Hand to an agent" would start (capture.js `targetOf`), or null.
  target() {
    if (!this.local() || window()?.platform === "windows") return null;
    const cwd = (panes() ?? []).find((p) => p.terminal === this.terminal)?.cwd ?? null;
    return targetOf(shared("astrolabe.projects"), cwd, home());
  }

  // Why there is no project to hand the thought to.
  handWhy() {
    if (!this.local()) return "You weren't in an agent on this computer.";
    if (window()?.platform === "windows") return "Starting an agent from here needs /bin/sh to check folders, so it is off on Windows.";
    return "No project in projects.json holds the folder of the agent you were in.";
  }

  // Closes the box and gives the keyboard back to the pane the person was in.
  leave() {
    if (this.done) return;
    this.keep();
    this.done = true;
    closeOverlay(props()?.overlay);
    if (this.pane) run("pane.focus", { pane: this.pane });
  }

  async close() {
    // Esc or a click beside the box closed it: the pane still gets the keyboard back.
    if (!this.done && this.pane) run("pane.focus", { pane: this.pane });
    if (!this.done) this.keep();
    this.done = true;
    this.input?.release();
  }

  // Closed without filing: what was typed waits for the next time.
  keep() {
    if (!this.input) return;
    const text = this.input.value(), thought = thoughtOf(text), same = this.draft?.text === text;
    // What was typed after the press that filed it is a new thought.
    if (!thought || thought === this.filed) return setShared(DRAFT, null);
    const maybe = this.maybe?.thought === thought ? this.maybe.where : null;
    setShared(DRAFT, { text, dest: this.dest, at: same ? this.draft.at : Date.now(), maybe });
  }

  // Throws the kept draft away and starts with an empty box.
  fresh(cx) {
    this.draft = null;
    setShared(DRAFT, null);
    this.input.set_value("");
    this.input.focus();
    cx.notify();
  }

  // What the box says over the text: a hint, or where the text in it comes from.
  hint(t) {
    const line = (words) => div().text_size(TEXT.meta).text_color(t.dim).child(words);
    if (!this.draft) return line("Type or dictate.");
    const ago = Date.now() - this.draft.at;
    return h_flex().id("capture-draft").h(28).gap(8).items_center()
      .child(line(`Your draft from ${ago < 60_000 ? "a moment" : span(ago)} ago.${!this.files.busy() && this.maybe?.thought === thoughtOf(this.input.value()) ? ` It may already be in ${clip(this.maybe.where, 80)}.` : ""}`))
      .child(plain(t, "capture-fresh", "Start over", (_e, cx) => this.fresh(cx), true));
  }

  // Files the thought where `dest` says, then leaves; a refusal keeps the box open and says why.
  file(cx) {
    if (this.files.busy() || this.done) return;
    const thought = thoughtOf(this.input.value());
    if (!thought) return;
    if (this.dest === "agent" && !this.target()) {
      this.problem = `${this.handWhy()} Pick another place.`;
      cx.notify();
      return;
    }
    this.files.start(cx, thought);
  }

  // Writes or hands over one thought, then leaves with a toast that says what happened.
  async send(go, thought) {
    go.commit();
    const said = await this.put(go, thought);
    this.filed = thought;
    this.maybe = null;
    // A box closed meanwhile takes back only this thought, not one typed since.
    if (!this.done) this.keep();
    else if (thoughtOf(shared(DRAFT)?.text) === thought) setShared(DRAFT, null);
    for (let wait; !this.done && (wait = this.lastEnter + (this.enterUp ? ENTER_QUIET_MS : ENTER_QUIET_NO_KEY_UP_MS) - Date.now()) > 0; ) await go.cx.sleep(Math.min(wait, 50));
    this.leave();
    notify({ title: "Capture", body: said });
  }

  // → what happened, for the toast. Throws why it can't.
  async put(go, thought) {
    const a = this.agent();
    const from = a ? agentLabel(a) : "";
    const at = Date.now();
    if (this.dest === "agent") {
      const target = this.target();
      if (!target) throw failure(this.handWhy());
      setShared(HANDOFF_KEY, { terminal: this.terminal, thought, at });
      run(`astrolabe-projects.capture:${this.terminal}:${target.grant}:${thoughtCheck(thought)}:${target.name}:${target.harness}:${target.mode ?? "-"}:${target.model ?? "-"}`, {});
      return `Asked for ${target.words}. A note here says if it can't start.`;
    }
    const app = appHome().replace(/[\\/]+$/, "");
    const homeDir = home();
    const set = settingsOf(await readTextFile(`${app}/astrolabe/capture.json`).catch(() => null), app);
    if (set.problem) notify({ title: "Capture", body: set.problem, level: "warning" });
    if (this.dest === "note") {
      const { name, text } = noteOf(thought, from, at);
      const folder = expandHome(set.notes, homeDir);
      await this.write(thought, set.notes, () => this.newFile(go, folder, name, text, app));
      return `Saved a note in ${clip(set.notes, 200)}.`;
    }
    const path = expandHome(this.dest === "task" ? set.tasks : set.inbox, homeDir);
    await this.write(thought, path, () => this.append(go, path, entryOf(this.dest, thought, from, at), app));
    return `Filed to ${this.dest === "task" ? "tasks" : "the inbox"}: ${clip(path, 200)}.`;
  }

  // Runs one write, remembering where the thought may be until it is known that it isn't.
  async write(thought, where, work) {
    const before = this.maybe;
    this.maybe = { thought, where };
    try { await work(); } catch (e) { if (!e?.unsure) this.maybe = before; throw e; }
  }

  async append(go, path, text, app) {
    if (inside(path, app)) {
      // writeTextFile makes missing folders; any other refusal (too big, not a regular file) stands.
      for (let attempt = 0; ; attempt++) {
        const now = await readTextFile(path).catch(() => null);
        const before = now == null || now === "" || now.endsWith("\n") ? now ?? "" : `${now}\n`;
        try {
          await writeTextFile(path, before + text, now);
          return;
        } catch (e) {
          const why = String(e?.message ?? e);
          if (attempt === 0 && /changed/i.test(why)) continue;
          throw failure(`Can't write ${clip(path, 200)}${/changed/i.test(why) ? ": it kept changing" : ""}.`, why);
        }
      }
    }
    if (window()?.platform === "windows") throw failure(`Filing outside ${clip(app, 200)} needs /bin/sh, so it is off on Windows. Point capture.json inside it.`);
    const r = await this.shell(go, path, [APPEND, "sh", text, path]);
    if (r.code !== 0) throw failure(`Can't write ${clip(path, 200)}.`, r.stderr.trim() || `exit ${r.code}`);
  }

  // One short script. One that never answered may have written: it says to look before trying again.
  async shell(go, where, args) {
    try { return await go.exec("/bin/sh", ["-c", ...args], { timeout: 10000 }); }
    catch (e) { throw Object.assign(failure(`Couldn't tell if it was filed. Look in ${clip(where, 200)} before you try again.`, String(e?.message ?? e)), { unsure: true }); }
  }

  // A new note; a name already taken gets " 2", " 3"… before ".md". Never replaces a file.
  async newFile(go, folder, name, text, app) {
    const named = (i) => (i === 1 ? name : name.replace(/\.md$/, ` ${i}.md`));
    if (!inside(folder, app) && window()?.platform === "windows") throw failure(`Saving outside ${clip(app, 200)} needs /bin/sh, so it is off on Windows. Point capture.json inside it.`);
    let why = "";
    for (let i = 1; i <= 5; i++) {
      if (inside(folder, app)) {
        try {
          await writeTextFile(`${folder}/${named(i)}`, text, null);
          return;
        } catch (e) {
          why = String(e?.message ?? e);
          if (!/exist|changed/i.test(why)) break;
        }
      } else {
        const r = await this.shell(go, folder, [NEW, "sh", text, named(i), folder]);
        if (r.code === 0) return;
        why = r.stderr || `exit ${r.code}`;
        if (!/exist|overwrite/i.test(why)) break;
      }
    }
    throw failure(`Can't save ${clip(name, 80)} in ${clip(folder, 200)}.`, why);
  }

  render(_props, cx) {
    const t = theme();
    const a = this.agent();
    const from = a ? agentLabel(a) : "";
    const hand = this.target();
    const chip = (d) => {
      const on = this.dest === d.id;
      const off = d.id === "agent" && !hand;
      return div()
        .id(`capture-dest-${d.id}`)
        // A tab, not a pill: the chosen one is underlined in the text color.
        .pb(4)
        .border_b(2)
        .text_size(TEXT.meta)
        .border_color(on ? t.foreground : "#00000000")
        .text_color(off ? t.dim : on ? t.foreground : t.muted)
        .when(off, (el) => el.tooltip(this.handWhy()))
        .when(d.id === "agent" && !off, (el) => el.tooltip(`Starts ${hand.words}, with this thought as its first message.`))
        .when(!off, (el) =>
          el
            .cursor_pointer()
            .hover(brighten(t)).active(dimMore)
            .on_click((_e, cx) => {
              this.dest = d.id;
              this.problem = null;
              if (this.files.state === "failed") this.files.drop();
              cx.notify();
            }),
        )
        .child(d.label);
    };
    // The key that does the same, beside the button's word.
    const keyed = (label, k) => h_flex().gap(8).items_center().child(label).child(div().font_family(MONO).opacity(0.7).child(k));
    const inset = { ...t, raised: t.background }; // the box is as light as a button
    const failed = this.files.line(inset);
    const box = v_flex()
      .id("capture")
      .w(620)
      .p(16)
      .gap(16)
      .rounded(RADIUS.card)
      .bg(t.popover)
      .border_1()
      .border_color(t.border)
      .shadow_md()
      // A click inside the box is not a click beside it.
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
      .child(
        h_flex()
          .gap(12)
          .items_center()
          .child(div().text_size(TEXT.title).font_weight(600).text_color(t.foreground).child("Capture"))
          .child(div().flex_1())
          .when(Boolean(from), (el) => el.child(div().id("capture-from").text_size(TEXT.meta).text_color(t.dim).truncate().child(`You were in: ${from}`))),
      )
      .child(this.hint(t))
      .child(Textarea.new(this.input).w_full().p(12).rounded(RADIUS.card).border_1().border_color(t.border).bg(t.background).text_color(t.foreground).text_size(TEXT.body))
      .child(
        h_flex()
          .id("capture-dests")
          .gap(8)
          .items_center()
          .child(div().mr(4).text_size(TEXT.meta).text_color(t.dim).child("Goes to"))
          .children(DESTINATIONS.map(chip)),
      )
      .when(this.dest === "agent" && Boolean(hand), (el) => el.child(div().id("capture-hand-target").text_size(TEXT.meta).text_color(t.muted).child(`Enter starts ${hand.words}, with this thought as its first message.`)))
      .when(Boolean(this.problem), (el) => el.child(div().id("capture-problem").text_size(TEXT.meta).text_color(t.blocked).child(this.problem)))
      .when(failed !== null, (el) => el.child(failed))
      .child(
        h_flex()
          .gap(12)
          .items_center()
          .child(div().flex_1())
          .child(plain(t, "capture-cancel", keyed("Cancel", "Esc"), () => this.leave(), true))
          // After a failure its Try again is the button.
          .when(failed === null, (el) => el.child(this.files.button(t, { primary: true, label: keyed("File it", "Enter"), off: !thoughtOf(this.input.value()), press: (cx) => this.file(cx) }))),
      );
    // The whole window (the dialog's own veil dims it), the box hanging HANG px below the top.
    return v_flex()
      .id("capture-veil")
      .size_full()
      .items_center()
      .pt(HANG)
      .on_mouse_down("left", () => this.leave())
      .on_key_up((e) => { if (e.key === "enter") this.enterUp = this.touched = true; })
      .on_key_down((e, cx) => {
        if (e.key === "escape") {
          cx.stop_propagation();
          this.leave();
        }
      })
      .child(rise(box, this.risen));
  }
}

// Whether `path` is inside the app home (where writeTextFile may write).
function inside(path, app) {
  return typeof path === "string" && path.startsWith(`${app}/`) && !path.split("/").includes("..");
}
