// FORK(astrolabe-trouble): a pane header that says what broke and offers the next step
// (Linear CAM-2391). Reached from sheet-pane/main.js by one marked seam, as fork.js is.
//   troubleOf(p)                               "crashed", "stalled" or null for a pane
//   troubleHead(view, t, p, name, pic, kind)   that pane's header: name, what happened, next steps,
//                                              and the stock split, zoom and close on hover
// A crash comes from shared "astrolabe.trouble" (the astrolabe-trouble background copy), shown
// only while no agent reports in the pane; a stall from agents()'s `stalled`. Restart and Dismiss
// go to that copy's commands, which check again. Nothing here types into a terminal except Stop
// it, which sends Escape (ends the agent's turn, not the agent), and only while the agent reports
// no reason to need you, so it never answers a prompt.

import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { agents, run, shared } from "herdr";
import { moveButton, netPill, hoverButtons, endRoom } from "./fork.js";

export function troubleOf(p) {
  if (!p?.terminal) return null;
  const a = (agents() ?? []).find((x) => x.pane === p.pane);
  if (!a) return shared("astrolabe.trouble")?.crashed?.[p.pane]?.terminal === p.terminal ? "crashed" : null;
  return a.status === "working" && a.stalled && a.reason == null ? "stalled" : null;
}

function action(t, id, label, tip, primary, onClick) {
  return div().id(id).flex_none().h(22).px(8).flex().items_center().rounded(4).text_size(11.5).font_medium()
    .border_1().border_color(primary ? t.accent : t.border).text_color(primary ? t.accent : t.foreground)
    .cursor_pointer().hover((s) => s.bg(t.hover)).active((s) => s.bg(t.selected)).tooltip(tip)
    .on_click((_e, cx) => { cx.stop_propagation(); onClick(); })
    .child(label);
}

export function troubleHead(view, t, p, name, pic, kind) {
  const pane = p.pane;
  const crash = kind === "crashed" ? shared("astrolabe.trouble").crashed[pane] : null;
  const program = crash?.program ?? p.program?.name ?? "agent";
  const head = h_flex()
    .id(`pane-head-${pane}`)
    .size_full()
    .px(14).pr(endRoom(p, 14))
    .gap(8)
    .items_center()
    .bg(kind === "crashed" ? t.blocked + "14" : t.background)
    .text_size(12.5)
    .on_hover((hovered, cx) => { view.hovered = hovered; cx.notify(); })
    .on_click(() => run("pane.focus", { pane }))
    .when(Boolean(pic), (el) => el.child(div().flex_none().child(pic)))
    .child(div().flex_none().truncate().max_w(200).font_medium().text_color(kind === "crashed" ? t.blocked : t.foreground).child(name))
    .child(div().flex_1().min_w(0).truncate().text_color(kind === "crashed" ? t.blocked : t.muted)
      .child(kind === "crashed" ? `${program} · stopped unexpectedly · its work is in this folder` : `${program} · stalled · no new output for a while`));
  // Zoomed: say so, as the stock header does; a click shows every pane again. On the astrolabe
  // layout the window's own button does both (src/window/fork_fill.rs).
  const zoomed = p.zoomed && hoverButtons() ? [h_flex().id(`ph-zoomed-${pane}`).flex_none().h(20).px(7).items_center().rounded(6)
    .bg(t.accent + "24").text_size(11).font_medium().text_color(t.accent).cursor_pointer()
    .hover((s) => s.bg(t.accent + "38")).tooltip("Show all panes")
    .on_click((_e, cx) => { cx.stop_propagation(); run("pane.zoom", { pane }); })
    .child("Zoomed")] : [];
  const actions = kind === "crashed"
    ? [
      action(t, `tr-restart-${pane}`, "Restart where it left off", `Start it again in a new tab in ${crash?.cwd ?? "its folder"}, with the same settings, continuing its last session`, true,
        () => run(`astrolabe-trouble.restart:${pane}`, {})),
      action(t, `tr-log-${pane}`, "Read the log", "Scroll back to its last output", false,
        () => { run("pane.focus", { pane }); run("terminal.scroll", { pages: -1, terminal: p.terminal }); }),
      action(t, `tr-dismiss-${pane}`, "Dismiss", "Forget this crash; the pane stays", false,
        () => run(`astrolabe-trouble.dismiss:${pane}`, {})),
    ]
    : [
      action(t, `tr-stop-${pane}`, "Stop it", "Press Escape in it: ends its turn and keeps the session. Shown only while it is not asking you anything.", false,
        () => { if (troubleOf(p) === "stalled") run("terminal.send_key", { keys: "escape", terminal: p.terminal }); }),
    ];
  // A stalled agent still runs under its network posture: its pill stays (CAM-2607).
  return head.children(zoomed).when(kind === "stalled", (el) => el.children(netPill(t, p))).children(actions)
    .when(view.hovered && hoverButtons(), (el) => el // FORK(astrolabe-head): none on the astrolabe layout
      .child(moveButton(t, pane, p.terminal))
      .child(view.button(t, `ph-r-${pane}`, "split-right", "pane.split", { direction: "right", pane }))
      .child(view.button(t, `ph-d-${pane}`, "split-down", "pane.split", { direction: "down", pane }))
      .child(view.button(t, `ph-z-${pane}`, p.zoomed ? "unzoom" : "zoom", "pane.zoom", { pane }))
      .child(view.button(t, `ph-x-${pane}`, "close", "pane.close", { pane })));
}
