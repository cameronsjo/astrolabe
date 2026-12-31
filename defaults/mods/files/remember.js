// FORK(files-remember): a folder opens as it was left, also after a restart: its open folders, the open file, and
// how far down each was scrolled. Kept in shared `files.places`, on this computer: names of folders and files, never
// what is in them. What is gone is skipped. A pane opened on a file (props().file) keeps to that file, and says nothing here.
//
//   { "[machine, folder]": { folders, file, top, row, at } }
//   top: the file's scroll, as its view says it (pixels, or a place in a Markdown file's text). row: the one at the top of the
//   tree, since how much is in sight changes with the pane.

import { props, readTextFile, setShared, shared } from "herdr";
import { tall } from "astrolabe/tokens.js";

const KEY = "files.places";
const PLACES = 40, FOLDERS = 100; // folders kept, and open ones in each
const LOOK = 500; // how often what is on screen is looked at; it is written once it has stood still for one more look
const SETTLES = 1000; // how long after a file is drawn again its scroll is not yet its own
const TRIES = 20; // a quarter of an hour, then not until the folder is opened again
const AGAIN = 5000; // a file that could not be read (a machine not reached yet) is tried again, each time after twice as long
const FULL = 500; // main.js lists no more of a folder
const ROW = 28, PAD = 8; // fileslook.js's rows, in the pixels a scroll handle counts in; `tall` sizes them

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
  let back = null; // what is still to be brought back: { file, top, row, tree }
  let row = null, before = "", written = "";

  // The row at the tree's top, which may be cut off.
  const topRow = () => {
    if (back?.tree) return back.row;
    if (!view.treeDrawn || view.filter.words) return row; // out of sight, it is where it was
    const first = Math.floor((view.scroll.offset().y - PAD) / tall(ROW));
    let found = null;
    if (first > 0) for (const [path, i] of view.places) if (i <= first) found = path;
    return found;
  };
  // The open file and its scroll. One still to come back is as it was kept.
  const reading = () => {
    if (back?.file && !view.file) return { file: back.file, top: back.top };
    if (view.reopened && view.reopened.file === view.file) return { file: view.file, top: view.reopened.top };
    if (!view.file || view.fileError) return { file: null, top: 0 };
    return { file: view.file, top: Math.round(count(view.code ? view.code.scroll_y() : view.markdown != null ? view.find.scrolled : 0)) };
  };
  const save = (leaving) => {
    const { root, on } = view;
    if (!root || own() || view.error || !view.entries.has("")) return;
    row = topRow();
    const place = { folders: [...view.folders].slice(0, FOLDERS), ...reading(), row }, id = idOf(root, on), text = JSON.stringify([id, place]);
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
    const mine = back = { file: place.file, top: place.top, row: place.row, tree: true };
    if (place.file) cx.spawn(async (cx) => {
      for (let wait = AGAIN, tries = 1; back === mine && mine.file && !view.file; wait = Math.min(wait * 2, 60_000), tries++) {
        let text;
        try { text = await readTextFile(under(root, place.file), { on: on ?? null }); }
        catch {
          if (tries === TRIES) return; // it may never be: it stays kept
          await cx.sleep(wait);
          continue;
        }
        if (back !== mine) return; // gone on to another folder
        if (text === null || view.file || !mine.file) break; // it is gone, or the person opened another
        view.show(place.file, cx);
        view.reopened = { file: place.file, top: place.top }; // until goBack has drawn it there: in a tab behind, that is later
      }
      mine.file = null;
      cx.notify();
    });
    return { folders: place.folders };
  };

  // An open folder that isn't there any more, once the one it is in was read again: it is closed, not an error.
  view.gone = (path) => {
    if (!path || !view.folders.has(path)) return Boolean(path);
    const name = path.slice(path.lastIndexOf("/") + 1), beside = view.entries.get(upOf(path));
    if (beside?.some((e) => e.dir && e.name === name)) return false;
    if (view.limited || beside?.length >= FULL) return true; // it may be one main.js left out: nobody sees it, and it stays open
    for (const folder of [...view.folders]) if (folder === path || folder.startsWith(`${path}/`)) { view.folders.delete(folder); view.entries.delete(folder); }
    return true;
  };

  // The tree goes to its row. A scroll area only brings a row into sight, by the shortest way: from the top, the
  // row a screen further down puts this one at the top.
  const tree = async (mine, cx) => {
    await cx.sleep(50); // drawn once, so it has a height
    const ready = () => back === mine && view.treeDrawn && !view.filter.words && view.places.size > 0;
    if (!ready() || !(view.scroll.viewport_size().height > 0)) return; // a file covers it, say: when it is drawn
    if (view.scroll.offset().y > 0) { // the folder before this one was scrolled
      view.scroll.scroll_to_item(0);
      cx.notify();
      await cx.sleep(50);
      if (!ready()) return;
    }
    const at = view.places.get(mine.row);
    if (at !== undefined) view.scroll.scroll_to_item(Math.min(at + Math.ceil(view.scroll.viewport_size().height / tall(ROW)) - 1, Math.max(...view.places.values())));
    cx.notify();
    await cx.sleep(50);
    row = mine.row; mine.tree = false;
  };

  // In every render: scrolls to where it was, once what it scrolls is there.
  view.goBack = (cx) => {
    const was = view.reopened, code = view.code;
    if (view.file && back) back.file = null; // the person opened one, or it is back
    if (was && was.file !== view.file) view.reopened = null;
    else if (was && !was.went && (code || view.markdown != null)) {
      was.went = true;
      cx.spawn(async (cx) => {
        await cx.sleep(50); // laid out once, so it can scroll
        if (code && view.code === code && was.top > 0) code.scroll_y(was.top);
        await cx.sleep(SETTLES);
        for (let i = 0; !code && was.top > 0 && !view.find.scrolled && i < 10; i++) await cx.sleep(SETTLES); // a long text takes a while to read
        if (view.reopened === was) view.reopened = null;
      });
    }
    const mine = back;
    if (!mine?.tree || mine.going || view.loading || view.error || !view.entries.has("")) return;
    mine.going = true;
    cx.spawn(async (cx) => { try { await tree(mine, cx); } finally { mine.going = false; } });
  };

  cx.timer.every(LOOK, () => save(false));
}
