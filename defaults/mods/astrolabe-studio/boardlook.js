// FORK(astrolabe-studio): how a board draws: the dots, boxes, wires and parts, and the panels over
// them (the tray, the part picker, the card, the board list). main.js holds the state and hands in what
// each click does; plan.js says where everything goes.
//
// The look's three rules: a part's shape says what it is, its color says how it stands, and the star
// (parts.js) is for what waits on you, nothing else.

import { PathBuilder, div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { TEXT, RADIUS, STATE, dim, dimMore, lift, liftText, sink } from "astrolabe/tokens.js";
import { look, star } from "astrolabe/parts.js";
import { FAMILIES, PARTS, partOf, stateLabel, tidy, twoLines } from "./board.js";
import { ENDS, LINES, ROUTES, STATES, VERBS, wireLook } from "./core-board.js";
import { lit } from "./live.js";
import { BOX_HEAD, CELL, PART, bounds, knobsOf, placeOf, waysOf } from "./plan.js";

const ART = "mods/astrolabe-studio/icons";
const WIRE = { "hands-to": { width: 4 }, calls: { width: 3, dash: [9, 8] }, blocks: { width: 4, dash: [4, 7] }, "waits-for": { width: 3, dash: [14, 6, 3, 6] } };
const DASH = { solid: null, dashed: [9, 8], dotted: [4, 7] }; // a line picked by hand wins over what the wire does
export const lineOf = (link) => wireLook(link).line ?? ({ "hands-to": "solid", calls: "dashed", blocks: "dotted" })[verbOf(link)] ?? null;
const verbOf = (link) => (typeof link.verb === "string" && Object.hasOwn(WIRE, link.verb) ? link.verb : "hands-to");
const LONG = 2000; // a dashed wire longer than this on the screen draws solid: dashes cost by the length
const MANY = 300; // and past this many wires on the screen, only short ones are dashed
const DOTS = 300; // the side of dots.svg, a 25 px grid
const TRAY = 66;

const at = (el, x, y) => el.absolute().left(x).top(y);
const paint = (path, color) => globalThis.window.paint_path(path, color).absolute().top(0).left(0).size_full();

// One color over another, `share` of it (0 to 1): what a see-through fill looks like, as a solid.
const over = (top, under, share) => "#" + [1, 3, 5].map((i) => Math.round(parseInt(top.slice(i, i + 2), 16) * share + parseInt(under.slice(i, i + 2), 16) * (1 - share)).toString(16).padStart(2, "0")).join("");
const BOX_FILL = 0.55;

// What is under a point of the board: the board, or the boxes there. A part and a wire's words cover
// the wires behind them in this color.
const ground = (t, boxes, x, y) => boxes.reduce((under, { p }) => (x > p.x && x < p.x + p.w && y > p.y && y < p.y + p.h ? over(t.raised, under, BOX_FILL) : under), t.background);

// The star's color, or the theme's for "needs you" without the look.
const needs = (t) => look(t)?.needs ?? t.blocked;

function dots(t, view, width, height) {
  const side = DOTS * view.s, x0 = ((view.x % side) + side) % side - side, y0 = ((view.y % side) + side) % side - side;
  const out = [];
  for (let x = x0; x < width; x += side) for (let y = y0; y < height; y += side) out.push(at(svg(`${ART}/dots.svg`).size(side).text_color(t.border), x, y));
  return out;
}

// A way from plan.js as a stroke on the screen.
function stroke(steps, view, { width, dash = null }) {
  const x = (v) => v * view.s + view.x, y = (v) => v * view.s + view.y;
  let path = PathBuilder.stroke(Math.max(1.5, width * view.s));
  if (dash) path = path.dash_array(dash.map((v) => v * view.s));
  for (const [op, ...v] of steps) {
    if (op === "M") path = path.move_to(x(v[0]), y(v[1]));
    else if (op === "L") path = path.line_to(x(v[0]), y(v[1]));
    else path = path.cubic_bezier_to(x(v[4]), y(v[5]), x(v[0]), y(v[1]), x(v[2]), y(v[3]));
  }
  return path.build();
}

// An arrow head at the end of a way, or at its start.
function tip(steps, view, atStart = false) {
  const last = steps[steps.length - 1], first = steps[0].slice(-2);
  const [ex, ey] = atStart ? first : last.slice(-2), [px, py] = atStart ? steps[1].slice(1, 3) : last[0] === "C" ? last.slice(3, 5) : steps[steps.length - 2].slice(-2);
  const length = Math.hypot(ex - px, ey - py) || 1, ux = (ex - px) / length, uy = (ey - py) / length;
  const p = (along, side) => [(ex - ux * along - uy * side) * view.s + view.x, (ey - uy * along + ux * side) * view.s + view.y];
  return PathBuilder.fill().add_polygon([p(-2, 0), p(11, 7), p(11, -7)], true).build();
}

const wireColor = (t, { link }, { sel, live, nodes, hue }) => (sel === link.id ? t.foreground : live ? (lit(link, nodes, live) ? hue : t.border) : t.input ?? t.border);

function wire(t, w, held, crowded) {
  const { view } = held, { link, look: how } = w, { width, dash } = WIRE[verbOf(link)], color = wireColor(t, w, held), [l, top, r, b] = bounds(w.steps);
  const long = (r - l + b - top) * view.s > (crowded ? LONG / 3 : LONG);
  return [
    paint(stroke(w.steps, view, { width, dash: long ? null : how.line ? DASH[how.line] : dash }), color),
    ...(how.ends === "none" ? [] : [paint(tip(w.steps, view), color)]), ...(how.ends === "both" ? [paint(tip(w.steps, view, true), color)] : []),
  ];
}

// What the wires say, over all of them. A solid wire hands to; the others say theirs once picked. A wire's own
// words always show, and those that would sit on others go under them.
function wireWords(t, drawn, { view, sel }, boxes) {
  const said = [];
  return drawn.flatMap((w) => {
    const picked = sel === w.link.id, own = tidy(w.link.label, 40), words = picked ? [VERBS.find((v) => v[0] === verbOf(w.link))[1], own].filter(Boolean).join(", ") : own;
    if (!words) return [];
    const half = Math.min(90, words.length * 3.5 + 6);
    let y = picked && Math.abs(w.y - w.mid[1]) < 24 ? w.mid[1] - 24 : w.y; // clear of the middle's knob
    for (let i = 0; i < 6; i++) { const on = said.find((o) => Math.abs(o.x - w.x) < o.half + half && Math.abs(o.y - y) < 19); if (!on) break; y = on.y + 19; }
    said.push({ x: w.x, y, half });
    return [at(div(), (w.x - 90) * view.s + view.x, (y - 10) * view.s + view.y).w(180 * view.s).h(20 * view.s).flex().items_center().justify_center()
      .child(div().max_w_full().truncate().px(4).rounded(RADIUS.mark).bg(ground(t, boxes, w.x, y)).text_size(TEXT.body * view.s).text_color(picked ? t.foreground : t.dim).child(words))];
  });
}

// A part's mark at its shoulder: how it stands.
//   on: { state, color }. under: the color it sits on.
function badge(t, on, s, under) {
  const seat = (size, child) => div().absolute().left((75 + 24) * s - size / 2).top((PART.ring - 24) * s - size / 2).size(size).rounded(RADIUS.pill).bg(under).flex().items_center().justify_center().child(child);
  if (on.state === "waiting") return seat(30 * s, star(needs(t), 26 * s));
  if (on.state === "running") return seat(22 * s, svg("mods/workspace-chrome/spinner.svg").size(16 * s).text_color(on.color).spin(900));
  if (on.state === "blocked") return seat(22 * s, div().w(12 * s).h(3 * s).rounded(RADIUS.pill).bg(on.color));
  if (on.state === "done") return seat(22 * s, svg("mods/workspace-chrome/check.svg").size(15 * s).text_color(on.color));
  return null;
}

// How a part stands, as a color: quiet until something is on it.
export function standing(t, state, hue) {
  if (state === "waiting") return { state, color: needs(t) };
  if (state === "blocked") return { state, color: t.blocked };
  if (state === "running" || state === "done") return { state, color: hue ?? t.accent };
  return { state: "idle", color: t.muted ?? t.dim };
}

// How a part stands while the board is live: by who is on it, else done or not yet.
//   here: live.js crewOf's list for the part. hueOf(space) → a project's color.
export function standingLive(t, node, here, hue, hueOf) {
  const [first] = here ?? [];
  if (first) return { state: first.state, color: first.state === "waiting" ? needs(t) : hueOf(first.space) };
  return node.state === "done" ? { state: "done", color: hue } : { state: "idle", color: t.input ?? t.border };
}

function part(t, n, p, { board, view, picks, hovered, extra, hue, live, hueOf }, boxes) {
  const here = live?.get(n.id) ?? [], s = view.s, kind = partOf(n.kind, extra), on = live ? standingLive(t, n, here, hue, hueOf) : standing(t, n.state, hue), under = ground(t, boxes, p.x, p.y), mark = badge(t, on, s, under);
  const ring = picks.has(n.id) ? t.foreground : hovered === n.id ? t.input ?? t.border : null;
  const custom = !live && !STATES.some((v) => v[0] === n.state);
  const mid = (size) => (CELL.w / 2 - size / 2) * s;
  return at(div(), (p.x - CELL.w / 2) * s + view.x, (p.y - PART.ring) * s + view.y).id(`studio-part-${n.id}`).w(CELL.w * s).h((PART.ring + 88) * s)
    // Covers the wires behind it, up to the ring.
    .child(at(div(), mid(PART.wire * 2), (PART.ring - PART.wire) * s).size(PART.wire * 2 * s).rounded(RADIUS.pill).bg(under))
    .when(Boolean(ring), (el) => el.child(at(div(), mid(PART.ring * 2), 0).size(PART.ring * 2 * s).rounded(RADIUS.pill).border(2).border_color(ring)))
    .child(at(svg(`${ART}/tile-${kind.family}.svg`), mid(58), 10 * s).size(58 * s).text_color(t.raised))
    .child(at(svg(kind.icon), mid(58), 10 * s).size(58 * s).text_color(on.color))
    .children(mark ? [mark] : [])
    .child(at(v_flex(), 0, 82 * s).w_full().items_center().text_size(TEXT.body * s).line_height(`${17 * s}px`).font_medium().text_color(t.foreground)
      .children(twoLines(n.label).map((line) => div().whitespace_nowrap().child(line)))
      .when(here.length > 0, (el) => el.child(div().max_w_full().truncate().font_normal().text_color(hueOf(here[0]?.space)).child(here.length > 1 ? `${here[0].name} +${here.length - 1}` : here[0].name)))
      .when(custom, (el) => el.child(div().max_w_full().truncate().font_normal().text_color(t.dim).child(stateLabel(board, n.state)))));
}

// What an agent suggests, dashed in a color that isn't this board's: a part with its wires, or a wire.
//   hints: suggest.js readHints. A hint's id on the board is `hint:<id>`, which no part can have.
export const hintColor = (t, hue) => { const hues = look(t)?.hues; return hues ? (hues[1] === hue ? hues[2] : hues[1]) : t.accent; };
export const hintId = (id) => `hint:${id}`;
export function hintPlaces(board, hints) {
  const node = (id) => board.nodes.find((n) => n.id === id), stands = (id) => { const n = node(id); return Boolean(n && placeOf(n)); };
  return hints.flatMap((hint) => {
    if (hint.wire) { const { from, to } = hint.wire; return stands(from) && stands(to) ? [{ hint, ways: waysOf(board, [{ from, to }]) }] : []; }
    const p = placeOf(hint.at), [a, b] = hint.between ?? [];
    return [{ hint, p, ways: waysOf(board, [...(stands(a) ? [{ from: a, to: p }] : []), ...(stands(b) ? [{ from: p, to: b }] : [])]) }];
  });
}
function ghosts(t, held, boxes) {
  const { view, sel, extra, hue } = held, s = view.s, color = hintColor(t, hue);
  return hintPlaces(held.board, held.hints ?? []).flatMap(({ hint, p, ways }) => {
    const picked = sel === hintId(hint.id), kind = p && partOf(hint.part.kind, extra);
    const drawn = ways.filter((w) => { const [l, top, r, b] = bounds(w.steps); return (r - l + b - top) * s < LONG && r * s + view.x > 0 && l * s + view.x < held.width && b * s + view.y > 0 && top * s + view.y < held.height; })
      .map((w) => paint(stroke(w.steps, view, { width: picked ? 4 : 3, dash: [3, 9] }), color));
    if (!p) return drawn;
    const mid = (size) => (CELL.w / 2 - size / 2) * s;
    return [...drawn, at(div(), (p.x - CELL.w / 2) * s + view.x, (p.y - PART.ring) * s + view.y).id(`studio-hint-${hint.id}`).w(CELL.w * s).h((PART.ring + 88) * s)
      .child(at(div(), mid(PART.ring * 2), 0).size(PART.ring * 2 * s).rounded(RADIUS.pill).bg(ground(t, boxes, p.x, p.y)).border(picked ? 2 : 1).border_dashed().border_color(color))
      .child(at(svg(kind.icon), mid(58), 10 * s).size(58 * s).text_color(color))
      .child(at(v_flex(), 0, 82 * s).w_full().items_center().text_size(TEXT.body * s).line_height(`${17 * s}px`).font_medium().text_color(t.foreground)
        .children(twoLines(hint.part.label).map((line) => div().whitespace_nowrap().child(line))).child(div().font_normal().text_color(color).child("Suggested")))];
  });
}

function box(t, n, p, { view, picks, hovered, extra, hue, live, hueOf }) {
  const here = live?.get(n.id) ?? [], s = view.s, kind = partOf(n.kind, extra), on = live ? { ...standingLive(t, n, here, hue, hueOf), ...(here.length ? {} : { state: "idle", color: t.muted ?? t.dim }) } : standing(t, n.state, hue);
  return at(div(), p.x * s + view.x, p.y * s + view.y).id(`studio-box-${n.id}`).w(p.w * s).h(p.h * s).rounded(RADIUS.card * 2 * s).bg(`${t.raised.slice(0, 7)}${Math.round(BOX_FILL * 255).toString(16)}`)
    .border(picks.has(n.id) ? 2 : 1).border_color(picks.has(n.id) ? t.foreground : hovered === n.id ? t.input ?? t.border : t.border)
    .child(h_flex().h(BOX_HEAD * s).px(16 * s).gap(8 * s).items_center().text_size(TEXT.body * s).font_semibold()
      .child(svg(kind.icon).size(26 * s).flex_none().text_color(on.color))
      .child(div().min_w(0).truncate().child(tidy(n.label, 120)))
      .when(on.state !== "idle", (el) => el.child(on.state === "waiting" ? star(on.color, 14 * s) : div().flex_none().font_normal().text_color(on.color).child(here[0]?.name ?? STATES.find((v) => v[0] === on.state)[1]))));
}

// A handle to pull: a wire from a part's right side, a box's corner.
const knob = (t, x, y, s) => at(div(), x - 7 * s, y - 7 * s).size(14 * s).rounded(RADIUS.pill).border(2).border_color(t.foreground).bg(t.background).cursor_pointer();

// Everything on the board.
//   board, view: what and from where (plan.js). drawn: plan.js wires. shift: nodes a drag holds.
//   sel, hovered: ids, or null. picks: the ids of the picked parts. handles: the ids whose handles show.
//   pull: { from: [x, y], to: [x, y] } in screen px, a wire on its way. frame: [[x, y], [x, y]], a box pulled
//   around parts. lines: { x?, y? }, where a held part lines up with another, in board px. extra: the plugin's parts. hue: the project's color.
//   live: null while drawing, else live.js crewOf: the marks then say where the agents are.
export function boardLook(t, held) {
  held = { ...held, nodes: new Map(held.board.nodes.map((n) => [n.id, n])) };
  const { board, view, drawn, shift, width, height, handles, pull, frame = null, lines = {}, sel } = held;
  const placed = board.nodes.flatMap((n) => { const p = placeOf(n, shift); return p ? [{ n, p }] : []; });
  const shows = ({ p }) => { const pad = p.box ? 0 : 90, x = p.x * view.s + view.x, y = p.y * view.s + view.y; return x + (p.box ? p.w * view.s : pad) > 0 && y + (p.box ? p.h * view.s : 2 * pad) > 0 && x - pad < width && y - pad < height; };
  const boxes = placed.filter(({ p }) => p.box).sort((a, b) => b.p.w * b.p.h - a.p.w * a.p.h), parts = placed.filter(({ p }) => !p.box);
  // A wire with nothing on the screen isn't drawn; its words reach a little past it.
  const crosses = (w) => { const [l, top, r, b] = bounds(w.steps); return (r + 90) * view.s + view.x > 0 && (l - 90) * view.s + view.x < width && (b + 20) * view.s + view.y > 0 && (top - 20) * view.s + view.y < height; };
  const seen = drawn.filter(crosses);
  const pulls = placed.filter(({ n }) => handles.has(n.id)).flatMap(({ p }) => {
    const x = (v) => v * view.s + view.x, y = (v) => v * view.s + view.y;
    return p.box ? [knob(t, x(p.x + p.w), y(p.y + p.h / 2), 1), at(div(), x(p.x + p.w) - 16, y(p.y + p.h) - 16).size(14).border_b(3).border_r(3).border_color(t.foreground).rounded(RADIUS.mark)] : [knob(t, x(p.x + PART.ring), y(p.y), Math.max(0.6, Math.min(1, view.s)))];
  });
  // A picked wire's ends and middle can be pulled.
  const own = !held.live && handles.has(sel) && drawn.find((w) => w.link.id === sel);
  const grips = own ? Object.entries(knobsOf(own)).map(([end, [x, y]]) => knob(t, x * view.s + view.x, y * view.s + view.y, end === "mid" ? 0.8 : 0.7)) : [];
  const line = () => at(div(), 0, 0).bg(held.hue).opacity(0.7);
  return [
    ...dots(t, view, width, height),
    ...boxes.filter(shows).map(({ n, p }) => box(t, n, p, held)),
    ...seen.flatMap((w) => wire(t, w, held, seen.length > MANY)),
    ...wireWords(t, seen, held, boxes),
    ...(lines.x === undefined ? [] : [line().left(lines.x * view.s + view.x).w(1).h_full()]), ...(lines.y === undefined ? [] : [line().top(lines.y * view.s + view.y).h(1).w_full()]),
    ...parts.filter(shows).map(({ n, p }) => part(t, n, p, held, boxes)),
    ...ghosts(t, held, boxes),
    ...pulls, ...grips,
    ...(frame ? [at(div(), Math.min(frame[0][0], frame[1][0]), Math.min(frame[0][1], frame[1][1])).w(Math.abs(frame[1][0] - frame[0][0])).h(Math.abs(frame[1][1] - frame[0][1])).rounded(RADIUS.control).border(1).border_color(t.foreground).bg(`${t.foreground.slice(0, 7)}14`)] : []),
    ...(pull ? [paint((Math.hypot(pull.to[0] - pull.from[0], pull.to[1] - pull.from[1]) > LONG ? PathBuilder.stroke(3) : PathBuilder.stroke(3).dash_array([9, 8])).move_to(...pull.from).line_to(...pull.to).build(), t.foreground)] : []),
  ];
}

// ---- the panels over the board ----

const panel = (t, el) => el.absolute().occlude().bg(t.chrome).border(1).border_color(t.border).rounded(RADIUS.card);
const button = (t, id, label, onClick, { solid = false, quiet = false } = {}) => div().id(id).flex_none().h(28).px(12).flex().items_center().rounded(RADIUS.control).text_size(TEXT.meta).font_semibold().cursor_pointer()
  .when(solid, (el) => el.bg(t.foreground).text_color(t.background).hover(dim).active(dimMore))
  .when(quiet, (el) => el.text_color(t.dim).hover(liftText(t)).active(sink))
  .when(!solid && !quiet, (el) => el.border(1).border_color(t.input ?? t.border).text_color(t.foreground).hover(lift(t)).active(sink))
  .on_click((_e, cx) => onClick(cx)).child(label);
const chip = (t, id, label, on, onClick) => div().id(id).flex_none().h(28).px(12).flex().items_center().rounded(RADIUS.pill).border(1).border_color(on ? t.foreground : t.border).text_size(TEXT.meta).text_color(on ? t.foreground : t.dim).cursor_pointer()
  .hover(liftText(t)).active(sink).on_click((_e, cx) => onClick(cx)).child(label);

// The families along the foot; one press opens its parts. roomy: with the words beside the marks.
export function tray(t, { roomy, open, onFamily, families }) {
  return at(div(), 0, 0).size_full().flex().items_end().justify_center().pb(12)
    .child(h_flex().id("studio-tray").occlude().p(4).gap(2).rounded(RADIUS.card).bg(t.chrome).border(1).border_color(t.border)
      .children(FAMILIES.filter((f) => families.has(f[0])).map(([id, label]) => h_flex().id(`studio-family-${id}`).h(32).px(12).gap(8).items_center().rounded(RADIUS.control).text_size(TEXT.body).font_medium().cursor_pointer().tooltip(`${label} parts`)
        .when(open === id, (el) => el.bg(t.raised).text_color(t.foreground)).when(open !== id, (el) => el.text_color(t.dim).hover(liftText(t)).active(sink))
        .on_click((_e, cx) => onFamily(id, cx))
        .child(svg(`${ART}/family-${id}.svg`).size(18).flex_none()).when(roomy, (el) => el.child(label)))));
}

// The parts of a family, or those whose name holds what was typed.
export const partsFor = (family, text, extra) => {
  const all = [...PARTS, ...extra], q = text.trim().toLowerCase();
  return all.filter((p) => (q ? p.label.toLowerCase().includes(q) : p.family === family));
};

export function picker(t, { width, height, input, parts, onPart }) {
  const w = Math.min(520, width - 24);
  return panel(t, v_flex()).id("studio-picker").left((width - w) / 2).bottom(TRAY).w(w).max_h(Math.max(160, height - TRAY - 16)).p(8).gap(8)
    .child(input)
    .child(div().id("studio-kinds").flex().flex_row().flex_wrap().min_h(0).overflow_y_scrollbar()
      .children(parts.length ? parts.map((p) => v_flex().id(`studio-kind-${p.id}`).w((w - 24) / Math.max(3, Math.floor((w - 24) / 112))).py(8).gap(4).items_center().rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink)
        .on_click((_e, cx) => onPart(p, cx))
        .child(div().relative().size(38).child(at(svg(`${ART}/tile-${p.family}.svg`).size(38).text_color(t.raised), 0, 0)).child(at(svg(p.icon).size(38).text_color(t.foreground), 0, 0)))
        .child(div().text_size(TEXT.meta).text_center().child(p.label))) : [div().p(12).text_color(t.dim).child("No part by that name.")]));
}

