// FORK(text-menu): the right-click menu and the keys of the Diff pane: the open file's lines, and the menu of
// the files beside them and of the pull request (rowkeys.js), and Find in those lines (find.js). A line is "<rowsGen>:<index>", as its list names it, a file "file:<path>".

import { div } from "gpui-kit";
import { ScrollHandle, VirtualListScrollHandle } from "gpui-base";
import { run } from "herdr";
import { githubUrl, visible } from "./review.js";
import { Find, WIDE } from "astrolabe/find.js";
import { Filter } from "astrolabe/rowfilter.js";
import { LINE, copy, copyPaths, item, open, rows } from "astrolabe/rowkeys.js";
import { note, places } from "astrolabe/rowplaces.js"; // FORK(row-picks)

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
  ...(named(path) ? places(view, [full(view, path)]) : []),
];

// FORK(row-picks): the items of several files.
const manyItems = (view, paths) => [
  copyPaths(`Copy ${paths.length} paths`, paths),
  copyPaths(`Copy ${paths.length} full paths`, paths.map((path) => full(view, path)), { long: true }),
  ...places(view, paths.map((path) => full(view, path))),
];
// A header stands where git's text named no path.
const named = (path) => !path.startsWith("diff --git ");

const prItems = (view) => {
  const url = githubUrl(view.pr?.url);
  return url ? [open(() => run("browser.open", { url, place: "right" }), "Open on GitHub"), LINE, copy("Copy link", url)] : [];
};

// The pane's top row, which names the pull request on review. A click on it leaves the keys on their line.
export const prRow = (view, t, el) => el.relative().on_mouse_down("right", (_e, cx) => view.list.press(PR, cx)).children(view.list.mark(t, PR, null));
// FORK(drag-files): dragged, it is the path here, whatever version the pane shows.
export const fileRow = (view, t, path, el) => view.list.row(t, FILE + path, !named(path) ? el : view.list.drag(FILE + path, el, (id) => full(view, id.slice(FILE.length)), view.on ?? null), { keys: false });

export const filePicked = (view, path) => view.list.picked.has(FILE + path);
export const fileClick = (view, path, go) => view.list.click(FILE + path, go);

// In init(): the rows, and what hears their keys.
export function diffKeys(view, cx) {
  view.lineScroll = VirtualListScrollHandle.new();
  view.list = rows(cx, (id) => (id === PR ? prItems(view) : id.startsWith(FILE) ? fileItems(view, id.slice(FILE.length)) : lineItems(view, id)),
    { group: (ids) => manyItems(view, ids.map((id) => id.slice(FILE.length))), kin: (id) => (id.startsWith(FILE) && named(id.slice(FILE.length)) ? FILE : null), focus: () => view.handle.focus(),
      moved: (id, place) => (id.startsWith(FILE) ? view.fileScroll.scroll_to_item(place) : view.lineScroll.scroll_to_item(Number(id.split(":")[1]), "center")) });
  // FORK(filter): over the files. ⌘F finds words in the open one, so here it is typing alone that filters.
  view.fileScroll = ScrollHandle.new();
  view.filter = new Filter({ mod: "astrolabe-diff", list: view.list, can: () => view.files.length > 0, top: () => view.fileScroll.scroll_to_item(0), finds: () => false, back: () => view.handle.focus() });
  view.find = findLines(view);
  return (text, cx) => view.filter.hear(text, cx) || view.find.hear(text, cx) || view.list.hear(text, cx);
}

// FORK(find): in the open file's lines, as they are drawn.
function findLines(view) {
  view.sideScroll = ScrollHandle.new();
  let texts = { lines: [] };
  const lines = () => (texts.rows === view.rows ? texts : (texts = { rows: view.rows, of: view.open, lines: view.rows.map((row) => row.text) }));
  return new Find({
    can: () => view.rows.length > 0, lines, back: () => view.handle.focus(),
    top: () => Math.ceil(view.lineScroll.offset().y / (view.lineScroll.content_size().height / view.rows.length)) * WIDE,
    go: (at) => {
      const line = Math.floor(at / WIDE);
      view.lineScroll.scroll_to_item(line, "center");
      view.found = { line, column: at % WIDE };
      view.sideways = true;
    },
  });
}

// A line's text, with the words found marked.
export function lineText(view, text, i, t) {
  const pieces = view.find.pieces(i, t);
  return pieces ? div().flex().children(pieces.map(([part, color]) => div().flex_none().when(Boolean(color), (e) => e.bg(color)).child(part))) : text;
}

// The box that scrolls sideways, on `wide`, what is in it. A box with nothing in it stands where the place found
// is and to its right, where the bar would lie over it, so scrolling to that box shows it. left(place): how far from the left it is, at a guess.
export function sideways(view, el, wide, left) {
  const at = view.find.shown ? view.found : null;
  if (view.sideways) { view.sideways = false; if (at) view.sideScroll.scroll_to_item(1); }
  return el.track_scroll(view.sideScroll).child(wide)
    .when(Boolean(at), (e) => e.child(div().absolute().top(0).left(Math.max(0, left(at) - 60)).w(440).h(1)));
}

// In every render, first: the lines the keys go over are the ones a note can be on, or, while the files are filtered, those files.
export function startRows(view) {
  const { filter } = view, place = `${view.on ?? ""} ${view.root ?? ""}`;
  filter.keep(place);
  note(view);
  view.shownFiles = filter.words ? view.files.filter((f) => filter.has(visible(f.path))) : view.files;
  // The files stay the same rows when another one opens or the pane reads again; the lines don't.
  view.list.start(`${place} ${view.targetKey()} ${view.rangeKey()}${filter.words ? " files" : ""}`);
  if (view.lineIds && view.lineIds.gen !== view.rowsGen) view.list.gone((id) => id !== PR && !id.startsWith(FILE));
  if (!view.lineIds || view.lineIds.gen !== view.rowsGen) view.lineIds = { gen: view.rowsGen, ids: view.rows.flatMap((row, i) => (row.number === undefined ? [] : [`${view.rowsGen}:${i}`])) };
  if (filter.words) {
    const ids = view.shownFiles.map((f) => FILE + f.path);
    filter.settle(ids);
    view.list.hold(view.list.at?.startsWith(`${view.rowsGen}:`) ? view.lineIds.ids : ids); // a line pressed since has the keys
    return;
  }
  view.list.hold(view.lineIds.ids);
}
