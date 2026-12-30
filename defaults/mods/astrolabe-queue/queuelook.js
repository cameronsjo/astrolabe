// FORK(astrolabe-queue): the Work queue when the theme names the look's colors (parts.js look): what
// is ready as the headline, then each state's tasks as rows on a three-stop track. main.js reads the
// tracker and hands tasks off; this draws what it holds and runs only the callbacks it is given.

import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { TEXT, brighten, dimMore, tall } from "astrolabe/tokens.js";
import { HEADLINE, look, stepLine } from "astrolabe/parts.js";
import { STATES, STATE_LABEL, agentFor, counts, headline, trackOf } from "./queue.js";

// From these widths up a row holds: its actions in line with the title when they are under it, its
// actions beside its title, the track, a longer track.
export const QUEUE_CUTS = Object.freeze({ indent: 360, beside: 560, track: 700, long: 960 });

// What the row says about its task, and the ways on from it.
function ways(t, task, agent, id, { offers, prLabel, onAgent, onPr, agentTip }) {
  const own = look(t);
  if (task.state === "ready") return offers(task);
  const toPr = task.state === "in_review" && task.pr;
  const link = (key, words, tip, go) => div().id(`${id}-${key}`).flex_none().underline().cursor_pointer().hover(brighten(t)).active(dimMore).tooltip(tip).on_click((_e, cx) => go(cx)).child(words);
  const needs = agent?.status === "blocked", on = agent && (task.state === "in_progress" || needs || agent.status === "working"); // "Done" on a task in review would read as the task's
  const word = needs ? "Needs you" : on ? agent.status[0].toUpperCase() + agent.status.slice(1) : !agent && task.state === "in_progress" ? "No agent here" : null;
  return [
    word && div().flex_none().text_color(needs ? own.needs : t.dim).child(word),
    agent && (needs || !toPr) && link("agent", "Go to agent", agentTip(task, agent), () => onAgent(agent)),
    toPr && link("pr", `Open PR ${task.pr.number}`, prLabel(task, agent), () => onPr(task)),
  ].filter(Boolean);
}

function row(t, task, view, last) {
  const { fits, hue, all } = view, id = `queue-row-${task.id}`, agent = task.state === "ready" ? null : agentFor(task, all);
  const { beside } = fits;
  const track = fits.track ? stepLine(t, trackOf(task.state), { hue: task.state === "ready" ? t.muted : hue, waiting: agent?.status === "blocked", wide: fits.long ? 200 : 120, says: STATE_LABEL[task.state] }) : null;
  const actions = h_flex().flex_none().gap(12).items_center().flex_wrap().when(beside, (el) => el.w(fits.long ? 256 : 232)).children(ways(t, task, agent, id, view));
  const name = h_flex().flex_1().min_w(0).gap(16).items_center().when(!beside, (el) => el.w_full())
    .child(div().w(view.idWidth).flex_none().truncate().font_family(view.mono).text_color(t.dim).child(view.filter.text(t, task.id)))
    .child(div().flex_1().min_w(0).font_medium().child(view.filter.text(t, task.title)));
  return view.list.row(t, task.id, div().id(id).on_click(view.list.click(task.id)), { out: 8 }).flex().flex_none().min_h(tall(52)).py(tall(8)).gap(beside ? 24 : 8).when(!last, (el) => el.border_b(1).border_color(t.border)).tooltip(`${task.id} ${task.title}`)
    .when(beside, (el) => el.items_center()).when(!beside, (el) => el.flex_col().justify_center())
    .child(name).children(track ? [div().flex_none().child(track)] : []).child(beside || !fits.indent ? actions : h_flex().gap(16).child(div().w(view.idWidth).flex_none()).child(actions.flex_1().min_w(0))); // under the title
}

// The pane under a theme with the look's colors.
//   tasks, only, all: the tasks, the state shown alone or null, the agents. fits: widthFits of QUEUE_CUTS.
//   rows: the two at the top (main.js). notes: [{ id, text, error }] above the rows. foot: a line under them, or null.
//   stale: what the last read says when it failed or is slow (actions.js), or null.
//   shown, bar, filter: the tasks to draw, the filter's box when it is open, and the filter (rowfilter.js).
//   list, places, scroll: the rows' menu and keys (queuerows.js).
//   offers(task): a ready task's buttons. The rest: what a click does, and the words behind a link.
export function queueLook(t, held) {
  // The ids' column fits the longest one shown, within reason (13 px mono is about 8 px a letter).
  const view = { ...held, idWidth: Math.min(160, Math.max(72, ...held.tasks.map((task) => task.id.length * 8 + 4))) };
  const { tasks, only, shown, filter, notes, stale, foot, fits } = view, wide = fits.track;
  const pad = wide ? 32 : 16;
  const size = wide ? HEADLINE.size : TEXT.display, line = wide ? HEADLINE.line : 40;
  const section = (state) => {
    const rows = shown.filter((task) => task.state === state);
    return rows.length ? [div().id(`queue-section-${state}`).flex_none().pt(24).pb(8).font_semibold().text_color(view.hue).border_b(1).border_color(t.border).child(STATE_LABEL[state]), ...rows.map((task, i) => row(t, task, view, i === rows.length - 1))] : [];
  };
  const placed = [];
  for (const state of STATES) {
    const at = placed.length + 1; // after its heading
    placed.push(...section(state));
    shown.filter((task) => task.state === state).forEach((task, i) => view.places.set(task.id, at + i));
  }
  return v_flex().size_full().min_h(0)
    .children(held.rows)
    .child(div().id("queue-title").flex_none().px(pad).pt(24).font_family(HEADLINE.face).font_medium().text_size(size).line_height(`${line}px`).child(headline(counts(tasks).ready)))
    .children(notes.map((n) => div().id(n.id).flex_none().px(pad).pt(8).text_color(n.error ? t.blocked : t.dim).child(n.text)))
    .children(stale ? [div().id("queue-stale").flex_none().px(pad).pt(8).child(stale)] : [])
    .children(held.bar.map((bar) => div().flex_none().px(pad).pt(12).child(bar)))
    .child(view.list.area(v_flex().id("queue-rows")).track_scroll(view.scroll).flex_1().min_h(0).overflow_y_scrollbar().px(pad).pb(24)
      .children(shown.length ? placed : filter.words ? [filter.none(t, "name or number")] : [div().py(24).text_color(t.dim).child(only ? `Nothing ${STATE_LABEL[only].toLowerCase()}.` : "No tasks for this project.")])
      .children(foot ? [div().flex_none().py(12).text_size(TEXT.meta).text_color(t.dim).child(foot)] : []));
}