// roomy: at the side of the board; without the room, over the tray.
const cardFrame = (t, roomy) => (roomy ? panel(t, v_flex()).right(12).top(12).w(252) : panel(t, v_flex()).left(12).right(12).bottom(TRAY)).p(12).gap(12);

const chips = (kids) => div().flex().flex_row().flex_wrap().gap(4).children(kids);
const group = (t, words, kids) => v_flex().gap(4).child(div().text_size(TEXT.meta).text_color(t.dim).child(words)).child(chips(kids));
const statesOf = (board) => [...STATES, ...board.statuses.slice(0, 12).filter((s) => !STATES.some((v) => v[0] === s.id)).map((s) => [s.id, tidy(s.label, 40) || s.id])];

// The picked part: its name, how it stands, and what to do with it.
export function partCard(t, { board, node, isBox, roomy, extra, input, act }) {
  const kind = partOf(node.kind, extra), note = tidy(node.note, 280);
  return cardFrame(t, roomy).id("studio-card")
    .child(h_flex().gap(8).items_center().text_size(TEXT.body).font_semibold().child(svg(kind.icon).size(28).flex_none().text_color(t.foreground)).child(div().flex_1().min_w(0).truncate().child(kind.label)).child(button(t, "studio-change", "Change", act.change, { quiet: true })))
    .child(input)
    .when(Boolean(note), (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(note)))
    .child(chips(statesOf(board).map(([id, label]) => chip(t, `studio-state-${id}`, label, node.state === id, (cx) => act.state(id, cx)))))
    .child(chips([button(t, "studio-next", "Add next", act.next), button(t, "studio-box", isBox ? "Shrink to one part" : "Make it a box", act.box),
      button(t, "studio-copy", "Duplicate", act.copy), button(t, "studio-delete", "Delete", act.remove, { quiet: true })]));
}

