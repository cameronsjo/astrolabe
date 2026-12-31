// FORK(files-look): the Files pane when the theme names the look's colors (parts.js look): the tree
// beside the open file, a dot in the project's color on each file this branch changed, a ring on the
// folders that hold one, and a bar beside the changed lines. main.js keeps the listing, the watching
// and the reading; any other theme draws as upstream does.

import { div, svg } from "gpui-kit";
import { v_flex, h_flex, Editor } from "gpui-base";
import { exec, focused, props, readTextFile, run, settings, shared, spaces, theme } from "herdr";
import { TEXT, RADIUS, brighten, dimMore, lift, reaches, tall, sink } from "astrolabe/tokens.js";
import { look, spaceHue } from "astrolabe/parts.js";
import { openMarkdown, openReader, openText } from "./filerows.js";
import { note as noteUse } from "astrolabe/rowplaces.js"; // FORK(row-picks)
import { folderNote, insideNote, openNote } from "./reading.js";
import { fresh, plain, said } from "./everyfile.js";
import { READ, branchFiles, changedLines, foldersOf, safeConfig } from "./branch.js";

// The most of a file main.js shows.
const SHOWN = 400000;
const TREE_W = 216, SPLIT_MIN = 480, STEP = 20;
const under = (root, path) => `${root.endsWith("/") ? root : root + "/"}${path}`;
const gitIn = (cwd, on) => (args) => exec("git", [...READ, ...args], { cwd, on, timeout: 20000 }).catch(() => ({ code: -1, stdout: "" }));

// Reads the branch again when main.js has new marks, so it goes by main.js's own pace, one read at a time.
function readBranch(view, cx) {
  if (view.lookedIn !== view.context) { view.lookedIn = view.context; view.branch = null; view.lookedAt = null; }
  if (view.lookedAt === view.marks || view.looking || !view.root) return;
  const { root, on, context } = view;
  view.looking = true; view.lookedAt = view.marks;
  cx.spawn(async (cx) => {
    try {
      const top = await gitIn(root, on)(["rev-parse", "--show-toplevel"]), repo = top.code === 0 ? top.stdout.replace(/\r?\n$/, "") : null;
      const git = repo && gitIn(repo, on), safe = Boolean(git) && await safeConfig(git);
      const found = safe ? await branchFiles(git, view.branch?.repo === repo ? view.branch.found : null) : null;
      if (view.context !== context) return;
      const changed = new Map([...(found?.files ?? [])].map(([path, kind]) => [under(repo, path), kind])), committed = new Set(changed.keys());
      // An edit not committed yet counts too; a file the branch added stays new however it was edited since.
      for (const [path, mark] of Object.entries(view.lookedAt)) if (mark === "U" || changed.get(path) !== "A") changed.set(path, mark);
      const inside = under(root, "");
      view.branch = { repo, safe, found, changed, committed, folders: foldersOf(changed.keys(), root), here: [...changed.keys()].some((path) => path.startsWith(inside)) };
    } finally { view.looking = false; cx.notify(); } // drawn again, it sees marks newer than these
  });
}

// Opened on a file (props().file, from its folder), maybe at a line: once, so what the person opens next stays.
function startAt(view, cx) {
  const { file, line } = props() ?? {};
  if (typeof file !== "string" || !file || /(^|[\\/])\.\.([\\/]|$)/.test(file) || !view.root) return;
  if (!view.started) { view.started = true; cx.spawn(async (cx) => { await cx.sleep(0); view.show(file, cx); cx.notify(); }); }
  const code = view.code;
  if (!code || view.atLine || view.file !== file || !(line > 0)) return;
  view.atLine = true;
  cx.spawn(async (cx) => {
    await cx.sleep(50); // laid out once, so it can scroll there
    if (view.code !== code) return;
    const lines = code.value().split("\n"), start = lines.slice(0, line - 1).join("\n").length + (line > 1 ? 1 : 0);
    if (line <= lines.length) code.set_selected_range({ start, end: start + lines[line - 1].length });
  });
}

// The open file's changed lines, once per copy of its text, and only while the disk still holds that
// text: it is as old as the click that opened it, and a later diff's numbers would not fit it.
function markLines(view, hue, cx) {
  const { code, file, root, on, branch, lines } = view, full = under(root, file ?? "");
  if (!code || (lines?.code === code && (lines.hue === hue || !lines.ranges))) return;
  if (lines?.code !== code && (!branch?.safe || branch.changed.get(full) !== "M")) return;
  const mine = view.lines = { code, hue, ranges: lines?.code === code ? lines.ranges : null };
  cx.spawn(async (cx) => {
    await cx.sleep(0); // a task starts inside the draw that spawned it, where the editor refuses a change
    if (!mine.ranges) {
      // In the repo whose config was checked: git in the pane's own folder can answer to another one.
      const ranges = await changedLines(gitIn(branch.repo, on), branch.found?.base ?? null, full.slice(under(branch.repo, "").length)), disk = await readTextFile(full, { on }).catch(() => null);
      if (view.code !== code || disk === null || (disk.length > SHOWN ? !code.value().startsWith(disk.slice(0, SHOWN)) : disk !== code.value())) return;
      mine.ranges = ranges;
    }
    if (view.code !== code) return; // released with its file
    code.mark_lines(mine.ranges, hue);
    cx.notify();
  });
}

