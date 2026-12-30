// FORK(astrolabe-cost): the Usage pane when the theme names the look's colors (parts.js look): the
// rate-limit window as one night, a star crossing the sky as its time goes over an arc for what is
// used, then today's spend and a row per agent. It draws what main.js hands it and runs only the
// callbacks it is given.

import { Background, PathBuilder, div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { DASH, PACE_WARN, clock, money, percent } from "astrolabe/cost.js";
import { mix, polar, strokes } from "astrolabe/draw.js";
import { HEADLINE, look, spaceHue, star } from "astrolabe/parts.js";
import { plain } from "astrolabe/actions.js";
import { TEXT, RADIUS, corner, lift, sink, tall, widthFits } from "astrolabe/tokens.js";
import { hourMarks, windowOf, windowWords } from "./window.js";

const { arc } = strokes(PathBuilder);
const paint = (path, fill) => globalThis.window.paint_path(path, fill).absolute().top(0).left(0).size_full();
// From `wide` the window sits beside the numbers; under it, above them. With less than 500 px for the
// table, which is under `roomy`, or `roomyWide` with the window beside it, a row's program and helpers
// go beneath its name. Under `padded` the pane's sides are half as deep.
export const COST_CUTS = Object.freeze({ padded: 420, roomy: 564, wide: 860, roomyWide: 1012 });
export const costPad = (fits) => (fits.padded ? 32 : 16);

// The window's sky: [x, y, size, opacity], in px of a picture 400 wide.
const STARS = [
  [15, 25, 2, 0.7], [22, 43, 1, 0.7], [87, 34, 1, 0.7], [62, 50, 2, 0.35], [208, 45, 1, 0.7], [226, 44, 2, 0.5], [237, 64, 1, 0.7], [330, 83, 2, 0.5],
  [28, 115, 2, 0.7], [45, 110, 2, 0.35], [383, 28, 2, 0.5], [298, 22, 1, 0.7], [147, 18, 2, 0.35], [364, 128, 1, 0.7], [378, 176, 2, 0.35], [17, 190, 1, 0.7],
];
const HEIGHT = 340 / 400;

// The five-hour window as one night, `size` px wide: the star crosses the sky as time goes, and the
// thick arc under its path is what is used.
//   limit: cost.js pace, or null.
export function windowSky(t, limit, now, size) {
  const own = look(t);
  const k = size / 400, cx = 200 * k, cy = 254 * k, high = size * HEIGHT, r = corner(RADIUS.card);
  const at = windowOf(limit, now);
  const pct = limit?.pct ?? null;
  const used = pct !== null && pct >= PACE_WARN ? t.blocked : t.working;
  const low = t.sky2 ?? t.canvas;
  // Both arcs run from the left horizon over the top to the right one.
  const deg = (part) => -90 + Math.max(0, Math.min(1, part)) * 180;
  const path = 158 * k, thick = 126 * k, line = 14 * k;
  const ends = (part, color) => { const [x, y] = polar(cx, cy, thick, deg(part)); return div().absolute().left(x - line / 2).top(y - line / 2).size(line).rounded(RADIUS.pill).bg(color); };
  const band = (part, color) => [paint(arc(cx, cy, thick, deg(0), deg(part), line), color), ends(0, color), ends(part, color)];
  const [sx, sy] = polar(cx, cy, path, deg(at?.gone ?? 0));
  const words = (x, y, text) => div().absolute().left(Math.max(10, Math.min(size - 10, x)) - 20).top(y - 8).w(40).h(16).flex().items_center().justify_center().text_size(TEXT.meta).text_color(t.dim).child(text);
  const card = PathBuilder.fill().move_to(r, 0).line_to(size - r, 0).arc_to(r, r, 0, false, true, size, r).line_to(size, high - r).arc_to(r, r, 0, false, true, size - r, high)
    .line_to(r, high).arc_to(r, r, 0, false, true, 0, high - r).line_to(0, r).arc_to(r, r, 0, false, true, r, 0).close().build();
  const hill = PathBuilder.fill().move_to(0, 288 * k).cubic_bezier_to(256 * k, 288 * k, 88 * k, 270 * k, 176 * k, 304 * k).cubic_bezier_to(size, 288 * k, 304 * k, 278 * k, 360 * k, 280 * k)
    .line_to(size, high - r).arc_to(r, r, 0, false, true, size - r, high).line_to(r, high).arc_to(r, r, 0, false, true, 0, high - r).close().build();
  return div().id("cost-window").relative().flex_none().w(size).h(high)
    .child(paint(card, Background.linear_gradient(180, t.sky1 ?? t.canvas, low)))
    .children(STARS.map(([x, y, d, o]) => div().absolute().left(x * k).top(y * k).size(d).rounded(RADIUS.pill).bg(t.star ?? t.foreground).opacity(o)))
    .child(paint(hill, t.canvas))
    // Time: the star's path, brighter where it has been, with the hours along it.
    .child(paint(arc(cx, cy, path, deg(0), deg(1), 1.5 * k), mix(t.dim, low, 0.45)))
    .children(band(1, mix(t.dim, low, 0.16)))
    .children(at ? [
      paint(arc(cx, cy, path, deg(0), deg(at.gone), 2.5 * k), t.dim),
      ...hourMarks(at.start).flatMap(({ at: part, label }) => {
        const [x, y] = polar(cx, cy, path, deg(part));
        return [
          div().absolute().left(x - 2.5 * k).top(y - 2.5 * k).size(5 * k).rounded(RADIUS.pill).bg(t.dim),
          // The star would cover the hour it stands at.
          ...(Math.abs(part - at.gone) * Math.PI * path < 24 ? [] : [words(...polar(cx, cy, path + 8 * k + 12, deg(part)), label)]),
        ];
      }),
    ] : [])
    .children(pct !== null && pct > 0 ? band(pct / 100, used) : [])
    .when(Boolean(at), (el) => el
      .child(div().absolute().left(sx - 20 * k).top(sy - 20 * k).size(40 * k).rounded(RADIUS.pill).bg(own.needs + "24"))
      .child(div().absolute().left(sx - 15 * k).top(sy - 15 * k).child(star(own.needs, 30 * k)))
      .child(h_flex().absolute().left(16 * k).right(16 * k).top(308 * k).h(20 * k).items_center().justify_between().text_size(TEXT.meta).text_color(t.dim).child(clock(at.start)).child(clock(limit.reset))))
    .child(v_flex().id("cost-used").absolute().left(cx - 110 * k).top(cy - 96 * k).w(220 * k).h(96 * k).items_center().justify_center()
      .child(div().when(pct !== null, (el) => el.font_family(HEADLINE.face)).text_size(58 * k).line_height(`${66 * k}px`).text_color(t.foreground).child(percent(pct)))
      .child(div().whitespace_nowrap().text_size(TEXT.meta).text_color(t.foreground).child(pct === null ? "no limit reported" : "used of this window")));
}

// The agents that report nothing, in a line under the rows.
//   quiet: { words, label, press(cx) }.
export const quietRow = (t, { words, label, press }) => h_flex().id("cost-quiet").min_h(tall(38)).gap(8).items_center().text_size(TEXT.meta).text_color(t.dim)
  .child(div().min_w(0).child(words)).child(plain(t, "cost-quiet-show", label, (_e, cx) => press(cx), true, true).text_color(t.foreground));

// The whole pane.
//   width: the pane's, in layout px. fits: widthFits of COST_CUTS. limit: cost.js pace. rows: main.js sessions. spend, yesterday, line: dollars or null. input: the
//   daily line's field, typing: whether it has the keyboard. colors: shared "space.colors". go(pane): a click on an agent's row. quiet: main.js's quietLine.
//   history: main.js's drawHistory, across the pane under everything else.
export function costLook(t, { width, fits = widthFits(width, COST_CUTS), now, limit, rows, spend, yesterday, line, input, typing, colors, go, quiet, history }) {
  const { wide } = fits, roomy = wide ? fits.roomyWide : fits.roomy, pad = costPad(fits);
  const size = wide ? 400 : Math.max(200, Math.min(360, width - pad * 2));
  const at = windowOf(limit, now);
  const harness = limit?.terminal?.program?.name;
  const key = (color, words) => h_flex().gap(12).items_center().child(div().w(22).h(4).flex_none().rounded(RADIUS.pill).bg(color)).child(div().min_w(0).truncate().child(words));
  const left = v_flex().flex_none().w(size).max_w_full()
    .child(windowSky(t, limit, now, size))
    .child(v_flex().id("cost-pace").pt(12).pl(8).gap(8).text_size(TEXT.body)
      .when(Boolean(limit), (el) => el.child(key(limit.pct >= PACE_WARN ? t.blocked : t.working, [`Usage, ${percent(limit.pct)}`, harness].filter(Boolean).join(" · "))))
      .when(Boolean(at), (el) => el.child(key(t.dim, `Time, ${percent(at.gone * 100)}`)))
      .child(div().pt(2).text_color(t.dim).child(windowWords(limit, now))));

  const over = line !== null && spend !== null && spend >= line;
  const bar = (id, part, color, h) => div().id(id).flex_1().h(h).rounded(RADIUS.pill).bg(t.border)
    .child(div().h(h).rounded(RADIUS.pill).bg(color).w(`${Math.max(0, Math.min(100, part))}%`));
  // Today's sum is in the pane's top row (main.js).
  const head = v_flex()
    .when(line !== null, (el) => el.child(h_flex().px(8).pb(4).child(bar("cost-spend-bar", ((spend ?? 0) / line) * 100, over ? t.blocked : t.working, 8))))
    .child(h_flex().px(8).gap(8).items_center().text_color(t.dim).child(div().flex_1().min_w(0).truncate().child(yesterday === null ? "" : `Yesterday ${money(yesterday)}`)).child("Warn me at")
      .child(h_flex().h(30).w(76).px(8).gap(2).items_center().rounded(RADIUS.control).border_1().border_color(typing ? t.ring : t.input).text_color(t.foreground).child("$").child(div().flex_1().min_w(0).child(input))));

  const right = (w, child) => div().w(w).flex_none().flex().justify_end().child(child);
  const names = h_flex().h(30).px(8).gap(12).items_center().text_color(t.dim)
    .child(div().flex_1().min_w(80).child("Agent")).when(roomy, (el) => el.child(div().w(92).flex_none().child("Runs on")))
    .child(div().w("36%").min_w(100).flex_shrink(1).child("Context used")).child(right(64, "Today")).when(roomy, (el) => el.child(right(56, "Helpers")));
  const helpers = (n) => `${n} helper${n === 1 ? "" : "s"}`;
  const row = (r) => {
    const full = r.context !== null && r.context >= PACE_WARN;
    return h_flex().id(`cost-row-${r.address}`).min_h(tall(38)).px(8).py(roomy ? 0 : 8).gap(12).items_center().rounded(RADIUS.control)
      .when(Boolean(r.pane), (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click(() => go(r.pane)))
      .child(v_flex().flex_1().min_w(80)
        .child(div().id(`cost-name-${r.address}`).truncate().font_medium().text_color(t.foreground).child(r.name))
        .when(!roomy, (el) => el.child(div().truncate().text_size(TEXT.meta).text_color(t.dim).child([r.harness, r.helpers > 0 && helpers(r.helpers)].filter(Boolean).join(" · ")))))
      .when(roomy, (el) => el.child(div().w(92).flex_none().truncate().text_color(t.dim).child(r.harness)))
      .child(h_flex().w("36%").min_w(100).flex_shrink(1).gap(12).items_center()
        .child(r.context === null ? div().flex_1().text_color(t.dim).child(DASH) : bar(`cost-ctx-${r.address}`, r.context, full ? t.blocked : spaceHue(t, r.space, colors) ?? t.working, 5))
        .when(r.context !== null, (el) => el.child(div().w(38).flex_none().when(full, (el) => el.font_semibold().text_color(t.blocked)).child(percent(r.context)))))
      .child(right(64, money(r.spend)))
      .when(roomy, (el) => el.child(right(56, r.helpers > 0 ? String(r.helpers) : "").text_color(t.dim)));
  };
  const numbers = v_flex().min_w(0).when(wide, (el) => el.flex_1()).when(!wide, (el) => el.w_full())
    .child(head)
    .child(v_flex().pt(16).children(rows.length ? [names, ...rows.map(row)] : [])
      .children(quiet ? [quietRow(t, quiet).px(8)] : [])
      .when(rows.length === 0 && !quiet, (el) => el.child(div().id("cost-empty").px(8).py(12).text_color(t.dim).child("No agents running."))));

  return v_flex().id("cost-pane").flex_1().min_h(0).bg(t.background).text_size(TEXT.body).text_color(t.foreground).overflow_y_scrollbar()
    .child((wide ? h_flex().items_start().gap(48) : v_flex().items_center().gap(24)).w_full().px(pad).pt(24).pb(24).child(left).child(numbers))
    .when(Boolean(history), (el) => el.child(history));
}
