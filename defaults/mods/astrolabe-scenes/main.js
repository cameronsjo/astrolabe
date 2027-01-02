// FORK(scenes): the pictures of a project's scenes (docs/fork/scenes.md). The window does the
// switching (`scene.*`, src/window/fork_scenes.rs); this shows what happened and what to press.
//
// Two kinds of copy:
// - the background copy (src/window/fork_mods.rs) takes the commands. The window sends `shown`
//   after a scene was put on screen and `changed` when a pane was closed or added since; the
//   palette sends `open`, `name` and `remove`;
// - the strip (props { part }): a small window under the tab row, one at a time. `flash` shows
//   the pictures for a moment, `review` asks what to do with a change, `choose` waits for a pick.
// It never takes the keyboard: typing goes on in the pane it was in.

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { checking, closeOverlay, nextCommand, notify, openOverlay, props, run, shared, theme, window } from "herdr";
import { TEXT, RADIUS, rise, riseSoon, lift, liftText, sink, dim, dimMore } from "astrolabe/tokens.js";
import { PICTURE, STAY, boxes, offLine, over, read } from "./scenes.js";

const NOW = "astrolabe.scenes.now";
// Under the tab row, clear of the panes' own first rows.
const FROM_TOP = 88;
const TICK_MS = 200;

// The marks the tab row's pane buttons have; the agent's pane has the app's own star.
const MARKS = {
  agent: "mods/astrolabe-agents/star.svg", terminal: "mods/workspace-chrome/terminal.svg", web: "mods/workspace-chrome/monitor.svg", mod: "mods/workspace-chrome/square.svg",
  "astrolabe-doc": "mods/astrolabe-doc/doc.svg", "astrolabe-diff": "mods/changes/changes.svg", files: "mods/files/file.svg", "astrolabe-queue": "mods/astrolabe-queue/queue.svg",
  "astrolabe-timeline": "mods/astrolabe-timeline/timeline.svg", "astrolabe-studio": "mods/astrolabe-studio/studio.svg", "astrolabe-folio": "mods/astrolabe-folio/folio.svg",
};
const MARK_PX = 12;

export default class Scenes extends View {
  init(_props, cx) {
    this.part = props()?.part ?? null;
    if (checking()) return;
    if (this.part) return void this.start(cx);
    this.strip = null;
    cx.spawn(async () => {
      for (;;) this.command(await nextCommand());
    });
  }

  // ---- the background copy

  command(name) {
    const now = read(shared(NOW));
    // A scene shown with changes not kept yet asks about them again.
    if (name === "shown") return void this.show(now.changed ? "review" : "flash");
    if (name === "changed") return void this.show("review");
    if (name === "open") return void this.show("choose");
    const scene = now.scenes[now.at];
    if (name !== "name" && name !== "remove") return;
    if (!scene) return void notify({ title: "No pane setup is shown here", body: "Choose one first: Pane setups: choose one.", level: "info" });
    if (name === "name") {
      openOverlay({ mod: "prompt", kind: "dialog", width: 380, props: { title: "rename pane setup", value: scene.name, command: { name: "scene.name", args: { index: String(now.at + 1), tab: now.tab } } } });
      return;
    }
    if (now.scenes.length < 2) return void notify({ title: `${scene.name} is this project's only pane setup`, body: "Add another before removing it.", level: "info" });
    run("scene.remove", { index: now.at + 1, tab: now.tab });
    notify({ title: `Removed ${scene.name}`, body: "The panes stay as they are.", level: "info", timeout: 8000, verb: "Undo", action: { name: "scene.back", args: { tab: now.tab } } });
  }

  show(part) {
    if (this.strip) closeOverlay(this.strip);
    this.strip = openOverlay({ mod: "astrolabe-scenes", kind: "window", frame: "none", at: "top", offset: FROM_TOP, props: { part } });
  }

  // ---- the strip

  start(cx) {
    riseSoon(this, cx);
    this.until = Date.now() + STAY[this.part];
    this.held = false;
    cx.timer.every(TICK_MS, () => {
      if (over(this.part, read(shared(NOW)), this.until, Date.now(), this.held)) this.close();
    });
  }

