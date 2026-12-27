// FORK(astrolabe-cost): the Usage pane when the theme names the look's colors (parts.js look): the
// rate-limit window as a dial, a thick ring for what is used against a thin one for the time gone,
// then today's spend and a row per agent. It draws what main.js hands it and runs only the callbacks
// it is given. The rim is a picture (window.svg); everything that changes is drawn here.

import { Background, PathBuilder, div, image } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { DASH, PACE_WARN, money, percent } from "./cost.js";
import { mix, polar, strokes } from "./draw.js";
import { HEADLINE, look, spaceHue, star } from "./parts.js";
import { plain } from "./actions.js";
import { TEXT, RADIUS, lift, sink, widthFits } from "./tokens.js";
import { hourMarks, windowOf, windowWords } from "./window.js";

const { arc, disc } = strokes(PathBuilder);
const paint = (path, fill) => globalThis.window.paint_path(path, fill).absolute().top(0).left(0).size_full();
// The rim's own ink: its colors are the picture's in every theme, so its marks are too.
const RIM_INK = "#17122a";
// From `wide` the dial sits beside the numbers; under it, above them. With less than 500 px for the
// table, which is under `roomy`, or `roomyWide` with the dial beside it, a row's program and helpers
// go beneath its name. Under `padded` the pane's sides are half as deep.
export const COST_CUTS = Object.freeze({ padded: 420, roomy: 564, wide: 860, roomyWide: 1012 });
export const costPad = (fits) => (fits.padded ? 32 : 16);

// The five-hour window on the face, `size` px wide: what is used, and where in it now is.
//   limit: cost.js pace, or null.
export function windowDial(t, limit, now, size) {
  const own = look(t);
  const k = size / 460, cx = 230 * k, cy = 262 * k;
  const at = windowOf(limit, now);
  const pct = limit?.pct ?? null;
  const used = pct !== null && pct >= PACE_WARN ? t.blocked : t.working;
  const face = t.dial1 ?? t.surface;
  const faint = (part) => mix(own.hues[1], face, part);
  const line = 14 * k;
  const cap = (deg) => { const [x, y] = polar(cx, cy, 126 * k, deg); return div().absolute().left(x - line / 2).top(y - line / 2).size(line).rounded(RADIUS.pill).bg(used); };
  const sweep = pct === null ? 0 : pct * 3.6;
  const [sx, sy] = polar(cx, cy, 146 * k, (at?.gone ?? 0) * 360);
  const digits = 20 * k;
  return div().id("cost-dial").relative().flex_none().w(size).h(466 * k)
    .child(image("mods/astrolabe-cost/window.svg").absolute().top(0).left(0).w(size).h(466 * k))
    .child(paint(disc(cx, cy, 169 * k), Background.linear_gradient(135, face, t.dial2 ?? t.canvas)))
    .children(at ? hourMarks(at.start).flatMap(({ deg, label }) => {
      const [x, y] = polar(cx, cy, 189 * k, deg);
      return [
        paint(PathBuilder.stroke(2 * k).move_to(...polar(cx, cy, 173 * k, deg)).line_to(...polar(cx, cy, 180 * k, deg)).build(), RIM_INK),
        div().absolute().left(x - 14 * k).top(y - 10 * k).w(28 * k).h(20 * k).flex().items_center().justify_center().font_family(HEADLINE.face).text_size(digits).line_height(`${20 * k}px`).text_color(RIM_INK).child(label),
      ];
    }) : [])
    // The two rings: time gone outside, thin, and use inside, thick.
    .child(paint(arc(cx, cy, 146 * k, 0, 360, 3 * k), faint(0.3)))
    .when(Boolean(at), (el) => el.child(paint(arc(cx, cy, 146 * k, 0, at.gone * 360, 3 * k), t.dim)))
    .child(paint(arc(cx, cy, 126 * k, 0, 360, line), faint(0.22)))
    .when(sweep > 0, (el) => el.child(paint(arc(cx, cy, 126 * k, 0, sweep, line), used)).when(sweep < 360, (el) => el.child(cap(0)).child(cap(sweep))))
    .when(Boolean(at), (el) => el.child(div().absolute().left(sx - 14 * k).top(sy - 14 * k).child(star(own.needs, 28 * k))))
    .child(v_flex().id("cost-used").absolute().left(cx - 110 * k).top(cy - 60 * k).w(220 * k).h(120 * k).items_center().justify_center()
      .child(div().when(pct !== null, (el) => el.font_family(HEADLINE.face)).text_size(58 * k).line_height(`${66 * k}px`).text_color(t.foreground).child(percent(pct)))
      .child(div().text_size(TEXT.meta).text_color(t.foreground).child(pct === null ? "no limit reported" : "used of this window")));
}

// The agents that report nothing, in a line under the rows.
//   quiet: { words, label, press(cx) }.
export const quietRow = (t, { words, label, press }) => h_flex().id("cost-quiet").min_h(38).gap(8).items_center().text_size(TEXT.meta).text_color(t.dim)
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
    .child(windowDial(t, limit, now, size))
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
    return h_flex().id(`cost-row-${r.address}`).min_h(38).px(8).py(roomy ? 0 : 8).gap(12).items_center().rounded(RADIUS.control)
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
