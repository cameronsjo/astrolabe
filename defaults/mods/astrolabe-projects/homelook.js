// FORK(astrolabe-home): the home view when the theme names the look's colors (parts.js look): what
// needs you first, every project's agents with their step lines, and today on a 24-hour dial under
// the sky, with the corgi. It draws what main.js hands it and runs only the callbacks it is given.
// The rim and the corgi are pictures (dial.svg, corgi.svg); everything that changes is drawn here.

import { Background, PathBuilder, div, image } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { TEXT, RADIUS, brighten, dim, dimMore, lift, sink } from "./tokens.js";
import { HEADLINE, look, spaceHue, star, statusMark, stepLine } from "./parts.js";
import { mix } from "./firstopen.js";
import { BRIGHT, STARS, angleOf, arcs, headline, polar, split } from "./dial.js";

// What a waiting agent wants, from home.js whyWord.
const ASKS = { Approval: "Asks to go ahead", Question: "Has a question", Input: "Needs your input", Network: "Asks for the network", Error: "Hit an error", Chat: "Waiting in its chat" };
const ART = "mods/astrolabe-projects";
const paint = (path, fill) => globalThis.window.paint_path(path, fill).absolute().top(0).left(0).size_full();
const RECT = () => PathBuilder.fill().move_to("0%", "0%").line_to("100%", "0%").line_to("100%", "100%").line_to("0%", "100%").close().build();
// The ground: a low hill across the foot.
const HILL = () => PathBuilder.fill().move_to("0%", "46%").cubic_bezier_to("64%", "26%", "22%", "0%", "44%", "58%").cubic_bezier_to("100%", "30%", "76%", "8%", "90%", "8%").line_to("100%", "100%").line_to("0%", "100%").close().build();

const arc = (cx, cy, r, a0, a1, width) => {
  const [x0, y0] = polar(cx, cy, r, a0), [x1, y1] = polar(cx, cy, r, a1);
  return PathBuilder.stroke(width).move_to(x0, y0).arc_to(r, r, 0, a1 - a0 > 180, true, x1, y1).build();
};
const disc = (cx, cy, r) => PathBuilder.fill().move_to(cx - r, cy).arc_to(r, r, 0, false, true, cx + r, cy).arc_to(r, r, 0, false, true, cx - r, cy).close().build();
// A four-point star turned to `deg`.
const point4 = (cx, cy, r, deg) => PathBuilder.fill().add_polygon(Array.from({ length: 8 }, (_v, i) => polar(cx, cy, i % 2 ? r * 0.28 : r, deg + i * 45)), true).build();

// Behind everything: the sky from its top color to its low one, the stars, the hill.
function sky(t, own) {
  return div().id("home-sky").absolute().top(0).left(0).size_full().overflow_hidden()
    .child(paint(RECT(), Background.linear_gradient(180, t.sky1 ?? t.canvas, t.sky2 ?? t.canvas)))
    .children(STARS.map(([x, y, size, o], i) => div().id(`star-${i}`).absolute().left(`${x}%`).top(`${y}%`).size(size).rounded(RADIUS.pill).bg(t.star ?? t.foreground).opacity(o)))
    .children(BRIGHT.map(([x, y, hue], i) => div().id(`bright-${i}`).absolute().left(`${x}%`).top(`${y}%`).child(star(own.hues[hue], 14))))
    .child(div().absolute().left(0).bottom(0).w_full().h(96).child(paint(HILL(), t.canvas)));
}

