// FORK(astrolabe-diff): the Diff pane when the theme names the look's colors (parts.js look): the
// ways to review as tabs, the commits as stops on a line with a ring where you last looked, then the
// files beside the open one's lines. It draws what main.js hands it and runs only the callbacks it is
// given; the lines, the notes' rules and Merge are main.js's.

import { div } from "gpui-kit";
import { h_flex, v_flex, Scrollbar } from "gpui-base";
import { TEXT, RADIUS, brighten, dimMore, lift, liftText, sink } from "./tokens.js";
import { STOP_W, stopsOf } from "./stops.js";

const LABEL = { whole: "Whole PR", since: "Since you looked", commits: "One commit" };
const NAV_W = 200, NAV_MIN = 120, NAV_H = 132;

// The bottom row's words when it has nothing else to say.
export const checkWords = (pr) => (pr?.state === "OPEN" ? { green: "Checks passed", failing: "Checks failed", pending: "Checks running" }[pr.checks] ?? "" : "");

function tabs(t, { mode, hasPr, onMode }) {
  const tab = (key) => div().id(`mode-${key}`).flex_none().h(32).px(12).flex().items_center().rounded(RADIUS.control).cursor_pointer()
    .when(mode === key, (el) => el.bg(t.raised).font_semibold().text_color(t.foreground))
    .when(mode !== key, (el) => el.text_color(t.dim).hover(liftText(t)).active(sink))
    .on_click((_e, cx) => onMode(key, cx)).child(key === "whole" && !hasPr ? "Whole branch" : LABEL[key]);
  return h_flex().id("diff-modes").flex_none().px(8).py(8).gap(2).overflow_x_scroll().border_b(1).border_color(t.border).children(Object.keys(LABEL).map(tab));
}

// The commits, oldest first. A click reviews that one alone.
//   capped: older commits were not read, so the count before the line is a floor.
//   hue: the project's. picked: the commit on screen, or null.
function commitLine(t, { commits, capped, lastLook, picked, width, hue, onCommit }) {
  const { stops, earlier, later } = stopsOf(commits, lastLook, picked, Math.floor((width - 32) / STOP_W));
  if (!stops.length) return null;
  const color = (s) => (s.word === "seen" ? t.dim : hue);
  const more = (id, n, words, to) => div().id(id).flex_none().w(64).pt(4).text_size(TEXT.meta).text_color(t.dim).cursor_pointer().hover(brighten(t)).active(dimMore)
    .when(id === "commits-later", (el) => el.flex().justify_end())
    .on_click((_e, cx) => onCommit(to, cx)).child(`${n} ${words}`);
  const half = (on, c) => div().flex_1().h(on ? 2 : 0).bg(c);
  const mark = (s) => (s.word === "looked"
    ? div().size(12).flex_none().rounded(RADIUS.pill).border(3).border_color(t.foreground).bg(t.background)
    : div().size(10).flex_none().rounded(RADIUS.pill).bg(color(s)));
  const stop = (s, i) => v_flex().id(`commit-${s.index}`).flex_1().min_w(0).max_w(STOP_W + 32).py(4).rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink)
    .tooltip(`${s.sha.slice(0, 7)} ${s.subject}`).when(s.index === picked, (el) => el.bg(t.raised))
    .on_click((_e, cx) => onCommit(s.index, cx))
    // The line up to a stop you have seen, or looked at, is behind you; past it is new.
    .child(h_flex().w_full().h(16).items_center()
      .child(half(i > 0 || earlier > 0 || capped, s.word === "looked" ? t.dim : color(s))).child(mark(s))
      .child(half(i < stops.length - 1 || later > 0, s.word === "looked" ? hue : color(s))))
    .child(div().w_full().px(4).text_center().truncate().when(s.index === picked, (el) => el.font_semibold()).child(s.subject))
    .when(Boolean(s.word), (el) => el.child(div().w_full().text_center().truncate().text_size(TEXT.meta).text_color(t.dim).child(s.word === "looked" ? "you looked here" : s.word)));
  return h_flex().id("diff-commits").flex_none().items_start().px(16).py(8).border_b(1).border_color(t.border)
    .when(earlier > 0, (el) => el.child(more("commits-earlier", `${earlier}${capped ? "+" : ""}`, "earlier", stops[0].index - 1)))
    .when(earlier === 0 && capped, (el) => el.child(div().flex_none().w(64).pt(4).text_size(TEXT.meta).text_color(t.dim).child("not all")))
    .children(stops.map(stop))
    .when(later > 0, (el) => el.child(more("commits-later", later, "later", stops.at(-1).index + 1)));
}

