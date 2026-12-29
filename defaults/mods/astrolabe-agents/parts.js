// FORK(astrolabe-parts): the marks the Astrolabe screens share. Every mod that draws one keeps a
// byte-for-byte copy of this file, as it does tokens.js (scripts/fork/astrolabe-parts.test.ts holds
// the copies equal). A screen asks for a part and never for a theme's name, so a new look is a theme
// file and a change here, not an edit in every screen.
//
// A theme opts in by naming the look's own colors (defaults/themes/astrolabe-dark.json): `needs`,
// `needs_fill`, `needs_ink` and `hue1` to `hue3`. With any of them missing, every part draws as
// Astrolabe always has.

import { div, svg } from "gpui-kit";
import { TEXT, RADIUS } from "./tokens.js";

const STAR = "mods/astrolabe-agents/star.svg";
const STAR_OUTLINE = "mods/astrolabe-agents/star-outline.svg";
// The width of a mark, and of its column.
const MARK = 14;
// The most steps a step line draws a dot for; a longer list is a plain line.
const STEP_DOTS = 7;
// The project colors in the order spaces take them (tree.js PALETTE), so the first three projects
// get three different hues.
const PROJECT_TOKENS = ["ansi6", "ansi3", "ansi4", "ansi5", "ansi2", "ansi1"];

// The look's display face, for a screen's one headline (and a number that stands alone). The name
// stands for the title font picked in Settings, and the app scales text set in it by the title size.
export const HEADLINE = { face: "Astrolabe Title", size: 42, line: 50 };

// The look's own colors, or null when the theme doesn't name them all.
//   needs: the mark for "needs you". fill, ink: a row filled with it, and the text on that row.
export function look(t) {
  const hues = [t.hue1, t.hue2, t.hue3];
  if (!t.needs || !t.needs_fill || !t.needs_ink || !hues.every(Boolean)) return null;
  return { needs: t.needs, fill: t.needs_fill, ink: t.needs_ink, hues };
}

// The hue a project's name and marks take, or null: no look, or a color someone picked by hand,
// which may not read as text and keeps its square.
export function projectHue(t, token) {
  const i = PROJECT_TOKENS.indexOf(token);
  return i < 0 ? null : look(t)?.hues[i % 3] ?? null;
}

// The hue of a space by its id, from the colors the sidebar keeps in shared "space.colors". A space
// with none yet draws in the first color, as the sidebar's own mark does.
export const spaceHue = (t, id, colors) => projectHue(t, colors?.[id] ?? PROJECT_TOKENS[0]);

// A short dash in a project's hue: which project a tab belongs to.
export const dash = (color) => div().w(12).h(3).flex_none().rounded(RADIUS.pill).bg(color);

// The four-point star: something needs you.
export const star = (color, size = MARK) => svg(STAR).size(size).flex_none().text_color(color);

// A status mark's column, so marks of different sizes line up.
const box = (child) => div().size(14).flex_none().flex().items_center().justify_center().child(child);

// "Needs you" said in full on the look's filled color, for a place with room for words, or null
// when the theme doesn't name the look.
export function needsPill(t) {
  const own = look(t);
  return own && div().flex_none().h(24).px(8).gap(4).flex().items_center().rounded(RADIUS.control).bg(own.fill).text_size(TEXT.meta).font_semibold().text_color(own.ink)
    .child(star(own.ink, 12)).child("Needs you");
}