// Today on the face, `size` px wide: a run per arc, the needle at now, the usage ring.
//   runs: dial.js runsOf. hueOf(space): its project's color. usage: percent of the limit, or null.
export function dial(t, { runs, now, size, usage, hueOf }) {
  const own = look(t);
  const k = size / 480, cx = 238 * k, cy = 294 * k;
  const needle = angleOf(now);
  const line = 6 * k;
  const cap = (deg, r, color) => { const [x, y] = polar(cx, cy, r, deg); return div().absolute().left(x - line / 2).top(y - line / 2).size(line).rounded(RADIUS.pill).bg(color); };
  const ux = cx + 18 * k, uy = cy + 100 * k, ur = 58 * k;
  const pct = Number.isFinite(usage) ? Math.max(0, Math.min(100, usage)) : null;
  const tip = polar(cx, cy, 194 * k, needle), left = polar(cx, cy, 5 * k, needle + 90), right = polar(cx, cy, 5 * k, needle - 90);
  return div().id("home-dial").relative().flex_none().w(size).h(540 * k)
    .tooltip("Today, noon at the top: each arc is one agent's work, gold while it waits for you")
    .child(image(`${ART}/dial.svg`).absolute().top(0).left(0).w(size).h(540 * k))
    .child(paint(disc(cx, cy, 197 * k), Background.linear_gradient(135, t.dial1 ?? t.surface, t.dial2 ?? t.canvas)))
    .children(arcs(runs, now).flatMap((a) => {
      const r = (186 - a.track * 12) * k, full = a.held ? own.needs : hueOf(a.s);
      // A finished run is mixed into the face, not see-through: its round ends lie over the arc.
      const color = a.over ? mix(full, t.dial1 ?? t.surface, 0.55) : full;
      return [paint(arc(cx, cy, r, a.a0, a.a1, line), color), cap(a.a0, r, color), cap(a.a1, r, color)];
    }))
    // The ring is a disc under a smaller one: an arc almost all the way round can come out empty.
    .child(paint(disc(ux, uy, ur + 4 * k), pct >= 99.5 ? t.working : mix(own.hues[1], t.dial_hub ?? t.canvas, 0.55)))
    .child(paint(disc(ux, uy, ur - 4 * k), t.dial_hub ?? t.canvas))
    .when(pct > 0 && pct < 99.5, (el) => el.child(paint(arc(ux, uy, ur, 0, pct * 3.6, 8 * k), t.working)))
    .child(v_flex().id("home-usage").absolute().left(ux - ur).top(uy - ur).size(ur * 2).items_center().justify_center()
      .child(div().when(pct !== null, (el) => el.font_family(HEADLINE.face)).text_size(Math.max(16, 26 * k)).line_height(`${Math.max(18, 28 * k)}px`).text_color(t.foreground).child(pct === null ? "–" : `${Math.round(pct)}%`))
      .child(div().text_size(TEXT.meta).text_color(t.dim).child("usage")))
    .child(paint(PathBuilder.fill().move_to(...left).line_to(...tip).line_to(...right).close().build(), own.needs))
    .child(paint(point4(cx, cy, 38 * k, needle), own.needs))
    .child(div().absolute().left(cx - 5 * k).top(cy - 5 * k).size(10 * k).rounded(RADIUS.pill).bg("#fffaf0"));
}

// Cards of agents that wait, at most.
const SHOWN = 3;