// Several picked parts: what can be done to all of them at once.
export function manyCard(t, { board, nodes, roomy, act }) {
  return cardFrame(t, roomy).id("studio-card")
    .child(div().text_size(TEXT.body).font_semibold().child(`${nodes.length} parts picked`))
    .child(group(t, "Line them up", [["row", "In a row"], ["column", "In a column"], ...(nodes.length > 2 ? [["across", "Space across"], ["down", "Space down"]] : [])].map(([how, label]) => button(t, `studio-line-${how}`, label, (cx) => act.arrange(how, cx)))))
    .child(group(t, "Status for all of them", statesOf(board).map(([id, label]) => chip(t, `studio-state-${id}`, label, nodes.every((n) => n.state === id), (cx) => act.state(id, cx)))))
    .child(chips([button(t, "studio-copy", "Duplicate", act.copy), button(t, "studio-delete", "Delete", act.remove, { quiet: true })]));
}

// A part while the board is live: who is on it and what they need, or who could come.
//   here: crewOf's list. ways: where the work can go from here. others: agents to bring.
export function liveCard(t, { node, here, ways, others, starting, roomy, extra, hueOf, act }) {
  const [first] = here, waits = first?.state === "waiting", kind = partOf(node.kind, extra), gold = look(t);
  const says = first ? (waits ? first.why : first.state === "running" ? "Working." : "Stopped, ready for a message.") : starting ? "Claude is starting here." : "Nobody here yet.";
  const row = (kids) => div().flex().flex_row().flex_wrap().gap(4).children(kids);
  const answer = button(t, "studio-open", waits ? "Answer it" : "Open its terminal", () => act.open(first), { solid: waits });
  return cardFrame(t, roomy).id("studio-card").when(waits, (el) => el.border_color(needs(t)))
    .child(h_flex().gap(8).items_center().text_size(TEXT.body).font_semibold().child(svg(kind.icon).size(28).flex_none().text_color(waits ? needs(t) : first ? hueOf(first.space) : t.foreground)).child(div().min_w(0).truncate().child(tidy(node.label, 120) || kind.label)))
    .child(v_flex().gap(2).text_size(TEXT.meta)
      .when(Boolean(first), (el) => el.child(div().truncate().font_medium().text_color(hueOf(first?.space)).child(first?.name ?? "")))
      .child(div().line_height("18px").text_color(t.dim).child(says))
      .when(here.length > 1, (el) => el.child(div().truncate().text_color(t.dim).child(`Also here: ${here.slice(1, 4).map((c) => c.name).join(", ")}`))))
    .when(Boolean(first), (el) => el.child(row([waits && gold ? answer.bg(gold.fill).text_color(gold.ink) : answer,
      ...(first.state === "here" ? ways.map((w) => button(t, `studio-way-${w.id}`, `${w.back ? "Back" : "On"} to ${tidy(w.label, 24)}`, (cx) => act.go(first, w, cx))) : []),
      button(t, "studio-leave", "Take off", (cx) => act.leave(first, cx), { quiet: true })])))
    .when(!first && !starting && others.length > 0, (el) => el.child(v_flex().gap(4).child(div().text_size(TEXT.meta).text_color(t.dim).child("Bring one over")).child(row(others.map((o) => button(t, `studio-bring-${o.terminal.replace(/[^A-Za-z0-9_-]/g, "-")}`, tidy(o.name, 28), (cx) => act.bring(o, cx)))))));
}

