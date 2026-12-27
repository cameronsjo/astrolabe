// FORK(filter): what the filter of the Files tree looks through: every file under the pane's folder, in folders that
// are open or not, without what git ignores. Outside a repo it is the files the tree has read, since walking a home
// folder is slow and makes a Mac ask for permission.

import { exec } from "herdr";
import { READ, safeConfig } from "./branch.js";

export const SHOWN = 500; // rows drawn
const MOST = 50_000; // files looked through
const SLICE = 5_000; // at a time: one turn of a mod is short

// A name as it is drawn: a character that hides, or turns the text around it, would make it read as another file's.
// The list is astrolabe-diff's (review.js).
const HIDDEN = /[\p{Cc}\p{Cf}\p{Cs}\p{Co}\p{Cn}\p{Zl}\p{Zp}\u{16fe4}\u{1d159}\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2065\u2800\u3164\ufe00-\ufe0f\uffa0\ufff0-\ufff8\u{e0000}-\u{e0fff}]/gu;
export const plain = (name) => name.replace(HIDDEN, (c) => `\\u{${c.codePointAt(0).toString(16)}}`);

// What `ls-files --stage` and `ls-files --others` say -> the paths. A submodule (mode 160000) and a nested repo (it
// ends in "/") are folders; a file in a conflict is listed once per side; an answer cut short ends inside a name.
export function parseFiles(tracked, others) {
  const paths = new Set();
  let more = false;
  for (const [text, staged] of [[others, false], [tracked, true]]) {
    const whole = text.lastIndexOf("\0") + 1;
    if (whole < text.length) more = true;
    for (const line of text.slice(0, whole).split("\0")) {
      const path = staged ? line.slice(line.indexOf("\t") + 1) : line;
      if (!path || path.endsWith("/") || (staged && line.startsWith("160000 "))) continue;
      if (paths.size === MOST) return { paths: [...paths], more: true };
      paths.add(path);
    }
  }
  return { paths: [...paths], more };
}

// Every file under root: { paths, more }, or { why } it can't say. The repo's config is an agent's to write, and
// git may read an object here (a .gitignore that isn't on disk), so it is checked first as for the branch's marks.
async function gitFiles(root, on) {
  const git = (args) => exec("git", [...READ, ...args], { cwd: root, on, timeout: 20000 }).catch(() => ({ code: -1, stdout: "", stderr: "" }));
  const inside = await git(["rev-parse", "--is-inside-work-tree"]);
  if (inside.code !== 0) return { why: /not a git repository/i.test(inside.stderr) ? "this isn't a git repository" : "git couldn't list the rest" };
  if (!(await safeConfig(git))) return { why: "this repository's git settings could start a download" };
  const [tracked, others] = [await git(["ls-files", "-z", "--stage"]), await git(["ls-files", "-z", "--others", "--exclude-standard"])];
  return tracked.code === 0 && others.code === 0 ? parseFiles(tracked.stdout, others.stdout) : { why: "git couldn't list the rest" };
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
  if (view.all?.context !== view.context) view.all = { context: view.context, marks: null, paths: null, more: false, why: null };
  const all = view.all, { root, on, marks, context } = view;
  if (all.going || all.marks === marks || !root) return;
  all.going = true;
  cx.spawn(async (cx) => {
    const found = await gitFiles(root, on);
    if (view.context !== context) return;
    Object.assign(all, { going: false, marks, paths: found.paths ?? known(view), more: Boolean(found.more), why: found.why ?? null });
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
