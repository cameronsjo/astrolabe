// FORK(astrolabe-tokens): the Astrolabe design tokens (Linear CAM-2798). Every astrolabe-* mod
// that draws keeps a byte-for-byte copy of this file (mods can't import across folders);
// scripts/fork/astrolabe-tokens.test.ts holds the copies equal and fails on a text size, a
// corner radius or a motion duration in a migrated mod that isn't one of these. Colors come from
// theme(): `dim` and `muted` for secondary text, `accent` for needs you and actions, the status
// colors for status.

import { shared } from "herdr";

// Text sizes (px). Four sizes, held strictly; 12 is the floor.
//   title 18, weight 600: a panel or pane heading.
//   body 13, weight 400 or 500 (labels and row titles 500).
//   meta 12: secondary lines, counts, chips, buttons, key hints.
//   mono 12: code, paths, hashes (with the terminal font).
// Two display sizes, for brand art only: the first-open wordmark and big numbers.
export const TEXT = Object.freeze({ title: 18, body: 13, meta: 12, mono: 12, display: 32, wordmark: 64 });

// Spacing (px): padding, margins and gaps sit on a 4 px grid, plus 2 for hairline nudges (and
// 0 or 1). Write the number itself (`.px(12)`); scripts/fork/astrolabe-tokens.test.ts fails a
// spaced mod on any other. The steps: 2, 4, 8, 12, 16, 24, 32, 48.
export const SPACE = Object.freeze([0, 1, 2, 4, 8, 12, 16, 24, 32, 48]);

// A row's height (px): `.h(tall(30))`. Settings makes rows compact or roomy, which the app publishes
// as a shared value (src/fork/custom_look.rs). Call it where the row is drawn. A row as high as its
// text takes it for its padding instead.
export function tall(height) {
  return Math.round(height * times("look.rows"));
}

// A radius (px) for a shape drawn as a path. `.rounded(RADIUS.card)` needs nothing: the app makes a
// box's corners as square or round as Settings says.
export function corner(radius) {
  return radius * times("look.corners");
}

function times(key) {
  try {
    const n = shared(key);
    return typeof n === "number" ? n : 1;
  } catch {
    return 1;
  }
}

// Corner radii (px): marks (the small colored squares for projects and agents, so they stay
// squares), controls (buttons, inputs, badges), cards (rows, panels, popups), and pills (chips,
// counts, dots).
export const RADIUS = Object.freeze({ mark: 2, control: 6, card: 9, pill: 999 });

// Widths (px, at zoom 1): how a pane lays out by its own width, which a divider can make anything.
// Two shared cuts name three classes: narrow (menus and one column), medium, and wide (side by side,
// with a capped line length). A pane whose own parts need another cut names it and asks `reaches`,
// never `width >= n`: a cut holds until the width is WIDTH_SLACK past it either way, 16 px in all, so
// dragging a divider near one doesn't flip the layout on every pixel.
export const WIDTH = Object.freeze({ medium: 560, wide: 900 });
const WIDTH_SLACK = 8, CLASSES = ["narrow", "medium", "wide"];

// Whether `width` reaches `cut`. was: the last answer, or null for the first one, which goes by the
// cut itself. A width not known yet keeps the last answer, and counts as reaching at first.
export function reaches(width, cut, was) {
  if (!Number.isFinite(width) || width <= 0) return was ?? true;
  return width >= (was == null ? cut : was ? cut - WIDTH_SLACK : cut + WIDTH_SLACK);
}

// The same for a pane with several cuts: { name: px } in, { name: boolean } out. was: the last result.
export function widthFits(width, cuts, was = null) {
  return Object.fromEntries(Object.entries(cuts).map(([name, cut]) => [name, reaches(width, cut, was?.[name])]));
}

// "narrow", "medium" or "wide". was: the last class. A width not known yet keeps it, wide at first.
export function widthClass(width, was) {
  const at = CLASSES.indexOf(was), held = (i) => (at < 0 ? null : at >= i);
  return reaches(width, WIDTH.wide, held(2)) ? "wide" : reaches(width, WIDTH.medium, held(1)) ? "medium" : "narrow";
}

