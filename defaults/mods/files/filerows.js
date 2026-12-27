// FORK(text-menu): the right-click menu and the keys of the Files tree (rowkeys.js), under a theme with the look's colors.

import { ScrollHandle } from "gpui-base";
import { exec, focused, notify, panes, run, window } from "herdr";
import { LINE, copy, item, open, rows } from "./rowkeys.js";

const under = (root, path) => `${root.endsWith("/") ? root : root + "/"}${path}`;
const MARKDOWN = /\.(md|markdown)$/i;

// The terminal a path can go in: one beside this pane, on the machine the files are on. The one with the keys last wins.
function terminalFor(on) {
  const tab = focused()?.tab, machine = (address) => (address.includes("/") ? address.split("/")[0] : null);
  const here = panes().filter((p) => p.tab === tab && p.terminal && machine(p.terminal) === (on ?? null));
  return (here.find((p) => p.focused) ?? here[0])?.terminal ?? null;
}

function showInFinder(full) {
  exec("open", ["-R", full], { timeout: 10000 }).catch(() => ({ code: -1 })) // raw-exec: answers at once
    .then((r) => { if (r.code !== 0) notify({ title: "Couldn't show it in Finder", body: "It may have moved since the list was read.", level: "error" }); });
}

// A row's items. ways: what fileslook.js does for a click elsewhere: beside(path), change(path).
export function fileItems(view, path, ways) {
  const dir = Boolean(view.entries.get(path.slice(0, Math.max(0, path.lastIndexOf("/"))))?.find((e) => e.name === path.slice(path.lastIndexOf("/") + 1))?.dir);
  const full = under(view.root, path), terminal = terminalFor(view.on);
  return [
    dir ? open((cx) => view.toggle(path, cx), view.folders.has(path) ? "Close folder" : "Open folder") : open((cx) => { view.show(path, cx); cx.notify(); }),
    !dir && MARKDOWN.test(path) && item("Open beside", () => ways.beside(path)),
    !dir && Boolean(view.branch?.committed.has(full)) && item("See the change", () => ways.change(path)),
    LINE,
    copy("Copy path", path),
    copy("Copy full path", full, { long: true }),
    terminal && item("Put path in the terminal", () => { run("terminal.put_path", { path: full, terminal }); run("pane.focus", { terminal }); }),
    LINE,
    !view.on && window()?.platform === "macos" && item("Show in Finder", () => showInFinder(full)),
  ];
}

// In init(): the rows, and what hears their keys.
export function fileKeys(view, cx, ways) {
  view.scroll = ScrollHandle.new();
  view.places = new Map(); // path -> its place in the scroll
  view.list = rows(cx, (path) => fileItems(view, path, ways(view)), { moved: (path) => view.scroll.scroll_to_item(view.places.get(path) ?? 0) });
  return (text, cx) => view.list.hear(text, cx);
}
