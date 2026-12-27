// FORK(text-menu): the right-click menu and the keys of the Diff pane: the open file's lines, and the menu of
// the files beside them and of the pull request (rowkeys.js). A line is "<rowsGen>:<index>", as its list names it, a file "file:<path>".

import { VirtualListScrollHandle } from "gpui-base";
import { run } from "herdr";
import { githubUrl } from "./review.js";
import { LINE, copy, item, open, rows } from "./rowkeys.js";

const FILE = "file:";
const PR = "pr";
const full = (view, path) => `${view.root}/${path}`;

// The file in a Files pane beside this one, at a line. It shows the disk's copy, so there is a line only when
// the new side is the commit checked out here.
const openHere = (view, path, line) => run("pane.split", { direction: "right", mod: "files", props: { bare: true, folder: view.root, on: view.on ?? null, file: path, ...(line ? { line } : {}) } });

function lineItems(view, id) {
  const [gen, i] = id.split(":").map(Number), row = gen === view.rowsGen ? view.rows[i] : null, path = view.open;
  if (!row || row.number === undefined || !path) return [];
  return [
    open((cx) => view.startNote(row, cx), "Add a note"),
    item("Open file here", () => openHere(view, path, row.side !== "old" && view.localHead && view.range?.to === view.localHead ? row.number : null)),
    LINE,
    copy("Copy line", row.raw ?? row.text, { lines: true }),
    copy("Copy path and line", `${path}:${row.number}`, { long: true, exact: true }),
  ];
}

const fileItems = (view, path) => [
  open((cx) => view.pick(path, cx)),
  item("Open file beside", () => openHere(view, path)),
  LINE,
  copy("Copy path", path, { exact: true }),
  copy("Copy full path", full(view, path), { long: true, exact: true }),
];

const prItems = (view) => {
  const url = githubUrl(view.pr?.url);
  return url ? [open(() => run("browser.open", { url, place: "right" }), "Open on GitHub"), LINE, copy("Copy link", url)] : [];
};

// The pane's top row, which names the pull request on review. A click on it leaves the keys on their line.
export const prRow = (view, t, el) => el.relative().on_mouse_down("right", (_e, cx) => view.list.press(PR, cx)).children(view.list.mark(t, PR, null));
export const fileRow = (view, t, path, el) => view.list.row(t, FILE + path, el, { keys: false });

// In init(): the rows, and what hears their keys.
export function diffKeys(view, cx) {
  view.lineScroll = VirtualListScrollHandle.new();
  view.list = rows(cx, (id) => (id === PR ? prItems(view) : id.startsWith(FILE) ? fileItems(view, id.slice(FILE.length)) : lineItems(view, id)),
    { moved: (id) => view.lineScroll.scroll_to_item(Number(id.split(":")[1]), "center") });
  return (text, cx) => view.list.hear(text, cx);
}

// In every render, first: the lines the keys go over are the ones a note can be on.
export function startRows(view) {
  view.list.start(`${view.on ?? ""} ${view.root ?? ""} ${view.rowsGen ?? 0}`);
  if (!view.lineIds || view.lineIds.gen !== view.rowsGen) view.lineIds = { gen: view.rowsGen, ids: view.rows.flatMap((row, i) => (row.number === undefined ? [] : [`${view.rowsGen}:${i}`])) };
  view.list.hold(view.lineIds.ids);
}