// What the agent suggests, to keep or not. `more`: how many wait after it.
export function hintCard(t, { hint, more, color, roomy, extra, act }) {
  return cardFrame(t, roomy).id("studio-card").border_color(color)
    .child(h_flex().gap(8).items_center().text_size(TEXT.body).font_semibold()
      .when(Boolean(hint.part), (el) => el.child(svg(partOf(hint.part.kind, extra).icon).size(28).flex_none().text_color(color))).child(div().min_w(0).child(hint.title)))
    .when(Boolean(hint.why), (el) => el.child(div().text_size(TEXT.meta).line_height("18px").text_color(t.dim).child(hint.why)))
    .child(h_flex().gap(4).items_center().child(button(t, "studio-keep", "Add it", act.keep, { solid: true })).child(button(t, "studio-drop", "Skip it", act.drop))
      .when(more > 0, (el) => el.child(div().px(8).text_size(TEXT.meta).text_color(t.dim).child(`${more} more`))));
}

// The picked wire: what it does, its words and how it is drawn.
export function wireCard(t, { link, roomy, input, act }) {
  const how = wireLook(link), line = lineOf(link);
  return cardFrame(t, roomy).id("studio-card")
    .child(group(t, "What this wire does", VERBS.map(([id, label]) => chip(t, `studio-verb-${id}`, label, (link.verb ?? "hands-to") === id, (cx) => act.verb(id, cx)))))
    .child(input)
    .child(group(t, "Line", LINES.map(([id, label]) => chip(t, `studio-line-${id}`, label, line === id, (cx) => act.line(id, cx)))))
    .child(group(t, "Arrows", ENDS.map(([id, label]) => chip(t, `studio-ends-${id}`, label, how.ends === id, (cx) => act.ends(id, cx)))))
    .child(group(t, "Shape", ROUTES.map(([id, label]) => chip(t, `studio-route-${id}`, label, how.route === id, (cx) => act.route(id, cx)))))
    .child(chips([button(t, "studio-flip", "Turn around", act.flip), ...(how.bend ? [button(t, "studio-unbend", "Unbend", act.unbend)] : []), button(t, "studio-delete", "Delete", act.remove, { quiet: true })]));
}

