// FORK(astrolabe-queue): the Work queue when the theme names the look's colors (parts.js look): what
// is ready as the headline, then each state's tasks as rows on a three-stop track. main.js reads the
// tracker and hands tasks off; this draws what it holds and runs only the callbacks it is given.

import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { TEXT, RADIUS, brighten, dimMore, liftText, sink, widthFits } from "./tokens.js";
import { HEADLINE, look, stepLine } from "./parts.js";
import { STATES, STATE_LABEL, agentFor, counts, headline, ordered, trackOf } from "./queue.js";

// From these widths up a row holds: its actions in line with the title when they are under it, its
// actions beside its title, the track, a longer track. Above the rows, the states sit beside the
// headline from `head` up.
export const QUEUE_CUTS = Object.freeze({ indent: 360, beside: 560, track: 700, head: 880, long: 960 });

function filter(t, { tasks, only, onFilter }) {
  const n = counts(tasks);
  const tab = (state, label, count) => div().id(`queue-chip-${state ?? "all"}`).flex_none().h(32).px(12).flex().items_center().rounded(RADIUS.control).cursor_pointer()
    .when(only === state, (el) => el.bg(t.raised).font_semibold().text_color(t.foreground))
    .when(only !== state, (el) => el.text_color(t.dim).hover(liftText(t)).active(sink))
    .on_click((_e, cx) => onFilter(state, cx)).child(`${label} ${count}`);
  return h_flex().id("queue-filter").flex_none().gap(4).flex_wrap().child(tab(null, "All", tasks.length)).children(STATES.map((s) => tab(s, STATE_LABEL[s], n[s])));
}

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
    .child(div().w(view.idWidth).flex_none().truncate().font_family(view.mono).text_color(t.dim).child(task.id))
    .child(div().flex_1().min_w(0).truncate().font_medium().child(task.title));
  return div().id(id).flex().flex_none().min_h(52).py(8).gap(beside ? 24 : 8).when(!last, (el) => el.border_b(1).border_color(t.border)).tooltip(`${task.id} ${task.title}`)
    .when(beside, (el) => el.items_center()).when(!beside, (el) => el.flex_col().justify_center())
    .child(name).children(track ? [div().flex_none().child(track)] : []).child(beside || !fits.indent ? actions : h_flex().gap(16).child(div().w(view.idWidth).flex_none()).child(actions.flex_1().min_w(0))); // under the title
}

// The pane under a theme with the look's colors.
//   tasks, only, all: the tasks, the state shown alone or null, the agents. fits: widthFits of QUEUE_CUTS.
//   where: the line under the headline. notes: [{ id, text, error }] above the rows. foot: a line under them, or null.
//   stale: what the last read says when it failed or is slow (actions.js), or null.
//   offers(task): a ready task's buttons. The rest: what a click does, and the words behind a link.
export function queueLook(t, held) {
  // The ids' column fits the longest one shown, within reason (13 px mono is about 8 px a letter).
  const view = { ...held, idWidth: Math.min(160, Math.max(72, ...held.tasks.map((task) => task.id.length * 8 + 4))) };
  const { tasks, only, where, notes, stale, foot, fits } = view, wide = fits.track;
  const pad = wide ? 32 : 16, shown = ordered(tasks, only);
  const size = wide ? HEADLINE.size : TEXT.display, line = wide ? HEADLINE.line : 40;
  const section = (state) => {
    const rows = shown.filter((task) => task.state === state);
    return rows.length ? [div().id(`queue-section-${state}`).flex_none().pt(24).pb(8).font_semibold().text_color(view.hue).border_b(1).border_color(t.border).child(STATE_LABEL[state]), ...rows.map((task, i) => row(t, task, view, i === rows.length - 1))] : [];
  };
  return v_flex().size_full().min_h(0)
    .child(h_flex().id("queue-head").flex_none().px(pad).pt(24).gap(16).items_start().when(!fits.head, (el) => el.flex_col())
      .child(v_flex().min_w(0).when(fits.head, (el) => el.flex_1()).when(!fits.head, (el) => el.w_full())
        .child(div().font_family(HEADLINE.face).font_medium().text_size(size).line_height(`${line}px`).child(headline(counts(tasks).ready)))
        .child(div().truncate().text_color(t.dim).child(where)))
      .child(filter(t, view)))
    .children(notes.map((n) => div().id(n.id).flex_none().px(pad).pt(8).text_color(n.error ? t.blocked : t.dim).child(n.text)))
    .children(stale ? [div().id("queue-stale").flex_none().px(pad).pt(8).child(stale)] : [])
    .child(v_flex().id("queue-rows").flex_1().min_h(0).overflow_y_scrollbar().px(pad).pb(24)
      .children(shown.length ? STATES.flatMap(section) : [div().py(24).text_color(t.dim).child(only ? `Nothing ${STATE_LABEL[only].toLowerCase()}.` : "No tasks for this project.")])
      .children(foot ? [div().flex_none().py(12).text_size(TEXT.meta).text_color(t.dim).child(foot)] : []));
}
