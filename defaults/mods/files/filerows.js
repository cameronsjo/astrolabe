// FORK(text-menu): the right-click menu and the keys of the Files tree (rowkeys.js), under a theme with the look's colors.

import { ScrollHandle, TextView } from "gpui-base";
import { exec, focused, notify, panes, run, shared, window } from "herdr";
import { Find } from "./find.js";
import { Filter } from "./rowfilter.js";
import { look } from "./everyfile.js";
import { LINE, copy, item, open, rows } from "./rowkeys.js";

const under = (root, path) => `${root.endsWith("/") ? root : root + "/"}${path}`;
const MARKDOWN = /\.(md|markdown)$/i;

// In every render: which terminal pane had the keyboard last. Using Files takes it away.
export function noteTerminal(view) {
  view.lastPane = panes().find((p) => p.focused && p.terminal)?.pane ?? view.lastPane;
}

// The pane whose terminal a path can go in: in this tab, on the machine the files are on, and the last one used or the only
// one. Never a guess between two: one may be an agent waiting for Return.
function terminalFor(view) {
  const tab = focused()?.tab, machine = (address) => (address.includes("/") ? address.split("/")[0] : null);
  if (panes().some((p) => p.tab === tab && p.zoomed && !p.terminal)) return null; // this pane fills the tab
  const here = panes().filter((p) => p.tab === tab && p.terminal && machine(p.terminal) === (view.on ?? null)).map((p) => p.pane);
  return here.includes(view.lastPane) ? view.lastPane : here.length === 1 ? here[0] : null;
}

function showInFinder(full) {
  exec("open", ["-R", full], { timeout: 10000 }).catch(() => ({ code: -1 })) // raw-exec: answers at once
    .then((r) => { if (r.code !== 0) notify({ title: "Couldn't show it in Finder", body: "It may have moved since the list was read.", level: "error" }); });
}

// A row's items. ways: what fileslook.js does for a click elsewhere: beside(path), change(path).
export function fileItems(view, path, ways) {
  const dir = Boolean(view.entries.get(path.slice(0, Math.max(0, path.lastIndexOf("/"))))?.find((e) => e.name === path.slice(path.lastIndexOf("/") + 1))?.dir);
  const full = under(view.root, path), pane = terminalFor(view);
  return [
    dir ? open((cx) => view.toggle(path, cx), view.folders.has(path) ? "Close folder" : "Open folder") : open((cx) => { view.show(path, cx); cx.notify(); }),
    !dir && MARKDOWN.test(path) && item("Open beside", () => ways.beside(path)),
    !dir && Boolean(view.branch?.committed.has(full)) && item("See the change", () => ways.change(path)),
    LINE,
    copy("Copy path", path, { exact: true }),
    copy("Copy full path", full, { long: true, exact: true }),
    pane && item("Put path in the terminal", () => run("terminal.put_path", { path: full, pane, on: view.on })),
    LINE,
    !view.on && window()?.platform === "macos" && item("Show in Finder", () => showInFinder(full)),
  ];
}

// In init(): the rows, and what hears their keys.
export function fileKeys(view, cx, ways) {
  view.scroll = ScrollHandle.new();
  view.places = new Map(); // path -> its place in the scroll
  view.list = rows(cx, (path) => fileItems(view, path, ways(view)), { moved: (path) => (view.filter.words && view.hits ? view.matchScroll : view.scroll).scroll_to_item(view.places.get(path) ?? 0) });
  // FORK(find): in the open file. A code file gets the keyboard back from the bar; drawn markdown can only hand it to the box around it.
  view.handle = cx.focus_handle();
  view.find = new Find({ can: () => Boolean(view.file) && (view.markdown != null || Boolean(view.code)), code: () => view.code, back: () => view.handle.focus() });
  // FORK(filter): over the tree. With a file open ⌘F finds words in it, so there it is typing alone that filters.
  view.matchScroll = ScrollHandle.new(); // its own, so the tree is where it was when the filter goes
  view.filter = new Filter({ mod: "files", list: view.list, can: () => view.treeDrawn, top: () => view.matchScroll.scroll_to_item(0), finds: () => !view.file, back: () => view.list.handle.focus(), typed: (cx) => look(view, cx) });
  return (text, cx) => view.filter.hear(text, cx) || view.find.hear(text, cx) || view.list.hear(text, cx);
}

// FORK(find): the open file, under any theme: `el` holds what is drawn, and Find's bar lies over it.
export const openText = (view, el, t, cx) => view.find.area(el.track_focus(view.handle), t, cx);
export const openMarkdown = (view, t) => view.find.mark(TextView.markdown("files-markdown", view.markdown).scrollable(true).selectable(true).size_full(), t, view.file);

// The settings lines at the top of a Markdown file, as code. Drawn as Markdown, the rule under them turns them into a heading.
// They start right under the first rule, or under comments there; a doc that only opens with a rule stays as it is.
const FRONT = /^\uFEFF?---[ \t]*\r?\n((?:#[^\r\n]*\r?\n)*[\w"'][\w "'./-]*:(?:[ \t]|\r?\n)[\s\S]*?)\r?\n---[ \t]*(?=\r?\n|$)/;
export function withFrontMatter(text) {
  const found = FRONT.exec(text);
  if (!found) return text;
  const longest = (found[1].match(/`+/g) ?? []).reduce((n, run) => Math.max(n, run.length + 1), 3), fence = "`".repeat(longest);
  return `${fence}yaml\n${found[1]}\n${fence}${text.slice(found[0].length)}`;
}

// Opens a Markdown file beside this pane, or in a tab where the focused terminal can't split. Doc reads it on the Astrolabe
// layout, as it does for a link in a terminal; a layout without Doc keeps the plain viewer.
export function openReader(file, on) {
  const args = { mod: shared("layout") === "astrolabe" ? "astrolabe-doc" : "markdown", props: { file, on } };
  focused()?.pane === null ? run("tab.new", args) : run("pane.split", { direction: "right", ...args });
}
