// FORK(update-line): a quiet line at the foot of the sidebar about the app's own updates, in place
// of the frame's floating pill (Linear CAM-2800, CAM-2829). It says one of two things:
//   "Updated to build 123 · What's new" after an app update (shared "fork.updated"),
//   until What's new is clicked, which opens the release notes and clears the line;
//   "Build 124 is ready · Quit to update" while a downloaded build waits for the app to
//   quit (shared "fork.update_ready"), until then. Quit to update runs app.update, the pill's Restart.
// A fork build is named as What's new names it (buildName); an upstream version shows as itself.
// The line shows while the layout option `update_line` is on (tree.js updateState).

import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { TEXT, RADIUS, tall, lift, sink, dim, dimMore } from "astrolabe/tokens.js";

// A fork build by the name What's new gives it (frame/whatsnew/fork.js versionLabel):
// 0.1.22-fork-000124 is "Astrolabe build 124"; an upstream version stays as it is. Mods can't
// import across folders, so update.js and build-fork.js each hold this; a test pins them equal.
export function buildName(version) {
  const m = /^(\d+\.\d+\.\d+)-fork-(\d{6})$/.exec(String(version ?? ""));
  return m ? `Astrolabe build ${Number(m[2])}` : String(version ?? "");
}

// The words and the action for a state from tree.js updateState. The line drops "Astrolabe" from a
// fork build's name so both states fit the 236 px the sidebar leaves it ("Build 124 is ready").
export function updateWords(state) {
  const name = buildName(state.version).replace(/^Astrolabe build /, "build ");
  return state.kind === "ready"
    ? { text: `${name.replace(/^build /, "Build ")} is ready`, action: "Quit to update" }
    : { text: `Updated to ${name}`, action: "What's new" };
}

// The line, drawn under the tree. `act` runs the state's action. It sits where the Parked row's
// text does (8 px margin and 8 px padding, 28 px tall, centred), and the action is a text link
// with no padding of its own, so the gaps on both sides of the "·" are equal.
export function updateLine(t, state, act) {
  const { text, action } = updateWords(state);
  return h_flex().id("update-line").mx(8).mb(4).px(8).h(tall(28)).flex_none().rounded(RADIUS.card).items_center().gap(4)
    .text_size(TEXT.meta).text_color(t.dim)
    .child(div().min_w(0).truncate().child(text))
    .child(div().flex_none().child("·"))
    .child(div().id(state.kind === "ready" ? "update-line-quit" : "update-line-notes").flex_none().font_medium().text_color(t.foreground).cursor_pointer()
      .hover(dim).active(dimMore)
      .on_click(act)
      .child(action));
}

// The rail's form: a small dot in the text color (gold is for what needs you) whose tooltip says the line, so a collapsed sidebar still
// shows the state (the frame's pill stays off either way).
export function updateDot(t, state, act) {
  const { text, action } = updateWords(state);
  return h_flex().id("update-dot").h(tall(28)).flex_none().items_center().justify_center().cursor_pointer()
    .tooltip(`${text} · ${action}`)
    .hover(lift(t)).active(sink)
    .on_click(act)
    .child(div().size(6).rounded(RADIUS.pill).bg(t.foreground));
}