function rows(view, t, hue, prefix, depth, out, cx) {
  for (const entry of depth > 40 ? [] : view.entries.get(prefix) ?? []) {
    const path = prefix ? `${prefix}/${entry.name}` : entry.name, full = under(view.root, path), open = entry.dir && view.folders.has(path);
    // A folder can be a change itself: a submodule, or a link to a folder.
    const kind = view.branch?.changed.get(full), holds = entry.dir && view.branch?.folders.has(full), on = view.file === path;
    view.places.set(path, out.length);
    out.push(view.list.row(t, path, view.list.drag(path, h_flex().id(`file-${path}`).h(tall(28)).flex_none().px(8).items_center().rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink)
      .when(on, (el) => el.bg(t.raised).font_semibold()).tooltip(path)
      .on_click(view.list.click(path, (_e, cx) => { if (entry.dir) view.toggle(path, cx); else { view.show(on ? null : path, cx); cx.notify(); } }))
      // A line down from each open folder above.
      .children(Array.from({ length: depth }, () => div().w(STEP).h(tall(28)).flex_none().pl(5).child(div().w(1).h(tall(28)).bg(t.border))))
      .child(div().w(STEP).flex_none().when(entry.dir, (el) => el.child(svg(`mods/files/chevron-${open ? "down" : "right"}.svg`).size(12).text_color(t.muted))))
      .child(div().flex_1().min_w(0).truncate().text_color(kind || holds || on ? t.foreground : t.dim).child(entry.name))
      .children([mark(t, hue, kind, holds)].filter(Boolean)), (p) => under(view.root, p), view.on ?? null))); // FORK(drag-files)
    if (!open) continue;
    const inside = insideNote(view, cx, path);
    if (inside) out.push(div().h(tall(28)).flex_none().pl(8 + STEP * (depth + 2)).flex().items_center().text_size(TEXT.meta).text_color(t.dim).child(inside));
    rows(view, t, hue, path, depth + 1, out, cx);
  }
  return out;
}

// FORK(filter): the files that match, wherever they are, each with its folder.
function matches(view, t, hue) {
  return view.hits.paths.map((path, i) => {
    const cut = path.lastIndexOf("/") + 1, on = view.file === path, kind = view.branch?.changed.get(under(view.root, path));
    view.places.set(path, i);
    return view.list.row(t, path, view.list.drag(path, h_flex().id(`file-${path}`).h(tall(28)).flex_none().px(8).items_center().rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink)
      .when(on, (el) => el.bg(t.raised).font_semibold()).tooltip(plain(path))
      .on_click(view.list.click(path, (_e, cx) => { view.show(on ? null : path, cx); cx.notify(); }))
      .child(div().flex_none().max_w("70%").child(view.filter.text(t, plain(path.slice(cut)))))
      .child(div().flex_1().min_w(0).pl(8).flex().justify_end().text_size(TEXT.meta).text_color(t.dim).child(view.filter.text(t, plain(path.slice(0, Math.max(0, cut - 1))))))
      .children([mark(t, hue, kind, false)].filter(Boolean)), (p) => under(view.root, p), view.on ?? null)); // FORK(drag-files)
  });
}

const word = (text, color) => div().flex_none().pl(8).text_size(TEXT.meta).text_color(color).child(text);
function mark(t, hue, kind, holds) {
  if (holds) return div().size(8).ml(8).flex_none().rounded(RADIUS.pill).border(2).border_color(hue);
  if (kind === "A") return word("new", t.ansi2);
  if (kind === "U") return word("conflict", t.ansi1);
  return kind ? dot(hue).ml(8) : null;
}
const dot = (hue) => div().size(8).flex_none().rounded(RADIUS.pill).bg(hue);

// A pane of its own beside this one, or a tab where the focused terminal can't split.
const open = (direction, mod, props) => (focused()?.pane === null ? run("tab.new", { mod, props }) : run("pane.split", { direction, mod, props }));
const openBeside = (view, path) => openReader(under(view.root, path), view.on);
const seeChange = (view, path) => open("down", "astrolabe-diff", { bare: true, folder: view.root, on: view.on, file: under(view.root, path).slice(under(view.branch.repo, "").length) });
// The ways on that a row's menu has too (filerows.js).
export const ways = (view) => ({ beside: (path) => openBeside(view, path), change: (path) => seeChange(view, path) });