function fileList(t, { files, totals, open, mono, onFile, show, beside }) {
  const row = (f) => v_flex().id(`file-${f.path}`).flex_none().px(8).py(8).rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink)
    .when(open === f.path, (el) => el.bg(t.raised)).on_click((_e, cx) => onFile(f.path, cx)).tooltip(show(f.path))
    .child(div().w_full().truncate().font_family(mono).when(open === f.path, (el) => el.font_semibold()).child(show(f.path)))
    .child(h_flex().gap(4).text_size(TEXT.meta).when(f.binary, (el) => el.text_color(t.dim).child("binary"))
      .when(!f.binary, (el) => el.child(div().text_color(t.ansi2).child(`+${f.add}`)).child(div().text_color(t.ansi1).child(`-${f.del}`))));
  return v_flex().id("diff-nav").p(8).border_color(t.border)
    .when(beside, (el) => el.w(NAV_W).min_w(NAV_MIN).flex_shrink(1).h_full().border_r(1))
    .when(!beside, (el) => el.w_full().h(NAV_H).flex_none().border_b(1))
    .child(div().id("diff-count").px(8).pb(8).text_color(t.dim).tooltip(totals).child(`${files.length} ${files.length === 1 ? "file" : "files"}`))
    .child(div().flex_1().min_h(0).relative()
      .child(v_flex().id("diff-files").absolute().inset_0().overflow_y_scroll().gap(2).children(files.map(row)))
      .child(Scrollbar.vertical("diff-files").absolute().inset_0()));
}

// A note, or the field for a new one.
//   actions: buttons for its right side. body: its words, or the field.
export const noteBox = (t, id, where, body, actions) => h_flex().id(id).flex_none().mx(12).my(4).px(12).py(8).gap(12).items_center().flex_wrap().rounded(RADIUS.card).bg(t.raised)
  .child(v_flex().flex_1().min_w(160).gap(2).child(div().text_size(TEXT.meta).font_semibold().child(`Your note on ${where}`)).child(body))
  .children(actions);

// The whole pane.
//   title, subtitle: the work on review. code: the open file's lines. notes: elements, or none.
//   bar: the bottom row. show(path): its hidden characters written out. beside: whether the files
//   have room beside the lines; without it they are a short list above them.
export function diffLook(t, { title, subtitle, path, code, notes, bar, mono, show, beside = true, ...rest }) {
  return v_flex().size_full().min_h(0)
    .child(h_flex().h(40).flex_none().px(16).gap(12).items_center().border_b(1).border_color(t.border)
      .child(div().flex_shrink(1).min_w(0).max_w(420).truncate().font_semibold().child(title))
      .child(div().flex_1().min_w(0).truncate().text_color(t.dim).child(subtitle)))
    .child(tabs(t, rest))
    .children([commitLine(t, rest)].filter(Boolean))
    .child((beside ? h_flex() : v_flex()).flex_1().min_h(0)
      .child(fileList(t, { ...rest, open: path, mono, show, beside }))
      .child(v_flex().flex_1().min_h(0).when(beside, (el) => el.min_w(rest.minCode).h_full()).when(!beside, (el) => el.w_full())
        // The open file's whole path, wrapped: the list cuts it, and its end decides what runs it.
        .when(Boolean(path), (el) => el.child(div().id("diff-path").flex_none().w_full().min_w(0).px(16).pt(12).text_size(TEXT.meta).text_color(t.dim).font_family(mono).whitespace_normal().child(show(path))))
        .child(code)))
    .children(notes ? [notes] : [])
    .child(bar);
}
