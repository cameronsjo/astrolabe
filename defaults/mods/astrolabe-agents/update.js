// FORK(update-line): a quiet line at the foot of the sidebar about the app's own updates, in place
// of the frame's floating pill (Linear CAM-2800, CAM-2829). It says one of two things:
//   "Updated to 0.1.21 · What's new" after an app update (shared "fork.updated"), until What's new
//   is clicked, which opens the release notes and clears the line;
//   "0.1.22 is ready · Quit to update" while a downloaded build waits for the app to quit (shared
//   "fork.update_ready"), until then. Quit to update runs app.update, the pill's Restart.
// The line shows while the layout option `update_line` is on (tree.js updateState).

import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { TEXT, RADIUS, lift, sink, brighten, dimMore } from "./tokens.js";

// The words and the action for a state from tree.js updateState.
export function updateWords(state) {
  return state.kind === "ready"
    ? { text: `${state.version} is ready`, action: "Quit to update" }
    : { text: `Updated to ${state.version}`, action: "What's new" };
}

// The line, drawn under the tree. `act` runs the state's action. It sits where the Parked row's
// text does (8 px margin and 8 px padding, 28 px tall, centred), and the action is a text link
// with no padding of its own, so the gaps on both sides of the "·" are equal.
export function updateLine(t, state, act) {
  const { text, action } = updateWords(state);
  return h_flex().id("update-line").mx(8).mb(4).px(8).h(28).flex_none().rounded(RADIUS.card).items_center().gap(4)
    .text_size(TEXT.meta).text_color(t.dim)
    .child(div().min_w(0).truncate().child(text))
    .child(div().flex_none().child("·"))
    .child(div().id(state.kind === "ready" ? "update-line-quit" : "update-line-notes").flex_none().text_color(t.accent).cursor_pointer()
      .hover(brighten(t)).active(dimMore)
      .on_click(act)
      .child(action));
}

// The rail's form: a small accent dot whose tooltip says the line, so a collapsed sidebar still
// shows the state (the frame's pill stays off either way).
export function updateDot(t, state, act) {
  const { text, action } = updateWords(state);
  return h_flex().id("update-dot").h(28).flex_none().items_center().justify_center().cursor_pointer()
    .tooltip(`${text} · ${action}`)
    .hover(lift(t)).active(sink)
    .on_click(act)
    .child(div().size(6).rounded(RADIUS.pill).bg(t.accent));
}
