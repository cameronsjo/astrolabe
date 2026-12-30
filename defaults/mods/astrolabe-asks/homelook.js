// FORK(astrolabe-home): the home view when the theme names the look's colors (parts.js look): what
// needs you first, every project's agents with their step lines, and the same agents as constellations
// in the sky, with the corgi. It draws what homeview.js hands it and runs only the callbacks it is given.
// The lists of what needs you come drawn (tray.js home). The corgi is a picture (corgi.svg); everything that changes is drawn here.

import { Background, PathBuilder, div, image } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { TEXT, RADIUS, tall, brighten, dim, dimMore, lift, sink } from "astrolabe/tokens.js";
import { HEADLINE, look, spaceHue, star, statusMark, stepLine } from "astrolabe/parts.js";
import { NAME_W, STARS, doing, headline, place, split } from "./constellations.js";

const ART = "mods/astrolabe-asks";
const paint = (path, fill) => globalThis.window.paint_path(path, fill).absolute().top(0).left(0).size_full();
const RECT = () => PathBuilder.fill().move_to("0%", "0%").line_to("100%", "0%").line_to("100%", "100%").line_to("0%", "100%").close().build();
// The ground: a low hill across the foot.
const HILL = () => PathBuilder.fill().move_to("0%", "46%").cubic_bezier_to("64%", "26%", "22%", "0%", "44%", "58%").cubic_bezier_to("100%", "30%", "76%", "8%", "90%", "8%").line_to("100%", "100%").line_to("0%", "100%").close().build();

// Behind everything: the sky from its top color to its low one, the stars, the hill.
function sky(t) {
  return div().id("home-sky").absolute().top(0).left(0).size_full().overflow_hidden()
    .child(paint(RECT(), Background.linear_gradient(180, t.sky1 ?? t.canvas, t.sky2 ?? t.canvas)))
    .children(STARS.map(([x, y, size, o], i) => div().id(`star-${i}`).absolute().left(`${x}%`).top(`${y}%`).size(size).rounded(RADIUS.pill).bg(t.star ?? t.foreground).opacity(o)))
    .child(div().absolute().left(0).bottom(0).w_full().h(96).child(paint(HILL(), t.canvas)));
}

// Px from the top and the foot of the sky that stay free of constellations: the corgi and the hill are at the foot.
const SKY_TOP = 40;
const SKY_FOOT = 150;

// A star's name when it needs no answer, or has no room for its own: under the pointer.
const SAYS = { blocked: "needs you", working: "working", done: "done", idle: "idle" };

// Each project's agents as a constellation, over a sky `width` by `height` px.
//   list: home.js cards (`agents` holds every one). hueOf(space): its project's color. act: as homeLook's.
export function constellations(t, { list, width, height, hueOf, act }) {
  const own = look(t);
  const cards = new Map(list.map((c) => [c.project.position, c]));
  const shapes = place(list.map((c) => ({ id: c.project.position, rows: c.agents })), width, Math.max(0, height - SKY_TOP - SKY_FOOT));
  const spot = (x, y, size) => div().absolute().left(x - size / 2).top(y - size / 2).size(size).rounded(RADIUS.pill);
  const drawn = (s) => {
    const { project, space } = cards.get(s.id), hue = hueOf(space?.id), key = `sky-${s.id}`;
    const agent = ({ row, x, y }) => {
      const loud = row.needs ? own.needs : row.status === "working" ? hue : null;
      return spot(x, y, row.needs ? 40 : 28).id(`${key}-${row.key}`).flex().items_center().justify_center().tooltip(`${row.name} · ${SAYS[row.status]}`)
        .when(Boolean(row.click), (el) => el.cursor_pointer().hover((h) => h.bg((loud ?? t.dim) + "33")).active(dimMore).on_click(() => act.go(row.click)))
        .when(Boolean(loud), (el) => el.child(div().absolute().top(row.needs ? 0 : 4).left(row.needs ? 0 : 4).size(row.needs ? 40 : 20).rounded(RADIUS.pill).bg(loud + (row.needs ? "21" : "2e"))))
        .child(row.needs ? star(own.needs, 30) : div().size(loud ? 10 : 7).rounded(RADIUS.pill).bg(loud ?? t.dim + "b3"));
    };
    return [
      ...s.lines.map(([x0, y0, x1, y1]) => paint(PathBuilder.stroke(1.2).move_to(x0, y0).line_to(x1, y1).build(), hue + "80")),
      ...s.stars.map(agent),
      ...s.stars.filter((a) => a.name !== null).map((a) => div().absolute().left(a.x - NAME_W / 2).top(a.name).w(NAME_W).truncate().text_center().text_size(TEXT.meta).font_semibold().text_color(t.foreground).child(a.row.name)),
      v_flex().id(key).absolute().left(s.left).top(s.words).max_w(s.room)
        .child(div().id(`${key}-name`).truncate().text_size(TEXT.body).font_semibold().text_color(hue).child(project.shownName ?? project.name)
          .when(project.openable, (el) => el.cursor_pointer().hover(dim).active(dimMore).on_click(() => act.openProject(project.name))))
        .child(div().truncate().text_size(TEXT.meta).text_color(t.dim).child(doing(cards.get(s.id).agents))),
    ];
  };
  return div().id("home-constellations").absolute().right(0).top(SKY_TOP).w(width).h(height - SKY_TOP - SKY_FOOT).children(shapes.flatMap(drawn));
}

