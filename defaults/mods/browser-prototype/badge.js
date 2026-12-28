// FORK(browser-profiles): the letter that stands for a browser profile, the same wherever one is
// named. Letters, because colors mean projects. Personal's is an outline, the others are solid.
// `defaults/mods/sheet-pane/badge.js` is a copy (scripts/fork/browser-profiles.test.ts holds them equal).
import { div } from "gpui-kit";
import { TEXT, RADIUS } from "./tokens.js";

/** What the app shares about profiles (`profiles.rs` SHARED_KEY). Personal isn't in `list`. */
export function profilesOf(state) {
  const list = Array.isArray(state?.list) ? state.list : [];
  return { on: state?.on === true, list: list.filter((p) => typeof p?.id === "string" && typeof p?.name === "string") };
}

/** The first letter of a profile's name, whole (an accent or an emoji stays in one piece). */
export const letter = (name) => ([...String(name).trim()][0] ?? "?").toUpperCase();

export function badge(t, name, personal, px = 16) {
  const el = div().flex_none().size(px).rounded(RADIUS.control).flex().items_center().justify_center()
    .text_size(px > 20 ? TEXT.body : 10).line_height(`${px}px`).font_semibold();
  return (personal ? el.border_1().border_color(t.input).text_color(t.muted) : el.bg(t.foreground).text_color(t.background)).child(letter(name));
}
