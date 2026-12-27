// FORK(palette-chats): "Allow chats in <folder>?". The app opens the palette with
// `props.allow = { key, harness, folder }` when the relay has not been allowed to start chats in a
// folder yet (src/window/fork_session.rs). Allow sends the key back as `session.start`'s
// `allow_folder`. The app starts what it asked about, whatever else is sent, and refuses a key it
// didn't make, so a mod that opens this question itself gets nothing. (A mod that replaces a builtin
// this file calls is the palette's open gap: docs/browser-prototype.md R3.)

import { div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { closeOverlay, props, run, theme } from "herdr";
import { HOMES, text } from "./fork.js";

// The question opens when the relay answers, maybe in the middle of a word typed elsewhere. A
// Return counts only after this long with no key pressed.
const SETTLE = 800;

export function asked() {
  const a = props()?.allow;
  return a && typeof a.folder === "string" && typeof a.key === "string" && a.key ? a : null;
}

export function init(view, cx) {
  view.asking = asked();
  view.handle = cx.focus_handle();
  view.handle.focus();
  view.quiet = Date.now(); // since when no key was pressed
}

const close = () => closeOverlay(props().overlay);
function allow({ key, harness, folder }) {
  close();
  run("session.start", { harness, folder, allow_folder: key });
}

export function render(view) {
  const t = theme();
  const short = (text(view.asking.folder, 1024) ?? "").replace(HOMES, "~");
  const button = (id, label, main, act) =>
    h_flex().id(id).h(32).px(14).items_center().rounded(8).cursor_pointer().text_size(13)
      .border_1().border_color(main ? t.solid : t.input)
      .bg(main ? t.solid : t.raised).text_color(main ? t.solid_foreground : t.foreground)
      .when(main, (el) => el.font_medium())
      .hover((s) => s.opacity(0.88)).active((s) => s.opacity(0.75)).on_click(act).child(label);
  return v_flex()
    .id("allow-chats")
    .track_focus(view.handle)
    .on_key_down((ev, cx) => {
      const quiet = Date.now() - view.quiet >= SETTLE;
      view.quiet = Date.now();
      if (ev.key === "escape") close();
      else if (ev.key !== "enter") return;
      else if (quiet && !ev.is_held) allow(view.asking);
      cx.stop_propagation();
    })
    .w_full()
    .p(24)
    .gap(12)
    .bg(t.popover)
    .child(div().text_size(16).font_semibold().text_color(t.foreground).child(`Allow chats in ${short.split("/").filter(Boolean).pop() ?? short}?`))
    .child(div().text_size(13).text_color(t.muted).child(`${short}. Agents you start here can read this folder and run its hooks. Astrolabe asks once per folder.`))
    .child(h_flex().mt(4).gap(8).child(button("allow-yes", "Allow and start", true, () => allow(view.asking))).child(button("allow-no", "Cancel", false, close)));
}
