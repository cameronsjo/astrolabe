// FORK(row-picks): where the files of a pane's rows can go in one step: a message in Chat, as mentions, or a
// terminal's prompt, as paths. Nothing is sent. Every mod that uses it keeps a byte-for-byte copy
// (scripts/fork/astrolabe-rowkeys.test.ts holds the copies equal).
//
//   in render:         note(view)
//   in a row's items:  ...places(view, [full paths])

import { focused, panes, run } from "herdr";
import { item } from "./rowkeys.js";

const CHAT = "astrolabe-session";

// In every render: which terminal and which Chat had the keyboard last. Using this pane takes it away.
export function note(view) {
  const at = panes().find((p) => p.focused);
  if (at?.terminal) view.lastPane = at.pane;
  if (at?.mod === CHAT) view.lastChat = at.pane;
}

// The pane in this tab a file can go in, the last one used or the only one. Never a guess between two: one may be
// an agent waiting for Return.
function only(fits, last) {
  const tab = focused()?.tab, all = panes().filter((p) => p.tab === tab);
  if (all.some((p) => p.zoomed && !p.terminal)) return null; // this pane fills the tab
  const here = all.filter(fits).map((p) => p.pane);
  return here.includes(last) ? last : here.length === 1 ? here[0] : null;
}
const machine = (address) => (address.includes("/") ? address.split("/")[0] : null);

export function places(view, files) {
  const on = view.on ?? null, n = files.length, path = n > 1 ? files : files[0];
  // Chat's agent is on this computer; a terminal has to be on the files' own.
  const chat = on === null && only((p) => p.mod === CHAT, view.lastChat), pane = only((p) => p.terminal && machine(p.terminal) === on, view.lastPane);
  return [
    chat && item(n > 1 ? `Mention ${n} in Chat` : "Mention in Chat", () => run("terminal.put_path", { path, pane: chat })),
    pane && item(n > 1 ? `Put ${n} paths in the terminal` : "Put path in the terminal", () => run("terminal.put_path", { path, pane, on: view.on })),
  ];
}