// An agent's status as one mark.
//   a: { status, stalled, address, pane }. compact: the narrow form. rail: the sidebar's rail.
//   hue: its project's (projectHue). breathe: the loop a new needs-you mark plays, or null.
//   onNeeds(cx): what a click on the needs-you mark does; without it the mark takes no click.
export function statusMark(t, a, { compact = false, rail = false, hue = null, breathe = null, onNeeds = null } = {}) {
  const own = look(t);
  const quiet = t.muted ?? t.dim;
  const chip = (words) => div().flex_none().h(18).rounded(RADIUS.control).text_size(TEXT.meta).font_semibold().flex().items_center().child(words);
  const small = (words) => div().size(14).flex_none().rounded(RADIUS.control).text_size(TEXT.meta).font_bold().flex().items_center().justify_center().child(words);
  const breathing = (el) => el.when(Boolean(breathe), (x) => x.loop("opacity", breathe));
  // Stopped unexpectedly: the needs-you star as an outline; the row's tooltip says "Crashed".
  if (own && a.status === "crashed") return box(svg(STAR_OUTLINE).size(MARK).flex_none().text_color(t.blocked)); // FORK(astrolabe-trouble)
  if (a.status === "crashed") return chip(compact ? "!" : "Crashed").px(compact ? 4 : 8).bg(t.blocked).text_color(t.chrome); // FORK(astrolabe-trouble)
  // FORK(attention): no sign of life for a while; "…" in the rail's 14 px.
  if (a.status === "working" && a.stalled) return (rail ? small("…") : chip("Stalled").px(8)).bg(t.dim + "26").text_color(quiet);
  if (a.status === "working") return svg("mods/workspace-chrome/spinner.svg").id("working").size(12).mx(1).flex_none().text_color((own && hue) ?? t.working ?? t.dim).spin(900);
  if (a.status === "blocked" && compact) return own ? breathing(box(star(own.needs))) : breathing(small("!").bg(t.blocked + "26").text_color(t.blocked));
  if (a.status === "blocked") {
    const mark = own
      ? box(star(own.needs)).tooltip("Needs you")
      // Gold words like the footer's row, not a tinted pill; the row says why before it.
      : div().flex_none().h(18).text_size(TEXT.meta).font_medium().text_color(t.accent).max_w(160).flex().items_center().child(div().truncate().child("Needs you"));
    return breathing(mark.id(`needs-${a.address ?? a.pane ?? "sub"}`))
      .when(Boolean(onNeeds), (el) => el.cursor_pointer().on_click((_e, cx) => { cx.stop_propagation(); onNeeds(cx); }));
  }
  if (own && a.status === "done") return box(svg("mods/workspace-chrome/check.svg").size(12).flex_none().text_color(quiet));
  if (own && a.status === "idle") return box(div().size(4).rounded(RADIUS.pill).bg(t.idle ?? t.dim));
  // Idle: a ring; done: a dot; anything else keeps the column.
  if (a.status === "idle") return div().size(7).mx(4).flex_none().rounded(RADIUS.pill).border(1.5).border_color(t.idle ?? t.dim);
  return div().size(7).mx(4).flex_none().rounded(RADIUS.pill).bg(a.status === "done" ? t.done ?? t.dim : t.dim + "00");
}