// The head: which board, and what acts on all of it.
//   tidy: what Tidy says, null while there is nothing to tidy.
//   send: null without an agent, else { label, busy, onClick }. start: the same, while live and a part is free.
export function head(t, { title, open, undo, tidy: tidyLabel, fit, start, send, live, narrow, onBoards, onUndo, onTidy, onFit, onLive }) {
  const quiet = (id, label, onClick, on = true) => div().id(id).flex_none().h(28).px(8).flex().items_center().rounded(RADIUS.control).text_size(TEXT.meta).font_semibold().text_color(t.dim)
    .when(on, (el) => el.cursor_pointer().hover(liftText(t)).active(sink).on_click((_e, cx) => onClick(cx))).when(!on, (el) => el.opacity(STATE.disabled)).child(label);
  return h_flex().id("studio-head").flex_none().h(44).px(8).gap(4).items_center().border_b(1).border_color(t.border)
    .child(h_flex().id("studio-title").min_w(0).h(28).px(8).gap(4).items_center().rounded(RADIUS.control).cursor_pointer().tooltip("Your diagrams").when(open, (el) => el.bg(t.raised)).hover(lift(t)).active(sink).on_click((_e, cx) => onBoards(cx))
      .child(div().min_w(0).truncate().text_size(TEXT.body).font_semibold().child(title)).child(svg("mods/workspace-chrome/chevron-down.svg").size(12).flex_none().text_color(t.dim)))
    .when(fit !== null, (el) => el.child(h_flex().id("studio-mode").flex_none().h(28).p(2).gap(2).rounded(RADIUS.control).bg(t.chrome)
      .children([["draw", "Draw", false], ["live", "Live", true]].map(([id, label, on]) => div().id(`studio-mode-${id}`).h(24).px(8).flex().items_center().rounded(RADIUS.control).text_size(TEXT.meta).font_semibold().cursor_pointer()
        .when(on === live, (seg) => seg.bg(t.raised).text_color(t.foreground)).when(on !== live, (seg) => seg.text_color(t.dim).hover(liftText(t)).active(sink))
        .on_click((_e, cx) => onLive(on, cx)).child(label)))))
    .child(div().flex_1())
    .when(fit !== null && !live && !(narrow && !undo), (el) => el.child(quiet("studio-undo", "Undo", onUndo, undo)))
    .when(Boolean(tidyLabel), (el) => el.child(quiet("studio-tidy", narrow ? "Tidy" : tidyLabel, onTidy)))
    .when(fit !== null && !(narrow && !fit), (el) => el.child(quiet("studio-fit", "Fit", onFit, fit)))
    .when(Boolean(start), (el) => el.child(start.busy ? button(t, "studio-start", start.label, () => {}).opacity(STATE.disabled) : button(t, "studio-start", start.label, start.onClick)))
    .when(Boolean(send), (el) => el.child(send.busy ? button(t, "studio-send", send.label, () => {}, { solid: true }).opacity(STATE.disabled) : button(t, "studio-send", send.label, send.onClick, { solid: true })));
}

