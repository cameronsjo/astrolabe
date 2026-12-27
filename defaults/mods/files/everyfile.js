// FORK(filter): what the filter of the Files tree looks through: every file under the pane's folder, in folders that
// are open or not, without what git ignores. Outside a repo it is the files the tree has read, since walking a home
// folder is slow and makes a Mac ask for permission.

import { exec } from "herdr";
import { READ } from "./branch.js";

export const SHOWN = 500; // rows drawn
const MOST = 50_000; // files looked through
const SLICE = 5_000; // at a time: one turn of a mod is short

// ls-files' answer -> the paths. A nested repo ends in "/"; a file in a conflict is listed once per side; an answer
// cut short ends inside a name.
export function parseFiles(stdout) {
  const whole = stdout.lastIndexOf("\0") + 1, all = [...new Set(stdout.slice(0, whole).split("\0"))].filter((path) => path && !path.endsWith("/"));
  return { paths: all.slice(0, MOST), more: all.length > MOST || whole < stdout.length };
}

const nameAt = (path) => path.lastIndexOf("/") + 1;

// The paths with `words` in them, those with them in the name first: { paths, count }. pause(): between slices; false stops it.
export async function search(paths, words, pause) {
  const names = [], folders = [];
  let count = 0;
  for (let i = 0; i < paths.length; i++) {
    if (i && i % SLICE === 0 && !(await pause())) return null;
    const small = paths[i].toLowerCase(), at = small.lastIndexOf(words);
    if (at < 0) continue;
    count++;
    const into = at + words.length > nameAt(small) ? names : folders;
    if (into.length < SHOWN) into.push(paths[i]);
  }
  const order = (a, b) => (a < b ? -1 : 1);
  return { paths: [...names.sort(order), ...folders.sort(order)].slice(0, SHOWN), count };
}

// What the tree has read, for as long as there is nothing better.
const known = (view) => [...view.entries].flatMap(([folder, entries]) => entries.filter((e) => !e.dir).map((e) => (folder ? `${folder}/${e.name}` : e.name)));

// Reads the files again when the filter opens and when main.js has new marks, one read at a time.
function read(view, cx) {
  if (view.all?.context !== view.context) view.all = { context: view.context, marks: null, paths: null, more: false, repo: null };
  const all = view.all, { root, on, marks, context } = view;
  if (all.going || all.marks === marks || !root) return;
  all.going = true;
  cx.spawn(async (cx) => {
    const r = await exec("git", [...READ, "ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root, on, timeout: 20000 }).catch(() => null);
    if (view.context !== context) return;
    Object.assign(all, { going: false, marks, repo: r?.code === 0 });
    Object.assign(all, all.repo ? parseFiles(r.stdout) : { paths: known(view), more: false });
    look(view, cx);
  });
}

// Looks for the filter's words. The rows stay as they are until it is done.
export function look(view, cx) {
  const { words } = view.filter, turn = (view.turn = (view.turn ?? 0) + 1);
  if (!words) { view.hits = null; cx.notify(); return; }
  read(view, cx);
  const paths = view.all.paths ?? known(view);
  cx.spawn(async (cx) => {
    const found = await search(paths, words, async () => { await cx.sleep(0); return view.turn === turn; });
    if (!found || view.turn !== turn) return;
    view.hits = { words, paths: found.paths, count: found.count, all: paths.length };
    cx.notify();
  });
}

// In every render while the filter is on.
export function fresh(view, cx) { if (view.filter.words && view.all && view.all.marks !== view.marks) read(view, cx); }

// What the box says in place of the count, or null.
export function said(view) {
  const { all, hits } = view;
  if (!view.filter.words) return "";
  if (!hits || !all?.paths) return "Reading";
  return `${hits.count} of ${hits.all}${all.more ? "+" : ""}`;
}