// An agent's planned steps as a line: a dot per step, filled up to the one it is on. Null when the
// theme doesn't name the look, or with fewer than two steps.
//   steps: [{ name, state }], state "done", "now" or "todo". hue: the project's; null draws it quiet.
//   waiting: the agent needs you, so the step it is on takes the star. words: the step's name after
//   the line, for a place with room (a pane header); without it the line is small.
//   wide: a line that many px long with larger marks, for a list with room (the home view).
//   says: the tooltip, for steps that are not an agent's own.
export function stepLine(t, steps, { hue = null, waiting = false, words = false, wide = 0, says = null } = {}) {
  const own = look(t);
  if (!own || !Array.isArray(steps) || steps.length < 2) return null;
  const quiet = t.dim + "80"; // faint, so the steps done stand out
  const color = hue ?? t.muted ?? t.dim;
  const done = steps.filter((s) => s.state === "done").length;
  // Steps can finish out of order: the line is how many are done, not which.
  const now = steps.find((s) => s.state === "now") ?? steps.find((s) => s.state === "todo") ?? null;
  const big = words || wide > 0;
  const dot = big ? 6 : 4;
  const tall = wide ? 18 : words ? 12 : 8;
  const mark = wide ? 16 : 12; // the star
  const ring = wide ? 10 : dot + 2;
  const each = steps.length <= STEP_DOTS;
  const width = wide || (words ? Math.min(20 * (steps.length - 1), 120) + dot : 40);
  // Where step i's dot starts.
  const at = (i) => Math.round((i * (width - dot)) / (steps.length - 1));
  const place = (el, x, size) => el.absolute().left(x - (size - dot) / 2).top((tall - size) / 2);
  const spot = Math.min(done, steps.length - 1);
  const dots = each ? steps.map((_s, i) => i) : [];
  const line = div().relative().w(width).h(tall).flex_none()
    .child(div().absolute().left(0).top(tall / 2 - 1).w(width).h(1).bg(t.dim + "4d"))
    .when(spot > 0, (el) => el.child(div().absolute().left(0).top(tall / 2 - 1).w(at(spot) + dot / 2).h(2).bg(color)))
    .children(dots.filter((i) => i !== done || !now).map((i) => place(div().size(dot).rounded(RADIUS.pill).bg(i < done ? color : quiet), at(i), dot)))
    .when(Boolean(now), (el) => el.child(waiting && big
      ? place(star(own.needs, mark), at(spot), mark)
      : place(div().size(ring).rounded(RADIUS.pill).border(big ? 2 : 1).border_color(color).bg(t.background), at(spot), ring)));
  const tip = says ?? [`${done} of ${steps.length} steps done`, now && `${now.state === "now" ? "On" : "Next"}: ${now.name}`].filter(Boolean).join(" · ");
  const label = now ? now.name : "All done";
  // In a header the box may grow to the line, its name (7 px a letter, a little over) and the 4 px at
  // each end that keep the star, wider than a dot, from being cut.
  return div().flex().items_center().gap(8).min_w(0).tooltip(tip).child(line)
    .when(words, (el) => el.px(4).max_w(width + 16 + Math.min(180, label.length * 7))
      .child(div().min_w(0).truncate().text_size(TEXT.meta).text_color(waiting ? own.needs : t.muted).child(label)));
}

// The same steps with each one's name under its mark, for a pane header with the room: at most
// `room` of them, around the one it is on. Null as `stepLine` is.
export function namedSteps(t, steps, room, { hue = null, waiting = false } = {}) {
  const own = look(t);
  if (!own || !Array.isArray(steps) || steps.length < 2) return null;
  const color = hue ?? t.muted ?? t.dim, faint = t.dim + "4d";
  const on = steps.findIndex((s) => s.state === "now"), at = on >= 0 ? on : steps.findIndex((s) => s.state !== "done");
  // The one it is on sits second from the end, so what comes next still shows.
  const end = Math.min(steps.length, Math.max(room, (at < 0 ? steps.length : at) + 2));
  const shown = steps.slice(Math.max(0, end - room), end);
  const now = shown.find((s) => s.state === "now") ?? shown.find((s) => s.state === "todo") ?? null;
  const reached = (s) => s.state === "done" || s === now;
  const half = (on) => div().flex_1().h(2).bg(on ? color : faint);
  const mark = (s) => s === now
    ? waiting ? star(own.needs, 14) : div().size(10).flex_none().rounded(RADIUS.pill).border(2).border_color(color).bg(t.background)
    : s.state === "done" ? div().size(8).flex_none().rounded(RADIUS.pill).bg(color)
      : div().size(8).flex_none().rounded(RADIUS.pill).border(1.5).border_color(t.dim + "80");
  const done = steps.filter((s) => s.state === "done").length;
  return div().flex().min_w(0).tooltip([`${done} of ${steps.length} steps done`, now && `${now.state === "now" ? "On" : "Next"}: ${now.name}`].filter(Boolean).join(" · ")).children(shown.map((s, i) => div()
    .flex().flex_col().flex_1().min_w(0).max_w(96)
    .child(div().flex().items_center().w_full().h(14)
      .child(i > 0 ? half(reached(s)) : div().flex_1())
      .child(mark(s))
      .child(i < shown.length - 1 ? half(s.state === "done") : div().flex_1()))
    .child(div().w_full().px(4).text_center().truncate().text_size(TEXT.meta)
      .text_color(s === now ? waiting ? own.needs : t.foreground : t.dim).child(s.name))));
}
