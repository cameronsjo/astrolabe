// FORK(files-wait): what the Files pane says while it reads, and when it can't (docs/fork/interactions.md).
// main.js does the reading, on its own pace; this only draws its `loading`, `error` and `fileError`,
// for its own look and for fileslook.js.

import { div } from "gpui-kit";
import { CLOCK, action, failure, plain, pulse, waiting } from "astrolabe/actions.js";
import { TEXT } from "astrolabe/tokens.js";

function state(view) {
  const s = view.reading ??= {
    // main.js runs the read, so this action only says how it went and starts it again.
    folder: action({ id: "files-read", label: "Try again", doing: "Reading the folder", limit: 600_000, stopped: "Nothing was read.", run: () => {},
      again: (cx) => { view.reading.again = true; view.refresh(cx); cx.notify(); } }),
    context: null, // the visit to a folder all of this is about
    said: null, // the error `folder` shows
    again: false, // Try again was pressed, so say that it reads
    since: new Map(), // what is being waited for -> since when
  };
  if (s.context !== view.context) { s.context = view.context; s.since.clear(); s.again = false; }
  return s;
}

// Since when `what` has been waited for. Draws again as its spinner and time come due.
function since(view, cx, what, going) {
  const { since } = state(view);
  if (!since.has(what)) {
    since.set(what, Date.now());
    cx.spawn(async (cx) => pulse(cx, () => since.has(what) && going()));
  }
  return since.get(what);
}

const note = (t, words) => div().p(8).text_size(TEXT.meta).text_color(t.dim).child(words);

// Over the tree: that it reads, why it couldn't, or that there is nothing. Null when the rows say it all.
export function folderNote(view, t, cx) {
  const s = state(view), rows = view.entries.get("");
  if (!view.error) { if (s.said) s.folder.drop(); s.said = null; }
  else if (s.said !== view.error) { s.folder.report(failure("Couldn't read this folder.", view.error.replace(/^(Error: )+/, ""))); s.said = view.error; }
  // The first read, or the one Try again began. Any other says nothing: what was read stays.
  if (view.loading && (s.again || (!rows && !view.error))) {
    const wait = waiting(t, "files-wait", "Reading the folder", since(view, cx, "folder", () => view.loading));
    return rows?.length ? wait.flex_none().items_start().p(8) : wait; // over rows, one line
  }
  if (view.error) return div().p(8).child(s.folder.line(t));
  return !rows?.length ? note(t, view.root ? "Nothing in this folder." : "No folder.") : null;
}

// In place of the open file: that it opens, or why it can't.
export function openNote(view, t, cx) {
  const { file, fileError } = view, s = state(view);
  if (!fileError) return waiting(t, "files-opening", "Opening the file", since(view, cx, `open:${file}`, () => view.file === file && !view.code && view.markdown == null && !view.fileError));
  s.since.delete(`open:${file}`);
  return div().p(16).flex().flex_col().items_start().gap(8).text_size(TEXT.meta).text_color(t.dim).child(fileError)
    // A binary file reads the same the next time.
    .when(!fileError.startsWith("Binary"), (el) => el.child(plain(t, "files-open-again", "Try again", (_e, cx) => { view.show(file, cx); cx.notify(); })));
}

// Under an open folder with no rows: "Reading" once it takes a moment, or that it is empty.
export function insideNote(view, cx, path) {
  const s = state(view), entries = view.entries.get(path);
  if (!entries && view.pending.has(path)) return Date.now() - since(view, cx, `in:${path}`, () => view.pending.has(path)) >= CLOCK.spin ? "Reading" : null;
  s.since.delete(`in:${path}`);
  return entries?.length === 0 ? "Empty" : null;
}

// Forgets waits that are over, so the next one starts its clock afresh.
export function settled(view) {
  const s = state(view), { since } = s, { file } = view, opening = file && !view.code && view.markdown == null;
  if (!view.loading) { since.delete("folder"); s.again = false; }
  for (const what of since.keys()) {
    if (what === "folder") continue;
    if (what.startsWith("open:") ? !opening || what !== `open:${file}` : !view.pending.has(what.slice(3))) since.delete(what);
  }
}