// Motion (ms). Moves run natively: GPUI plays them and render doesn't run. A mod can move opacity,
// size and position only, and nothing animates out (a view that leaves is gone at once), so these
// time arrivals. Easing is ease-out: fast at first, settling at the end.
//   quick 120: a small change in place, such as a row or a count arriving.
//   base 180: something opening: a panel, a menu, a popup, a toast.
//   slow 240: a bigger move, such as a fold or a pane.
// Anything used many times a minute (the palette, a list's selection) doesn't move at all.
export const MOTION = Object.freeze({ quick: 120, base: 180, slow: 240 });

// How far an arriving view rises into place (px).
export const RISE_PX = 4;

// macOS Reduce motion (Accessibility > Display), which the app publishes as a shared value
// (src/fork/a11y.rs). With it on, nothing travels: an arrival only fades, and nothing loops.
// Spinners keep turning, since they say an agent is working. False if it can't be read.
export function calm() {
  try {
    return shared("a11y.reduceMotion") === true;
  } catch {
    return false;
  }
}

// Starts an arrival: `view.risen` turns true just after the first render, so `rise` and `fade` see
// it change and the transition plays. Call it from `init`. With no timer (tests), it's risen at once.
export function riseSoon(view, cx) {
  if (!cx.timer) { view.risen = true; return; }
  cx.timer.after(16, (cx) => { view.risen = true; cx.notify(); });
}

// The one way a view arrives: it rises into place and fades in (with Reduce motion, it only
// fades). `risen` is false for the first frame and true after (riseSoon), so the change from one
// to the other is what moves.
export function rise(el, risen, ms = MOTION.base) {
  const policy = { duration: ms, easing: "ease-out" };
  return el.relative().top(risen || calm() ? 0 : RISE_PX).opacity(risen ? 1 : 0).transition("top", policy).transition("opacity", policy);
}

// Fading in place, for a view that shouldn't move (it is big, or other views sit around it).
export function fade(el, shown, ms = MOTION.base) {
  return el.opacity(shown ? 1 : 0).transition("opacity", { duration: ms, easing: "ease-out" });
}

// Interaction states: one recipe, so every control answers the hand the same way. Hover and press
// are instant style swaps (mods can't ease a color, and instant hover is the norm). Chain them as
// `.hover(lift(t)).active(sink)`; scripts/fork-mods.test.ts holds every hover to a press.
//   Quiet rows and buttons lift to theme `hover` (liftText also brightens the label) and sink to
//   PRESS while pressed.
//   Filled (accent) buttons dim on hover and dim further while pressed; text links brighten on
//   hover and dim while pressed.
//   A disabled control draws at STATE.disabled, with no hover, press or click.
export const PRESS = "#00000033";
export const STATE = Object.freeze({ hover: 0.9, press: 0.75, disabled: 0.45 });
export const lift = (t) => (s) => s.bg(t.hover);
export const liftText = (t) => (s) => s.bg(t.hover).text_color(t.foreground);
export const brighten = (t) => (s) => s.text_color(t.foreground);
export const sink = (s) => s.bg(PRESS);
export const dim = (s) => s.opacity(STATE.hover);
export const dimMore = (s) => s.opacity(STATE.press);

// Empty, loading and error: one quiet pattern for a pane with nothing to show yet. A centered
// line, a dim hint under it, and at most one way forward. An error says what happened in the
// first line, with a small `blocked` dot before it, and how it goes on in the hint. Pass the
// mod's own `div` (tokens.js imports no UI). `action`: { label, onClick(cx) }; its id is `${id}-action`.
export function quiet(div, t, { id, title, hint, error = false, action }) {
  const line = div().flex().items_center().gap(8).text_size(TEXT.body).text_color(t.foreground)
    .when(error, (el) => el.child(div().size(6).flex_none().rounded(RADIUS.pill).bg(t.blocked)))
    .child(div().child(title));
  return div().id(id).flex().flex_col().flex_1().min_h(0).items_center().justify_center().gap(8).p(24)
    .child(line)
    .when(Boolean(hint), (el) => el.child(div().max_w(420).text_size(TEXT.meta).text_color(t.dim).text_center().child(hint)))
    .when(Boolean(action), (el) => el.child(div().id(`${id}-action`).mt(4).h(28).px(12).flex().items_center().rounded(RADIUS.control)
      .bg(t.raised).text_size(TEXT.meta).font_medium().text_color(t.foreground).cursor_pointer()
      .hover(lift(t)).active(sink).on_click((_e, cx) => action.onClick(cx)).child(action.label)));
}
