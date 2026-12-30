// FORK(text-menu): the right-click menu and the keys of the Queue's rows (rowkeys.js), under a theme with the look's colors.

import { ScrollHandle } from "gpui-base";
import { agents, run } from "herdr";
import { Filter } from "astrolabe/rowfilter.js";
import { LINE, copy, item, open, rows } from "astrolabe/rowkeys.js";
import { HARNESS_LABEL, agentFor, ordered } from "./queue.js";

// A task's items. Return opens the issue, or what stands for it; it never starts an agent.
export function taskItems(view, id) {
  const task = (view.tasks ?? []).find((x) => x.id === id);
  if (!task) return [];
  const agent = task.state === "ready" ? null : agentFor(task, agents()), away = view.away(id), link = task.url ?? task.pr?.url;
  const start = (harness, label = `Start with ${HARNESS_LABEL[harness]}`) => item(label, (cx) => {
    const now = (view.tasks ?? []).find((x) => x.id === id); // the tracker may have been read since
    if (now?.state === "ready") view.hand(now, harness, cx);
  }, { off: away });
  const ways = [
    agent && ["Go to agent", () => view.openAgent(agent)],
    task.pr && [`Open PR ${task.pr.number}`, () => view.openPr(task)],
    task.url && [`Open in ${view.config?.tracker ?? "the tracker"}`, () => run("browser.open", { url: task.url, place: "right" })],
  ].filter(Boolean);
  return [
    ...(task.state !== "ready" ? [] : task.needsSpec ? [start("spec", "Write the spec first")] : [start("claude"), start("codex")]),
    // Return is the row's last way on: the issue where its page is known.
    ...ways.map(([label, go], i) => (i === ways.length - 1 ? open(go, label) : item(label, go))),
    LINE,
    link && copy("Copy link", link),
    copy("Copy issue number", task.id, { long: Boolean(link) }),
  ];
}

// FORK(row-picks): the items of several tasks.
const PAGES = 10; // more tabs than this at once is a slip
function manyItems(view, ids) {
  const tasks = ids.map((id) => (view.tasks ?? []).find((x) => x.id === id)).filter(Boolean), n = tasks.length;
  const links = tasks.map((task) => task.url ?? task.pr?.url), pages = tasks.map((task) => task.url);
  const sites = new Set(pages.map((url) => String(url).split("/")[2])); // the words name one tracker
  return [
    // A tab each: beside the queue they would share its width.
    pages.every(Boolean) && sites.size === 1 && { ...open(() => pages.forEach((url, i) => run("browser.open", { url, place: "tab", focus: i === 0 })), `Open ${n} in ${view.config?.tracker ?? "the tracker"}`), off: n > PAGES },
    LINE,
    links.every(Boolean) && copy(`Copy ${n} links`, links.join("\n"), { lines: true }),
    copy(`Copy ${n} issue numbers`, tasks.map((task) => task.id).join("\n"), { long: links.every(Boolean), lines: true }),
  ];
}

// In init(): the rows, and what hears their keys.
export function queueKeys(view, cx) {
  view.scroll = ScrollHandle.new();
  view.places = new Map(); // task id -> its place in the scroll
  view.list = rows(cx, (id) => taskItems(view, id), { group: (ids) => manyItems(view, ids), moved: (id) => view.scroll.scroll_to_item(view.places.get(id) ?? 0) });
  view.filter = new Filter({ mod: "astrolabe-queue", list: view.list, can: () => view.tasks !== null, top: () => view.scroll.scroll_to_item(0), back: () => view.list.handle.focus() }); // FORK(filter)
  return (text, cx) => view.filter.hear(text, cx) || view.list.hear(text, cx);
}

// FORK(filter): the tasks to draw, in order, and the filter's box over them.
export function taskRows(view, t) {
  const { filter, tasks, only } = view, all = ordered(tasks, only);
  const shown = filter.words ? all.filter((task) => filter.has(`${task.id} ${task.title}`)) : all;
  filter.settle(shown.map((task) => task.id));
  return { shown, bar: filter.shown ? [filter.bar(t, shown.length, all.length)] : [] };
}