// The board list, under the head: this one's name, the others, a new one.
//   boards: [{ file, title, archived }] or null while it reads. file: the one shown, or null.
export function boardList(t, { boards, file, archived, input, height, act }) {
  const row = (b) => h_flex().id(`studio-board-${b.file}`).flex_none().h(32).px(8).gap(8).items_center().rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink).on_click((_e, cx) => act.open(b.file, cx))
    .child(div().flex_1().min_w(0).truncate().text_color(b.archived ? t.dim : t.foreground).child(b.title)).when(b.archived, (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child("Put away")));
  const others = (boards ?? []).filter((b) => b.file !== file);
  return panel(t, v_flex()).id("studio-boards").left(8).top(4).w(280).max_h(Math.max(160, height - 16)).p(8).gap(8).text_size(TEXT.body)
    .when(file !== null, (el) => el.child(input).child(h_flex().gap(4).child(button(t, "studio-archive", archived ? "Bring back" : "Put away", act.archive))))
    .child(v_flex().id("studio-board-rows").min_h(0).overflow_y_scrollbar()
      .children(boards === null ? [div().px(8).py(4).text_color(t.dim).child("Reading your diagrams…")] : others.filter((b) => !b.archived).concat(others.filter((b) => b.archived)).map(row)))
    .child(h_flex().child(button(t, "studio-new", "New diagram", act.create, { solid: true })));
}

// One line over the board: a failed save, a board that changed elsewhere.
//   note: { text, error, actions: [{ id, label, onClick }] }.
// `most`: how wide it may be, so it ends before the card at the right.
export const noteBar = (t, note, most = 440) => panel(t, h_flex()).id("studio-note").left(12).top(12).max_w(Math.min(440, most)).px(12).py(8).gap(8).items_center().flex_wrap().text_size(TEXT.meta)
  .when(note.error, (el) => el.child(div().size(6).flex_none().rounded(RADIUS.pill).bg(t.blocked)))
  .child(div().min_w(0).child(note.text)).children(note.actions.map((a) => button(t, `studio-note-${a.id}`, a.label, a.onClick)));
