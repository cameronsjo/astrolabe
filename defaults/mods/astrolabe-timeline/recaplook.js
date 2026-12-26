// FORK(session-timeline): how the Timeline pane's two tabs and its Recap page look. The recap is a
// model's summary and the list is what was really asked, so the page wears a color of its own from
// edge to edge: nobody should have to read a word to know which one they are on. It draws what
// main.js hands it and runs only the callbacks it is given.

import { Background, PathBuilder, div, svg } from "gpui-kit";
import { TextView, h_flex, v_flex } from "gpui-base";
import { linked, madeAt, parts, unlinked } from "./timeline.js";
import { HEADLINE, look, star } from "./parts.js";
import { mix } from "./draw.js";
import { reach } from "./actions.js";
import { TEXT, RADIUS, dim, dimMore, lift, sink } from "./tokens.js";

const STAR = "mods/astrolabe-agents/star.svg";
const LIST = "mods/astrolabe-timeline/timeline.svg";
// A lead longer than this is too much for the display face.
const HEADLINE_CHARS = 140;
const RECT = () => PathBuilder.fill().move_to("0%", "0%").line_to("100%", "0%").line_to("100%", "100%").line_to("0%", "100%").close().build();

// The theme as the Recap page draws it: its own ground, and the quiet colors mixed over that, so
// the shared buttons sit on it too. `selection` is the look's own violet; a theme without the look
// may pick any color for its selection, so there the violet comes from the terminal's, thinned.
export function recapTheme(t) {
  const ground = t.surface ?? t.background;
  const top = look(t) ? t.selection : mix(t.ansi5, ground, 0.25);
  const over = (k) => mix(t.foreground, top, k);
  return {
    ...t, background: top, low: mix(top, ground, 0.35),
    strip: over(0.1), raised: over(0.24), hover: over(0.32), border: over(0.22), dim: over(0.8), muted: over(0.88),
    label: mix(t.hue2 ?? t.ansi5, t.foreground, 0.5),
  };
}

// The two tabs. The one shown has the page's ground and no line under it, so they read as one piece.
//   state: the recap run's ("busy", "failed" or ""), told on its tab so it shows from the other one. pick(tab, cx).
export function tabBar(t, { tab, state, pick }) {
  const one = (id, icon, words) => {
    const on = tab === id;
    const cell = div().flex_1().h_full().min_w(0).text_size(TEXT.title);
    const face = h_flex().id(`timeline-tab-${id}`).size_full().min_w(0).items_center().justify_center();
    const says = h_flex().min_w(0).gap(8).items_center().child(svg(icon).size(16).flex_none().text_color(on ? t.foreground : t.dim)).child(words);
    if (on) return cell.font_semibold().text_color(t.foreground).child(face.child(says));
    // Tab gets to it. The ring is drawn on the face, so the cell keeps its width and its line.
    return cell.font_medium().text_color(t.dim).bg(t.chrome).border_b(1).border_color(t.border)
      .child(reach(face.cursor_pointer().hover(lift(t)).active(sink).on_click((_e, cx) => pick(id, cx)), t, `timeline-tab-${id}`, says));
  };
  return h_flex().id("timeline-tabs").flex_none().w_full().h(48)
    .child(one("recap", STAR, state === "busy" ? "Recapping" : state === "failed" ? "Recap failed" : "Recap")).child(one("timeline", LIST, "Timeline"));
}

// The Recap page: the lead as a headline, what waits on the person, the rest by label, and how much
// has been asked since. With no recap yet it says what one is, and has the button that makes it.
//   t: recapTheme's. since: the native count of asks after it. line: a stopped or failed run, or null.
export function recapPage(t, { bar, record, name, now, offset, since, button, line, openFull, openLink }) {
  const text = (id, words) => div().id(id).flex_1().min_w(0).text_size(TEXT.body)
    .child(TextView.markdown(`${id}-text`, linked(words)).raw_html(false).selectable(true).on_link_click((url) => openLink(url)));
  const strip = v_flex().id("timeline-since").flex_none().p(12).gap(8).rounded(RADIUS.card).bg(t.strip)
    .child(h_flex().gap(12).items_center()
      .child(div().flex_1().min_w(0).text_size(TEXT.body).child(since))
      .when(button !== null, (el) => el.child(button)))
    .when(line !== null, (el) => el.child(line));
  const body = v_flex().id("timeline-recap").flex_1().min_h(0).px(24).pt(24).pb(24).gap(16).overflow_y_scrollbar();
  const page = v_flex().id("timeline-recap-page").relative().size_full().min_h(0).overflow_hidden()
    .child(globalThis.window.paint_path(RECT(), Background.linear_gradient(180, t.background, t.low)).absolute().top(0).left(0).size_full())
    .child(bar);
  const head = (words) => {
    const big = Array.from(words).length <= HEADLINE_CHARS;
    return div().flex_none().child(words)
      .when(big, (el) => el.font_family(HEADLINE.face).text_size(TEXT.display).line_height("38px"))
      .when(!big, (el) => el.text_size(TEXT.title).font_semibold());
  };
  if (!record) {
    return page.child(body
      .child(head("No recap yet"))
      .child(div().text_size(TEXT.body).text_color(t.dim).child("A recap is a short summary Claude writes: where this session stands, what waits on you, and what happened along the way."))
      .child(strip));
  }
  const { waiting, rows } = parts(record.items);
  const meta = [`Recap${record.by ? ` by ${record.by}` : ""}, ${madeAt(record.at, now, offset)}`, name].filter(Boolean).join(" · ");
  return page.child(body
    .child(v_flex().flex_none().gap(8).child(head(unlinked(record.lead))).child(div().truncate().text_size(TEXT.meta).text_color(t.dim).child(meta)))
    .when(waiting.length > 0, (el) => el.child(v_flex().id("timeline-waiting").flex_none().gap(8)
      .child(div().text_size(TEXT.body).font_semibold().child("Waiting on you"))
      .children(waiting.map((w, i) => h_flex().id(`timeline-waiting-${i}`).gap(8).items_start()
        .child(div().flex_none().pt(2).child(star(look(t)?.needs ?? t.accent))).child(text(`timeline-wait-${i}`, w))))))
    .when(rows.length > 0, (el) => el.child(v_flex().id("timeline-rows").flex_none()
      .children(rows.map((r, i) => h_flex().id(`timeline-row-${i}`).py(12).gap(12).items_start().border_t(1).border_color(t.border)
        .when(Boolean(r.label), (el) => el.child(div().w(96).flex_none().text_size(TEXT.body).font_semibold().text_color(t.label).child(r.label)))
        .child(text(`timeline-row-${i}-says`, r.text))))))
    .child(strip)
    .child(div().id("timeline-recap-open").flex_none().text_size(TEXT.meta).text_color(t.muted).underline().cursor_pointer().hover(dim).active(dimMore)
      .on_click(() => openFull()).child("Open full recap")));
}