// The whole view.
//   list: home.js cards, with `where` (folder or machine) and `ago` (its last session), as words. steps: shared "astrolabe.steps". waits(address): "4m" since it blocked, or "".
//   colors: shared "space.colors". stats: home.js stats. message: the projects file's error, or "".
//   needs: { n, unsure, els }: how many things are stopped on you, or why that can't be said, and the lists, drawn. scroll, focus, onKey: the list's scroll and keys.
//   web: the address and search field (webfield.js), drawn, or null.
//   act: { go(click), openProject(name), action(card, a), other(), reopen(), start() }. last: a last session no card shows, as words.
//   hovered: the project under the pointer. onHover(position, on).
export function homeLook(t, { width, height, list, needs, web, scroll, focus, onKey, stats, steps, colors, waits, message, last, act, hovered, onHover }) {
  const own = look(t);
  const room = split(width, height);
  const hueOf = (space) => (space ? spaceHue(t, space, colors) : null) ?? t.muted;
  const button = (id, label, onClick, gold = false) => div().id(id).flex_none().h(32).px(12).flex().items_center().rounded(RADIUS.control).text_size(TEXT.body).font_semibold().cursor_pointer()
    .when(gold, (el) => el.bg(own.fill).text_color(own.ink).hover(dim).active(dimMore))
    .when(!gold, (el) => el.border_1().border_color(t.input).text_color(t.foreground).hover(lift(t)).active(sink))
    .on_click((_e, cx) => { cx.stop_propagation(); onClick(); }).child(label);
  const link = (id, label, onClick) => div().id(id).flex_none().text_size(TEXT.meta).text_color(t.muted).cursor_pointer().hover(brighten(t)).active(dimMore)
    .on_click((_e, cx) => { cx.stop_propagation(); onClick(); }).child(label);
  const addressOf = (r) => (r.key.startsWith("agent-") ? r.key.slice(6) : null);

  const row = (c, r) => {
    const address = addressOf(r);
    const hue = hueOf(c.space?.id);
    const line = address ? stepLine(t, steps?.[address], { hue: r.status === "idle" ? null : hue, waiting: r.needs, wide: 192 }) : null;
    const wait = r.needs && address ? waits(address) : "";
    const quiet = r.status === "idle" || r.status === "done";
    return h_flex().id(`home-row-${c.project.position}-${r.key}`).h(tall(30)).mx(-8).px(8).gap(12).items_center().rounded(RADIUS.control).min_w(0)
      .when(Boolean(r.click), (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click(() => act.go(r.click)))
      .child(statusMark(t, { status: r.status }, { compact: true, hue }))
      .child(div().flex_1().min_w(0).truncate().text_size(TEXT.body).text_color(quiet ? t.muted : t.foreground).child(r.name))
      .when(Boolean(line), (el) => el.child(line))
      .child(div().flex_none().min_w(76).flex().justify_end().text_size(TEXT.meta).text_color(r.needs ? t.accent : t.dim)
        .child(r.needs ? (wait ? `waits ${wait}` : "waits") : r.meta || r.why || r.status));
  };

  const project = (c) => {
    const p = c.project;
    const problem = !p.openable ? (p.exists === false ? "Folder not found" : p.reason) : "";
    const where = [c.where, c.rows.length ? "" : c.ago || "nothing running"].filter(Boolean).join(" · ");
    // Its buttons come up under the pointer. With nothing running they are what the project offers, so they stay.
    const open = p.openable && (hovered === p.position || c.rows.length === 0);
    return v_flex().id(`home-card-${p.position}`).min_w(0).on_hover((on, cx) => onHover(p.position, on, cx))
      .child(h_flex().h(tall(28)).gap(12).items_center().min_w(0)
        .child(div().id(`home-card-${p.position}-head`).flex_none().max_w(220).truncate().text_size(TEXT.body).font_semibold().text_color(hueOf(c.space?.id)).child(p.shownName ?? p.name)
          .when(p.openable, (el) => el.cursor_pointer().hover(dim).active(dimMore).on_click(() => act.openProject(p.name))))
        .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(problem ? t.blocked : t.dim).child(problem || where))
        .when(open, (el) => el.children(c.actions.map((a) => link(`home-card-${p.position}-${a.id}`, a.label, () => act.action(c, a))))))
      .children(c.rows.map((r) => row(c, r)))
      .when(c.more > 0, (el) => el.child(div().h(24).text_size(TEXT.meta).text_color(t.dim).child(`+${c.more} more`)));
  };

  const startable = list.some((c) => c.actions.some((a) => a.id === "new"));
  // Each row of the lists is the scroll's own child, so the arrow keys can bring one into view: HOME_ABOVE (tray.js) of them stand above the lists.
  const left = v_flex().id("home-list").track_focus(focus).on_key_down(onKey).relative().w(room.list).max_w_full().h_full().min_h(0).pb(24).pl(24).pr(16).overflow_y_scrollbar().track_scroll(scroll)
    // The space on top is the first child's own, so scrolling to it shows that too.
    .child(h_flex().flex_none().pt(24).px(8).gap(16).items_center().min_w(0)
      .child(div().id("home-needs").flex_1().min_w(0).pb(4).truncate().font_family(HEADLINE.face).text_size(HEADLINE.size).line_height(`${HEADLINE.line}px`).text_color(t.foreground).child(needs.unsure || headline(needs.n)))
      .when(startable, (el) => el.child(button("home-new", "New agent", act.start))))
    // With no room for the sky the numbers sit here.
    .child(v_flex().flex_none().px(8).pb(8).text_size(TEXT.meta).text_color(t.dim)
      .when(needs.n > 0, (el) => el.child("Stopped until you answer."))
      .when(!room.sky, (el) => el.child([stats.agents, stats.spend && `${stats.spend} today`, stats.limit && `${stats.limit} of limit`].filter(Boolean).join(" · ")))
      .when(Boolean(web), (el) => el.child(div().pt(12).child(web))))
    .children(needs.els)
    .child(v_flex().id("home-projects").flex_none().px(8).pt(24).gap(8)
      .when(Boolean(message), (el) => el.child(div().id("first-open-message").text_size(TEXT.meta).text_color(t.blocked).child(message)))
      .children(list.map(project))
      .child(h_flex().pt(8).gap(16).items_center()
        .child(list.length ? link("home-other", "Open another folder…", act.other) : button("home-other", "Open a folder…", act.other))
        .when(Boolean(last), (el) => el.child(link("first-open-reopen", [`Reopen ${last.name}`, last.program, last.ago].filter(Boolean).join(" · "), act.reopen).tooltip(`Opens a shell in ${last.folder}`)))));

  return div().id("first-open").relative().size_full().min_h(0).overflow_hidden().bg(t.canvas).text_size(TEXT.body)
    .child(sky(t))
    .when(room.sky > 0, (el) => el
      .child(constellations(t, { list, width: room.sky, height, hueOf, act }))
      .child(image(`${ART}/corgi.svg`).id("home-corgi").absolute().right(24).bottom(18).w(150).h(121)))
    .child(left);
}