function openFile(view, t, alone, cx) {
  const cut = view.file.lastIndexOf("/") + 1, set = settings();
  const link = (id, words, go) => div().id(id).flex_none().underline().cursor_pointer().hover(brighten(t)).active(dimMore).on_click(go).child(words);
  const place = { file: under(view.root, view.file), on: view.on };
  return v_flex().flex_1().min_w(0).min_h(0).h_full()
    .child(h_flex().h(36).flex_none().px(16).gap(12).items_center().border_b(1).border_color(t.border).text_color(t.dim)
      .when(alone, (el) => el.child(div().id("files-back").flex_none().cursor_pointer().hover(brighten(t)).active(dimMore).on_click((_e, cx) => { view.show(null); cx.notify(); }).child("←")))
      // Alone, the pane is narrow: the name gets the room, and the folder is a hover away.
      .child(h_flex().id("files-path").flex_1().min_w(0).font_family(set.font_family).tooltip(view.file)
        .when(!alone, (el) => el.child(div().min_w(0).truncate().child(view.file.slice(0, cut))))
        .child(div().when(alone, (el) => el.min_w(0)).when(!alone, (el) => el.flex_none().max_w(280)).truncate().text_color(t.foreground).child(view.file.slice(cut))))
      .when(view.markdown != null, (el) => el.child(link("files-open-markdown", "Open", () => openBeside(view, view.file))))
      .when(Boolean(view.branch?.committed.has(place.file)), (el) => el.child(link("files-see-change", "See the change", () => seeChange(view, view.file)))))
    .child(view.markdown != null ? openText(view, div().flex_1().min_h(0).p(12).child(openMarkdown(view, t)), t, cx)
      : view.code ? openText(view, div().flex_1().min_h(0).pl(4).pt(8).child(Editor.new(view.code).font_family(set.font_family).text_size(set.font_size).size_full()), t, cx)
      : openNote(view, t, cx));
}

// The pane, or null when the theme doesn't name the look's colors.
export function filesLook(view, cx) {
  // In every render, also one with no rows: a narrow pane with a file open, or another theme.
  view.list.start(`${view.on ?? ""} ${view.root}`);
  view.places.clear();
  view.treeDrawn = false; // FORK(filter)
  view.filter.keep(view.context);
  noteUse(view);
  const t = theme(), own = look(t);
  startAt(view, cx);
  view.goBack?.(cx); // FORK(files-remember)
  if (!own) return null;
  const hue = spaceHue(t, spaces().find((s) => s.active)?.id, shared("space.colors")) ?? own.hues[0], bare = props()?.bare === true;
  readBranch(view, cx);
  markLines(view, hue, cx);
  // Not measured yet, it draws as one column.
  view.split = view.width ? reaches(view.width / (settings().zoom || 1), SPLIT_MIN, view.split) : null;
  const alone = Boolean(view.file) && !view.split;
  const note = (words) => div().p(8).text_color(t.dim).child(words);
  const tree = () => {
    view.treeDrawn = true;
    if (!view.filter.words) view.hits = null; // the last time's
    const { filter, hits } = view, filtered = Boolean(filter.words && hits);
    fresh(view, cx);
    if (filtered) filter.settle(hits.paths, hits.words);
    const list = filtered ? view.list.area(v_flex().id("files-matches")).flex_1().min_h(0).w_full().overflow_y_scrollbar().track_scroll(view.matchScroll).p(8)
      .children(hits.count ? matches(view, t, hue) : [filter.none(t, "name")])
      .when(hits.count > hits.paths.length, (el) => el.child(note(`The first ${hits.paths.length}. Type more to narrow it down.`)))
      .when(Boolean(view.all?.why), (el) => el.child(note(`Only in the folders you opened: ${view.all.why}.`))) : folders();
    if (!filter.shown) return sized(list);
    return sized(v_flex().min_w(0).min_h(0).h_full()).child(filter.bar(t, 0, 0, said(view)).pl(16)).child(list.flex_1());
  };
  const sized = (el) => el.when(Boolean(view.file), (el) => el.w(TREE_W).flex_none().border_r(1).border_color(t.border)).when(!view.file, (el) => el.flex_1());
  const folders = () => {
    const over = [folderNote(view, t, cx)].filter(Boolean); // over the rows, so a long list can't hide it
    return view.list.area(v_flex().id("files-tree")).min_h(0).h_full().overflow_y_scrollbar().track_scroll(view.scroll).p(8)
      .children(rows(view, t, hue, "", 0, over, cx))
      .when(view.limited, (el) => el.child(note("File list limited to 500 entries per folder and 5,000 total")));
  };
  return view.filter.area(v_flex().id("files")).size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
    .on_size_change(({ width }, cx) => { if (width !== view.width) { view.width = width; cx.notify(); } })
    .when(!bare, (el) => el.rounded(RADIUS.card).border(1).border_color(t.border))
    .child(h_flex().h(36).flex_none().px(16).gap(8).items_center().border_b(1).border_color(t.border)
      .when(!bare, (el) => el.child(div().flex_none().font_semibold().child("Files"))) // bare, the pane's own header says it
      .child(div().flex_1().min_w(0).truncate().text_color(t.dim).child(view.root?.split(/[\\/]/).pop() ?? "")))
    .child(h_flex().flex_1().min_h(0).items_start().when(!alone, (el) => el.child(tree())).when(Boolean(view.file), (el) => el.child(openFile(view, t, alone, cx))))
    .when(Boolean(view.branch?.here), (el) => el.child(h_flex().h(36).flex_none().px(16).gap(8).items_center().border_t(1).border_color(t.border)
      .child(dot(hue)).child(div().text_color(t.dim).child("Changed on this branch"))));
}
