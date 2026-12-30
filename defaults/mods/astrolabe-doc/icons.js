// FORK(astrolabe-doc): the pane's small marks, drawn at one weight: letters like + and ✕ came out thin and off center.
import { svg } from "gpui-kit";
import { RADIUS } from "astrolabe/tokens.js";

export const icon = (t, name, across = 14) => svg(`mods/astrolabe-doc/${name}.svg`).size(across).flex_none().text_color(t.dim);
// The square a mark is pressed in: a tab's close, the comment's.
export const spot = (el, across = 20) => el.size(across).flex_none().flex().items_center().justify_center().rounded(RADIUS.control).cursor_pointer();
