// FORK(palette-chats): "Allow chats in <folder>?". The app opens the palette with
// `props.allow = { folder, args }` when the relay has not been allowed to start chats in a folder
// yet (src/window/fork_session.rs). Allow sends `args` back as `session.start`; the app takes them
// once, and only for the start it asked about, so a mod that opens this question itself gets nothing.

import { div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { closeOverlay, props, run, theme } from "herdr";
import { HOMES, text } from "./fork.js";

// The Return that chose the agent may still be on its way when the question opens.
const SETTLE = 400;

export function asked() {
  const a = props()?.allow;
  return a && typeof a.folder === "string" && a.args && typeof a.args === "object" ? a : null;
}

export function init(view, cx) {
  view.handle = cx.focus_handle();
  view.handle.focus();
  view.opened = Date.now();
}

const close = () => closeOverlay(props().overlay);
function allow() {
  const { args } = asked();
  close();
  run("session.start", args);
}

export function render(view) {
  const t = theme();
  const short = (text(asked().folder, 1024) ?? "").replace(HOMES, "~");
  const button = (id, label, main, act) =>
    h_flex().id(id).h(32).px(14).items_center().rounded(8).cursor_pointer().text_size(13)
      .bg(main ? t.solid : t.raised).text_color(main ? t.solid_foreground : t.foreground)
      .when(main, (el) => el.font_medium())
      .hover((s) => s.opacity(0.88)).active((s) => s.opacity(0.75)).on_click(act).child(label);
  return v_flex()
    .id("allow-chats")
    .track_focus(view.handle)
    .on_key_down((ev, cx) => {
      if (ev.key === "escape") close();
      else if (ev.key === "enter") {
        if (!ev.is_held && Date.now() - view.opened >= SETTLE) allow();
      } else return;
      cx.stop_propagation();
    })
    .w_full()
    .p(24)
    .gap(12)
    .bg(t.popover)
    .child(div().text_size(16).font_semibold().text_color(t.foreground).child(`Allow chats in ${short.split("/").filter(Boolean).pop() ?? short}?`))
    .child(div().text_size(13).text_color(t.muted).child(`${short}. Agents you start here can read this folder and run its hooks. Astrolabe asks once per folder.`))
    .child(h_flex().mt(4).gap(8).child(button("allow-yes", "Allow and start", true, allow)).child(button("allow-no", "Cancel", false, close)));
}