// The whole view.
//   list: home.js cards, with `where` (folder or machine) and `ago` (its last session), as words. steps: shared "astrolabe.steps". waits(address): "4m" since it blocked, or "".
//   colors: shared "space.colors". stats: home.js stats. message: the projects file's error, or "".
//   act: { go(click), openProject(name), action(card, a), other(), reopen(), start(), needs() }. last: a last session no card shows, as words.
//   hovered: the project under the pointer. onHover(position, on).
export function homeLook(t, { width, height, list, pending, runs, now, usage, stats, steps, colors, waits, message, last, act, hovered, onHover }) {
  const own = look(t);
  const room = split(width, height);
  const hueOf = (space) => (space ? spaceHue(t, space, colors) : null) ?? t.muted;
  const button = (id, label, onClick, gold = false) => div().id(id).flex_none().h(32).px(14).flex().items_center().rounded(RADIUS.control).text_size(TEXT.body).font_semibold().cursor_pointer()
    .when(gold, (el) => el.bg(own.fill).text_color(own.ink).hover(dim).active(dimMore))
    .when(!gold, (el) => el.border_1().border_color(t.input).text_color(t.foreground).hover(lift(t)).active(sink))
    .on_click((_e, cx) => { cx.stop_propagation(); onClick(); }).child(label);
  const link = (id, label, onClick) => div().id(id).flex_none().text_size(TEXT.meta).text_color(t.muted).cursor_pointer().hover(brighten(t)).active(dimMore)
    .on_click((_e, cx) => { cx.stop_propagation(); onClick(); }).child(label);
  const addressOf = (r) => (r.key.startsWith("agent-") ? r.key.slice(6) : null);

  const asks = list.flatMap((c) => c.rows.filter((r) => r.needs).map((r) => ({ c, r })));
  const ask = ({ c, r }, i) => h_flex().id(`home-ask-${i}`).w_full().gap(10).pl(14).pr(12).py(10).items_center().rounded(RADIUS.card).border_1().border_color(own.needs).bg(t.surface)
    .when(Boolean(r.click), (el) => el.cursor_pointer().on_click(() => act.go(r.click)))
    .child(star(own.needs, 18))
    .child(v_flex().flex_1().min_w(0)
      .child(div().truncate().text_size(TEXT.body).font_semibold().text_color(t.foreground).child(r.name))
      .child(div().truncate().text_size(TEXT.meta).text_color(t.dim).child([ASKS[r.why] ?? "Waiting for you", c.project.shownName ?? c.project.name].join(" · "))))
    .when(Boolean(r.click), (el) => el.child(button(`home-ask-${i}-review`, "Review", () => act.go(r.click), true)));

  const row = (c, r) => {
    const address = addressOf(r);
    const hue = hueOf(c.space?.id);
    const line = address ? stepLine(t, steps?.[address], { hue: r.status === "idle" ? null : hue, waiting: r.needs, wide: 192 }) : null;
    const wait = r.needs && address ? waits(address) : "";
    const quiet = r.status === "idle" || r.status === "done";
    return h_flex().id(`home-row-${c.project.position}-${r.key}`).h(30).mx(-8).px(8).gap(12).items_center().rounded(RADIUS.control).min_w(0)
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
      .child(h_flex().h(28).gap(14).items_center().min_w(0)
        .child(div().id(`home-card-${p.position}-head`).flex_none().max_w(220).truncate().text_size(TEXT.body).font_semibold().text_color(hueOf(c.space?.id)).child(p.shownName ?? p.name)
          .when(p.openable, (el) => el.cursor_pointer().hover(dim).active(dimMore).on_click(() => act.openProject(p.name))))
        .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(problem ? t.blocked : t.dim).child(problem || where))
        .when(open, (el) => el.children(c.actions.map((a) => link(`home-card-${p.position}-${a.id}`, a.label, () => act.action(c, a))))))
      .children(c.rows.map((r) => row(c, r)))
      .when(c.more > 0, (el) => el.child(div().h(24).text_size(TEXT.meta).text_color(t.dim).child(`+${c.more} more`)));
  };

  const startable = list.some((c) => c.actions.some((a) => a.id === "new"));
  const left = v_flex().id("home-list").relative().w(room.list).max_w_full().h_full().min_h(0).pt(26).pb(24).pl(30).pr(20).gap(10).overflow_y_scrollbar()
    .child(h_flex().gap(16).items_center().min_w(0)
      .child(div().id("home-needs").flex_1().min_w(0).pb(4).truncate().font_family(HEADLINE.face).text_size(HEADLINE.size).line_height(`${HEADLINE.line}px`).text_color(t.foreground).child(headline(pending)))
      .when(startable, (el) => el.child(button("home-new", "New agent", act.start))))
    // The dial shows usage; without one the numbers sit here.
    .when(!room.dial, (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child([stats.agents, stats.spend && `${stats.spend} today`, stats.limit && `${stats.limit} of limit`].filter(Boolean).join(" · "))))
    .children(asks.slice(0, SHOWN).map(ask))
    // The heading counts what waits outside these cards too: a pull request, a script, a page.
    .when(pending > Math.min(asks.length, SHOWN), (el) => el.child(link("home-needs-more", asks.length ? `${pending - Math.min(asks.length, SHOWN)} more in Needs you` : "Open Needs you", act.needs)))
    .when(Boolean(message), (el) => el.child(div().id("first-open-message").text_size(TEXT.meta).text_color(t.blocked).child(message)))
    .child(v_flex().pt(6).gap(8).children(list.map(project)))
    .child(h_flex().pt(8).gap(18).items_center()
      .child(list.length ? link("home-other", "Open another folder…", act.other) : button("home-other", "Open a folder…", act.other))
      .when(Boolean(last), (el) => el.child(link("first-open-reopen", [`Reopen ${last.name}`, last.program, last.ago].filter(Boolean).join(" · "), act.reopen).tooltip(`Opens a shell in ${last.folder}`))));

  return div().id("first-open").relative().size_full().min_h(0).overflow_hidden().bg(t.canvas).text_size(TEXT.body)
    .child(sky(t, own))
    .when(room.dial > 0, (el) => el
      .child(div().absolute().top(Math.max(28, Math.round((height - 540 * (room.dial / 480)) * 0.28))).right(28).child(dial(t, { runs, now, size: room.dial, usage, hueOf })))
      .child(image(`${ART}/corgi.svg`).id("home-corgi").absolute().right(24).bottom(18).w(150).h(121)))
    .child(left);
}
