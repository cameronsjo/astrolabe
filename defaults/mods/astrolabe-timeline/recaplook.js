// FORK(session-timeline): the Timeline pane's two rows at the top and how its Recap page looks. The
// recap is a model's summary and the list is what was really asked, so the summary sits on a card in
// a color of its own; the rest is as plain as any other pane (Cameron, 2026-12-27: violet from edge to
// edge "just feels off"). It draws what main.js hands it and runs only the callbacks it is given.

import { div, svg } from "gpui-kit";
import { TextView, h_flex, v_flex } from "gpui-base";
import { linked, madeAt, parts, unlinked } from "./timeline.js";
import { HEADLINE, look, star } from "./parts.js";
import { mix } from "./draw.js";
import { reach } from "./actions.js";
import { headRow, toolButton, toolRow, topTab } from "./toolbar.js";
import { TEXT, RADIUS } from "./tokens.js";

const STAR = "mods/astrolabe-agents/star.svg";
const LIST = "mods/astrolabe-timeline/timeline.svg";
// A lead longer than this is too much for the display face.
const HEADLINE_CHARS = 140;

// The theme on the summary's card: its own ground, and the quiet colors mixed over that. `selection` is
// the look's own violet; a theme without the look may pick any color for its selection, so there the
// violet comes from the terminal's, thinned.
export function cardTheme(t) {
  const ground = t.surface ?? t.background;
  const own = mix(look(t) ? t.selection : t.ansi5, ground, look(t) ? 0.75 : 0.22);
  return { ...t, background: own, dim: mix(t.foreground, own, 0.8) };
}

// The first row: the two tabs, small and round like any other pane's.
//   state: the recap run's ("busy", "failed" or ""), told on its tab so it shows from the other one. pick(tab, cx).
export function tabBar(t, { tab, state, pick }) {
  const one = (id, icon, words) => {
    const on = tab === id;
    const face = topTab(t, `timeline-tab-${id}`, on).px(12);
    const says = h_flex().min_w(0).gap(8).items_center()
      .child(svg(icon).size(14).flex_none().text_color(id === "recap" ? t.hue2 ?? t.ansi5 : on ? t.foreground : t.dim)).child(words);
    return on ? face.child(says) : reach(face.cursor_pointer().on_click((_e, cx) => pick(id, cx)), t, `timeline-tab-${id}`, says);
  };
  return headRow(t, "timeline-tabs").items_end()
    .child(one("recap", STAR, state === "busy" ? "Recapping" : state === "failed" ? "Recap failed" : "Recap")).child(one("timeline", LIST, "Timeline"));
}

// The second row on Recap: how much has been asked since on the left, the full text and the run on the right.
//   since: the native count of asks after the recap. button(): the run's, or null; built here, after Full recap, since Tab goes in the order things are built. openFull: null with no recap yet.
export function recapBar(t, { since, button, openFull }) {
  const full = openFull && reach(toolButton(t, "timeline-recap-open", false).on_click(() => openFull()), t, "timeline-recap-open", "Full recap", true);
  return toolRow(t, "timeline-since")
    .child(div().flex_1().min_w(0).truncate().text_color(t.dim).child(since))
    .children([full, button()].filter(Boolean));
}

// The Recap page under those rows: on the card the lead as a headline and what waits on the person, then
// the rest by label. With no recap yet the card says what one is.
//   line: a stopped or failed run, or null.
export function recapPage(t, { record, name, now, offset, line, openLink }) {
  const c = cardTheme(t);
  const text = (id, words) => div().id(id).flex_1().min_w(0).text_size(TEXT.body)
    .child(TextView.markdown(`${id}-text`, linked(words)).raw_html(false).selectable(true).on_link_click((url) => openLink(url)));
  const card = v_flex().id("timeline-card").flex_none().p(16).gap(16).rounded(RADIUS.card).bg(c.background);
  const page = v_flex().id("timeline-recap").flex_1().min_h(0).p(16).gap(12).overflow_y_scrollbar()
    .when(line !== null, (el) => el.child(div().flex_none().p(12).rounded(RADIUS.card).bg(t.chrome ?? t.background).child(line)));
  const head = (words) => {
    const big = Array.from(words).length <= HEADLINE_CHARS;
    return div().flex_none().child(words)
      .when(big, (el) => el.font_family(HEADLINE.face).text_size(TEXT.display).line_height("38px"))
      .when(!big, (el) => el.text_size(TEXT.title).font_semibold());
  };
  if (!record) {
    return page.child(card
      .child(head("No recap yet"))
      .child(div().text_size(TEXT.body).text_color(c.dim).child("A recap is a short summary Claude writes: where this session stands, what waits on you, and what happened along the way.")));
  }
  const { waiting, rows } = parts(record.items);
  const meta = [`Recap${record.by ? ` by ${record.by}` : ""}, ${madeAt(record.at, now, offset)}`, name].filter(Boolean).join(" · ");
  return page
    .child(card
      .child(v_flex().flex_none().gap(8).child(head(unlinked(record.lead))).child(div().truncate().text_size(TEXT.meta).text_color(c.dim).child(meta)))
      .when(waiting.length > 0, (el) => el.child(v_flex().id("timeline-waiting").flex_none().gap(8)
        .child(div().text_size(TEXT.body).font_semibold().child("Waiting on you"))
        .children(waiting.map((w, i) => h_flex().id(`timeline-waiting-${i}`).gap(8).items_start()
          .child(div().flex_none().pt(2).child(star(look(t)?.needs ?? t.accent))).child(text(`timeline-wait-${i}`, w)))))))
    .when(rows.length > 0, (el) => el.child(v_flex().id("timeline-rows").flex_none()
      .children(rows.map((r, i) => h_flex().id(`timeline-row-${i}`).py(12).gap(12).items_start().when(i > 0, (el) => el.border_t(1).border_color(t.border))
        .when(Boolean(r.label), (el) => el.child(div().w(96).flex_none().text_size(TEXT.body).font_medium().text_color(t.hue2 ?? t.muted).child(r.label)))
        .child(text(`timeline-row-${i}-says`, r.text))))));
}
