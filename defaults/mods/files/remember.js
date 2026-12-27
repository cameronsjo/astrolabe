// FORK(files-remember): a folder opens as it was left, also after a restart: its open folders, the open file, and
// how far down each was scrolled. Kept in shared `files.places`, on this computer: names of folders and files, never
// what is in them. What is gone is skipped. A pane opened on a file (props().file) keeps to that file, and says nothing here.
//
//   { "[machine, folder]": { folders, file, top, row, at } }
//   top: the file's scroll, as its view says it (pixels, or a place in a Markdown file's text). row: the last whole row in sight.

import { props, readTextFile, setShared, shared } from "herdr";

const KEY = "files.places";
const PLACES = 40, FOLDERS = 100; // folders kept, and open ones in each
const LOOK = 500; // how often what is on screen is looked at; it is written once it has stood still for one more look
const SETTLES = 1000; // how long after a file is drawn again its scroll is not yet its own
const ROW = 28, PAD = 8; // fileslook.js's rows, in the pixels a scroll handle counts in

const under = (root, path) => `${root.endsWith("/") ? root : root + "/"}${path}`;
const idOf = (root, on) => JSON.stringify([on ?? null, root]);
const upOf = (path) => path.slice(0, Math.max(0, path.lastIndexOf("/")));
const inside = (path) => typeof path === "string" && path !== "" && !/^[\\/]|(^|[\\/])\.\.([\\/]|$)/.test(path);
const count = (n) => (Number.isFinite(n) && n > 0 ? n : 0);

// What was kept for a folder, or null. Parents come before what is in them, and nothing without its parent.
export function placeOf(all, id) {
  const p = all && Object.hasOwn(all, id) ? all[id] : null;
  if (!p || typeof p !== "object") return null;
  const open = new Set();
  for (const path of (Array.isArray(p.folders) ? p.folders : []).filter(inside).sort((a, b) => a.split("/").length - b.split("/").length).slice(0, FOLDERS)) if (!upOf(path) || open.has(upOf(path))) open.add(path);
  return { folders: [...open], file: inside(p.file) ? p.file : null, top: count(p.top), row: inside(p.row) ? p.row : null };
}

const says = (place) => Boolean(place.folders.length || place.file || place.row);

// The kept ones with this in, the ones used last; one with nothing to say is left out.
export function keep(all, id, place, now) {
  const { [id]: _, ...rest } = all && typeof all === "object" ? all : {};
  if (says(place)) rest[id] = { ...place, at: now };
  return Object.fromEntries(Object.entries(rest).sort(([, a], [, b]) => (b?.at ?? 0) - (a?.at ?? 0)).slice(0, PLACES));
}

export function remember(view, cx) {
  const own = () => typeof props()?.file === "string";
  let back = null; // what is still to be brought back: { root, on, row, file (being looked for) }
  let row = null, before = "", written = "";

  // The last row that is whole on screen: going to it from the top scrolls as far.
  const lastRow = () => {
    if (back?.row) return back.row;
    if (!view.treeDrawn || view.filter.words) return row; // out of sight, it is where it was
    const y = view.scroll.offset().y;
    if (!(y > 0)) return null;
    const last = Math.floor((y + view.scroll.viewport_size().height - PAD) / ROW) - 1;
    let found = row;
    for (const [path, i] of view.places) if (i <= last) found = path;
    return found;
  };
  const top = () => {
    const was = view.reopened;
    if (was?.file === view.file) return was.top;
    return Math.round(count(view.code ? view.code.scroll_y() : view.markdown != null ? view.find.scrolled : 0));
  };
  const save = (leaving) => {
    const { root, on } = view;
    if (!root || own() || view.error || back?.file || !view.entries.has("")) return;
    row = lastRow();
    const file = view.fileError ? null : view.file ?? null;
    const place = { folders: [...view.folders].slice(0, FOLDERS), file, top: file ? top() : 0, row }, id = idOf(root, on), text = JSON.stringify([id, place]);
    const still = text === before;
    before = text;
    if (text === written || !(still || leaving)) return;
    written = text;
    const all = shared(KEY);
    if (says(place) || (all && Object.hasOwn(all, id))) setShared(KEY, keep(all, id, place, Date.now()));
  };

  // main.js goes to another folder → what to open in it, or undefined.
  view.recall = (root, on, cx) => {
    save(true);
    back = view.reopened = null;
    row = null; before = "";
    const place = !root || own() ? null : placeOf(shared(KEY), idOf(root, on));
    written = place ? JSON.stringify([idOf(root, on), place]) : "";
    if (!place) return undefined;
    const mine = back = { row: place.row, file: place.file };
    if (place.file) cx.spawn(async (cx) => {
      const text = await readTextFile(under(root, place.file), { on: on ?? null }).catch(() => null);
      if (back !== mine) return; // gone on to another folder
      mine.file = null;
      if (text === null || view.file) return; // it is gone, or the person opened another
      view.show(place.file, cx);
      view.reopened = { file: place.file, top: place.top }; // until goBack has drawn it there: in a tab behind, that is later
      cx.notify();
    });
    return { folders: place.folders };
  };

  // An open folder that isn't there any more, once the one it is in was read again: it is closed, not an error.
  view.gone = (path) => {
    if (!path || !view.folders.has(path)) return Boolean(path);
    const name = path.slice(path.lastIndexOf("/") + 1);
    if (view.entries.get(upOf(path))?.some((e) => e.dir && e.name === name)) return false;
    for (const folder of [...view.folders]) if (folder === path || folder.startsWith(`${path}/`)) { view.folders.delete(folder); view.entries.delete(folder); }
    return true;
  };

  // In every render: scrolls to where it was, once what it scrolls is there.
  view.goBack = (cx) => {
    const was = view.reopened, code = view.code;
    if (was && was.file !== view.file) view.reopened = null;
    else if (was && !was.went && (code || view.markdown != null)) {
      was.went = true;
      cx.spawn(async (cx) => {
        await cx.sleep(50); // laid out once, so it can scroll
        if (code && view.code === code && was.top > 0) code.scroll_y(was.top);
        await cx.sleep(SETTLES);
        if (view.reopened === was) view.reopened = null;
      });
    }
    const mine = back;
    if (!mine?.row || mine.going || view.loading) return;
    mine.going = true;
    cx.spawn(async (cx) => {
      await cx.sleep(50);
      mine.going = false;
      if (back !== mine || !view.treeDrawn || view.filter.words) return; // a file covers the tree: when it is back
      if (view.places.has(mine.row)) view.scroll.scroll_to_item(view.places.get(mine.row));
      row = mine.row; mine.row = null;
      cx.notify();
    });
  };

  cx.timer.every(LOOK, () => save(false));
}