  close() {
    if (this.part) closeOverlay(props()?.overlay);
  }

  render() {
    if (!this.part) return div();
    const t = theme(), now = read(shared(NOW));
    const card = v_flex().id("scenes").gap(8).p(12).bg(t.popover).border_1().border_color(t.border).rounded(RADIUS.card).shadow_lg()
      .on_hover((on) => {
        this.held = on;
        // Some time to read on after the pointer leaves.
        if (!on) this.until = Math.max(this.until, Date.now() + STAY.flash);
      });
    return rise(this.part === "review" ? this.review(card, t, now) : this.pictures(card, t, now), this.risen);
  }

  pictures(card, t, now) {
    const line = offLine(now.off);
    return card
      .child(h_flex().gap(8).items_start()
        .children(now.scenes.map((s, i) => this.picture(t, s, i, i === now.at, now.tab)))
        .when(this.part === "choose", (el) => el.child(this.x(t))))
      .when(Boolean(line), (el) => el.child(div().text_size(TEXT.meta).text_color(t.muted).child(line)));
  }

  picture(t, scene, i, on, tab) {
    const key = window()?.platform === "macos" ? `⌥⌘${i + 1}` : String(i + 1);
    const frame = div().relative().flex_none().w(PICTURE.w).h(PICTURE.h).rounded(RADIUS.mark).overflow_hidden()
      .children(boxes(scene.view).map((b, k) => div().id(`box-${i}-${k}`).absolute().left(b.x).top(b.y).w(b.w).h(b.h).rounded(RADIUS.mark)
        .flex().items_center().justify_center().bg(t.background).border_1().border_color(t.border).text_color(on ? t.foreground : t.muted)
        .when(b.w > MARK_PX && b.h > MARK_PX, (el) => el.child(svg(MARKS[b.mod] ?? MARKS[b.kind] ?? MARKS.mod).size(MARK_PX)))));
    return v_flex().id(`scene-${i}`).flex_none().gap(4).p(8).rounded(RADIUS.control).border_1().border_color(on ? t.foreground : t.popover)
      .cursor_pointer().hover(lift(t)).active(sink)
      .on_click((_e, cx) => {
        cx.stop_propagation();
        run("scene.show", { index: i + 1, tab });
      })
      .child(frame)
      .child(h_flex().w(PICTURE.w).gap(4).items_center().text_size(TEXT.meta)
        .child(div().flex_1().min_w(0).truncate().text_color(on ? t.foreground : t.muted).when(on, (el) => el.font_medium()).child(scene.name))
        .child(div().flex_none().text_color(t.dim).child(key)));
  }

  review(card, t, now) {
    const name = now.scenes[now.at]?.name ?? "This setup";
    const act = (id, label, command, solid) => div().id(id).flex_none().h(28).px(12).flex().items_center().rounded(RADIUS.control)
      .bg(solid ? t.solid : t.raised).text_size(TEXT.meta).font_medium().text_color(solid ? t.solid_foreground : t.foreground).cursor_pointer()
      .hover(solid ? dim : lift(t)).active(solid ? dimMore : sink)
      .on_click((_e, cx) => {
        cx.stop_propagation();
        this.close();
        run(command, { tab: now.tab });
      })
      .child(label);
    return card.child(h_flex().gap(8).items_center()
      .child(div().pr(8).text_size(TEXT.body).font_medium().text_color(t.foreground).child(`${name} changed`))
      .child(act("scene-keep", "Keep it", "scene.keep", true))
      .child(act("scene-new", "New setup", "scene.new"))
      .child(act("scene-back", "Put it back", "scene.back"))
      .child(this.x(t)));
  }

  x(t) {
    return div().id("scenes-close").flex_none().size(24).flex().items_center().justify_center().rounded(RADIUS.control)
      .text_color(t.muted).cursor_pointer().tooltip("Close").hover(liftText(t)).active(sink)
      .on_click((_e, cx) => { cx.stop_propagation(); this.close(); })
      .child(svg("mods/workspace-chrome/x.svg").size(12));
  }
}
