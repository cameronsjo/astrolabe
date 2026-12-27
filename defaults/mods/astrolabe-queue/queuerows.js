// FORK(text-menu): the right-click menu and the keys of the Queue's rows (rowkeys.js), under a theme with the look's colors.

import { ScrollHandle } from "gpui-base";
import { agents, run } from "herdr";
import { LINE, copy, item, open, rows } from "./rowkeys.js";
import { HARNESS_LABEL, agentFor } from "./queue.js";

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

// In init(): the rows, and what hears their keys.
export function queueKeys(view, cx) {
  view.scroll = ScrollHandle.new();
  view.places = new Map(); // task id -> its place in the scroll
  view.list = rows(cx, (id) => taskItems(view, id), { moved: (id) => view.scroll.scroll_to_item(view.places.get(id) ?? 0) });
  return (text, cx) => view.list.hear(text, cx);
}
