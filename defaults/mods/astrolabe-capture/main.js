// FORK(astrolabe-capture): the Capture box (Linear CAM-2387, design screen 5). One key
// (`mod.open:astrolabe-capture`, also in the palette) opens a box over the work. The person
// types one thought, picks where it goes (Inbox by default), and Enter files it; Esc cancels.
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
import { agents, appHome, checking, closeOverlay, exec, focused, home, notify, panes, props, readTextFile, run, setShared, shared, theme, window, writeTextFile } from "herdr";
import { APPEND, DESTINATIONS, HANDOFF_KEY, NEW, agentLabel, clip, entryOf, expandHome, noteOf, settingsOf, targetOf, thoughtCheck, thoughtOf, withoutEnter } from "./capture.js";
import { TEXT, RADIUS, rise, riseSoon, lift, sink, brighten, dimMore } from "./tokens.js";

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
    const f = focused();
    // Where the person was: the pane to give the keyboard back to, and its agent if any.
    this.pane = f?.pane ?? null;
    this.terminal = f?.terminal ?? null;
    this.dest = "inbox";
    this.problem = null;
    this.busy = false;
    this.done = false;
    this.opened = Date.now();
    this.lastEnter = 0;
    this.enterUp = true;
    this.input = TextareaState.new({ placeholder: "", rows: 3 });
    this.input.set_soft_wrap(true);
    this.input.on("change", (_e, cx) => { if (this.problem) { this.problem = null; cx.notify(); } });
    this.input.on("submit", (e, cx) => {
      // Enter files; Shift+Enter and Cmd+Enter keep the line break the textarea just put in.
      if (e?.shift || e?.secondary) return;
      this.lastEnter = Date.now();
      this.enterUp = false;
      const at = this.input.selected_range()?.start ?? 0;
      this.input.set_value(withoutEnter(this.input.value(), at));
      if (Date.now() - this.opened < ENTER_GUARD_MS) return;
      this.file(cx);
    });
    if (checking()) return;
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
    this.done = true;
    closeOverlay(props()?.overlay);
    if (this.pane) run("pane.focus", { pane: this.pane });
  }

  async close() {
    // Esc or a click beside the box closed it: the pane still gets the keyboard back.
    if (!this.done && this.pane) run("pane.focus", { pane: this.pane });
    this.done = true;
    this.input?.release();
  }

  // Files the thought where `dest` says, then leaves; a refusal keeps the box open and says why.
  file(cx) {
    if (this.busy || this.done) return;
    const thought = thoughtOf(this.input.value());
    if (!thought) return;
    this.busy = true;
    cx.notify();
    cx.spawn(async (cx) => {
      try {
        const said = await this.send(thought);
        for (let wait; !this.done && (wait = this.lastEnter + (this.enterUp ? ENTER_QUIET_MS : ENTER_QUIET_NO_KEY_UP_MS) - Date.now()) > 0; ) await cx.sleep(Math.min(wait, 50));
        this.leave();
        notify({ title: "Capture", body: said });
      } catch (e) {
        this.problem = clip(String(e?.message ?? e), 300) || "Can't file that.";
      } finally {
        this.busy = false;
        cx.notify();
      }
    });
  }

  // Writes or hands over one thought. → what happened, for a toast. Throws why it can't.
  async send(thought) {
    const a = this.agent();
    const from = a ? agentLabel(a) : "";
    const at = Date.now();
    if (this.dest === "agent") {
      const target = this.target();
      if (!target) throw new Error(`${this.handWhy()} Pick another place, or Esc.`);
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
      await this.newFile(folder, name, text, app);
      return `Saved a note in ${clip(set.notes, 200)}.`;
    }
    const path = expandHome(this.dest === "task" ? set.tasks : set.inbox, homeDir);
    await this.append(path, entryOf(this.dest, thought, from, at), app);
    return `Filed to ${this.dest === "task" ? "tasks" : "the inbox"}: ${clip(path, 200)}.`;
  }

  async append(path, text, app) {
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
          throw new Error(`Can't write ${clip(path, 200)}: ${/changed/i.test(why) ? "it kept changing. Try again." : clip(why, 160)}`);
        }
      }
    }
    if (window()?.platform === "windows") throw new Error(`Filing outside ${clip(app, 200)} needs /bin/sh, so it is off on Windows. Point capture.json inside it.`);
    const r = await exec("/bin/sh", ["-c", APPEND, "sh", text, path], { timeout: 10000 });
    if (r.code !== 0) throw new Error(`Can't write ${clip(path, 200)}: ${clip(r.stderr, 160) || `exit ${r.code}`}`);
  }

  // A new note; a name already taken gets " 2", " 3"… before ".md". Never replaces a file.
  async newFile(folder, name, text, app) {
    const named = (i) => (i === 1 ? name : name.replace(/\.md$/, ` ${i}.md`));
    if (!inside(folder, app) && window()?.platform === "windows") throw new Error(`Saving outside ${clip(app, 200)} needs /bin/sh, so it is off on Windows. Point capture.json inside it.`);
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
        const r = await exec("/bin/sh", ["-c", NEW, "sh", text, named(i), folder], { timeout: 10000 });
        if (r.code === 0) return;
        why = r.stderr || `exit ${r.code}`;
        if (!/exist|overwrite/i.test(why)) break;
      }
    }
    throw new Error(`Can't save ${clip(name, 80)} in ${clip(folder, 200)}: ${clip(why, 160)}`);
  }

  render(_props, cx) {
    const t = theme();
    const a = this.agent();
    const from = a ? agentLabel(a) : "";
    const key = (k) => div().font_family(MONO).text_size(TEXT.mono).px(8).py(1).border_1().border_color(t.border).rounded(RADIUS.control).child(k);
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
              cx.notify();
            }),
        )
        .child(d.label);
    };
    const button = (id, label, k, primary, onClick) =>
      h_flex()
        .id(id)
        .h(36)
        .px(16)
        .gap(8)
        .items_center()
        .rounded(RADIUS.control)
        .border_1()
        .border_color(primary ? t.accent : t.border)
        .text_size(TEXT.body)
        .font_weight(500)
        .cursor_pointer()
        .when(primary, (el) => el.bg(t.accent).text_color(t.accent_foreground))
        .when(!primary, (el) => el.text_color(t.foreground).hover(lift(t)).active(sink))
        .on_click(onClick)
        .child(label)
        .child(key(k));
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
      .child(div().text_size(TEXT.meta).text_color(t.dim).child("Type or dictate."))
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
      .child(
        h_flex()
          .gap(12)
          .items_center()
          .child(div().flex_1())
          .child(button("capture-cancel", "Cancel", "Esc", false, () => this.leave()))
          .child(button("capture-file", this.busy ? "Filing…" : "File it", "Enter", true, (_e, cx) => this.file(cx))),
      );
    // The whole window (the dialog's own veil dims it), the box hanging HANG px below the top.
    return v_flex()
      .id("capture-veil")
      .size_full()
      .items_center()
      .pt(HANG)
      .on_mouse_down("left", () => this.leave())
      .on_key_up((e) => { if (e.key === "enter") this.enterUp = true; })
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
