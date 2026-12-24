// FORK(files-look): the Files pane when the theme names the look's colors (parts.js look): the tree
// beside the open file, a dot in the project's color on each file this branch changed, a ring on the
// folders that hold one, and a bar beside the changed lines. main.js keeps the listing, the watching
// and the reading; any other theme draws as upstream does.

import { div, svg } from "gpui-kit";
import { v_flex, h_flex, Editor, TextView } from "gpui-base";
import { exec, focused, panes, props, run, settings, shared, spaces, theme } from "herdr";
import { TEXT, RADIUS, brighten, dimMore, lift, sink } from "./tokens.js";
import { look, spaceHue } from "./parts.js";
import { READ, branchFiles, changedLines, foldersOf } from "./branch.js";

const TREE_W = 216, SPLIT_MIN = 480, STEP = 20;
const under = (root, path) => `${root.endsWith("/") ? root : root + "/"}${path}`;
const gitIn = (cwd, on) => (args) => exec("git", [...READ, ...args], { cwd, on, timeout: 20000 }).catch(() => ({ code: -1, stdout: "" }));

// Reads the branch again each time main.js has new marks, so it goes by main.js's own pace.
function readBranch(view, cx) {
  if (view.lookedAt === view.marks) return;
  const { marks, root, on, context } = view;
  view.lookedAt = marks;
  if (view.lookedIn !== context) { view.lookedIn = context; view.branch = null; }
  if (!root) return;
  cx.spawn(async (cx) => {
    const top = await gitIn(root, on)(["rev-parse", "--show-toplevel"]), repo = top.code === 0 ? top.stdout.replace(/\r?\n$/, "") : null;
    const found = repo && await branchFiles(gitIn(repo, on), view.branch?.repo === repo ? view.branch.found : null);
    if (view.context !== context || view.lookedAt !== marks) return;
    const changed = new Map([...(found?.files ?? [])].map(([path, kind]) => [under(repo, path), kind]));
    const committed = new Set(changed.keys());
    // An edit not committed yet counts too; a file the branch added stays new however it was edited since.
    for (const [path, mark] of Object.entries(marks)) if (mark === "U" || changed.get(path) !== "A") changed.set(path, mark);
    view.branch = { repo, found, changed, committed, folders: foldersOf(changed.keys(), root) };
    cx.notify();
  });
}

// The open file's changed lines, once per copy of its text: the text on screen is as old as the click
// that opened it, so a later diff's numbers would not fit it.
function markLines(view, hue, cx) {
  const { code, file, root, on, branch } = view;
  if (!code || !branch || (view.markedAt?.code === code && view.markedAt.hue === hue)) return;
  view.markedAt = { code, hue };
  if (!branch.repo || branch.changed.get(under(root, file)) !== "M") return;
  cx.spawn(async (cx) => {
    const lines = await changedLines(gitIn(root, on), branch.found?.base ?? null, file);
    if (view.code !== code) return; // released with its file
    code.mark_lines(lines, hue);
    cx.notify();
  });
}

function rows(view, t, hue, prefix, depth, out) {
  for (const entry of depth > 40 ? [] : view.entries.get(prefix) ?? []) {
    const path = prefix ? `${prefix}/${entry.name}` : entry.name, full = under(view.root, path), open = entry.dir && view.folders.has(path);
    const kind = entry.dir ? null : view.branch?.changed.get(full), holds = entry.dir && view.branch?.folders.has(full), on = view.file === path;
    out.push(h_flex().id(`file-${path}`).h(28).flex_none().px(8).items_center().rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink)
      .when(on, (el) => el.bg(t.raised).font_semibold()).tooltip(path)
      .on_click((_e, cx) => { if (entry.dir) view.toggle(path, cx); else { view.show(path, cx); cx.notify(); } })
      // A line down from each open folder above.
      .children(Array.from({ length: depth }, () => div().w(STEP).h(28).flex_none().pl(5).child(div().w(1).h(28).bg(t.border))))
      .child(div().w(STEP).flex_none().when(entry.dir, (el) => el.child(svg(`mods/files/chevron-${open ? "down" : "right"}.svg`).size(12).text_color(t.muted))))
      .child(div().flex_1().min_w(0).truncate().text_color(kind || holds || on ? t.foreground : t.dim).child(entry.name))
      .children([mark(t, hue, kind, holds)].filter(Boolean)));
    if (open) rows(view, t, hue, path, depth + 1, out);
  }
  return out;
}

const word = (text, color) => div().flex_none().pl(8).text_size(TEXT.meta).text_color(color).child(text);
function mark(t, hue, kind, holds) {
  if (holds) return div().size(8).ml(8).flex_none().rounded(RADIUS.pill).border(2).border_color(hue);
  if (kind === "A") return word("new", t.ansi2);
  if (kind === "U") return word("conflict", t.ansi1);
  return kind ? dot(hue).ml(8) : null;
}
const dot = (hue) => div().size(8).flex_none().rounded(RADIUS.pill).bg(hue);

// The Diff pane on this file: the one in this tab, else a new one under this pane.
function seeChange(view) {
  const here = panes().find((p) => p.mod === "astrolabe-diff" && p.tab === focused()?.tab);
  if (here) run("pane.focus", { pane: here.pane });
  else run("pane.split", { direction: "down", mod: "astrolabe-diff", props: { bare: true, folder: view.root, on: view.on, file: under(view.root, view.file).slice(view.branch.repo.length + 1) } });
}

function openFile(view, t, alone) {
  const cut = view.file.lastIndexOf("/") + 1, set = settings();
  const link = (id, words, go) => div().id(id).flex_none().underline().cursor_pointer().hover(brighten(t)).active(dimMore).on_click(go).child(words);
  const place = { file: under(view.root, view.file), on: view.on };
  return v_flex().flex_1().min_w(0).min_h(0).h_full()
    .child(h_flex().h(36).flex_none().px(16).gap(12).items_center().border_b(1).border_color(t.border).text_color(t.dim)
      .when(alone, (el) => el.child(div().id("files-back").flex_none().cursor_pointer().hover(brighten(t)).active(dimMore).on_click((_e, cx) => { view.show(null); cx.notify(); }).child("←")))
      .child(h_flex().flex_1().min_w(0).font_family(set.font_family)
        .child(div().min_w(0).truncate().child(view.file.slice(0, cut))).child(div().flex_none().max_w(280).truncate().text_color(t.foreground).child(view.file.slice(cut))))
      .when(view.markdown != null, (el) => el.child(link("files-open-markdown", "Open", () => (focused()?.pane === null ? run("tab.new", { mod: "markdown", props: place }) : run("pane.split", { direction: "right", mod: "markdown", props: place })))))
      .when(Boolean(view.branch?.committed.has(place.file)), (el) => el.child(link("files-see-change", "See the change", () => seeChange(view)))))
    .child(view.markdown != null ? div().flex_1().min_h(0).p(12).child(TextView.markdown("files-markdown", view.markdown).scrollable(true).selectable(true).size_full())
      : view.code ? div().flex_1().min_h(0).pl(4).pt(8).child(Editor.new(view.code).font_family(set.font_family).text_size(set.font_size).size_full())
      : div().p(16).text_color(t.dim).child(view.fileError || "Loading file…"));
}

// The pane, or null when the theme doesn't name the look's colors.
export function filesLook(view, cx) {
  const t = theme(), own = look(t);
  if (!own) return null;
  const hue = spaceHue(t, spaces().find((s) => s.active)?.id, shared("space.colors")) ?? own.hues[0], bare = props()?.bare === true;
  readBranch(view, cx);
  markLines(view, hue, cx);
  const split = (view.width ?? 0) / (settings().zoom || 1) >= SPLIT_MIN, alone = Boolean(view.file) && !split;
  const note = (words) => div().p(8).text_color(t.dim).child(words);
  const tree = () => v_flex().id("files-tree").min_h(0).h_full().overflow_y_scrollbar().p(8)
    .when(Boolean(view.file), (el) => el.w(TREE_W).flex_none().border_r(1).border_color(t.border)).when(!view.file, (el) => el.flex_1())
    .children(rows(view, t, hue, "", 0, []))
    .when(Boolean(view.error) || !view.entries.get("")?.length, (el) => el.child(note(view.error || (view.loading ? "Loading files…" : view.root ? "No files" : "No folder"))))
    .when(view.limited, (el) => el.child(note("File list limited to 500 entries per folder and 5,000 total")));
  return v_flex().id("files").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
    .on_size_change(({ width }, cx) => { if (width !== view.width) { view.width = width; cx.notify(); } })
    .when(!bare, (el) => el.rounded(RADIUS.card).border(1).border_color(t.border))
    .child(h_flex().h(36).flex_none().px(16).gap(8).items_center().border_b(1).border_color(t.border)
      .child(div().flex_none().font_semibold().child("Files"))
      .child(div().flex_1().min_w(0).truncate().text_color(t.dim).child(view.root?.split(/[\\/]/).pop() ?? "")))
    .child(h_flex().flex_1().min_h(0).items_start().when(!alone, (el) => el.child(tree())).when(Boolean(view.file), (el) => el.child(openFile(view, t, alone))))
    .when(Boolean(view.branch?.changed.size), (el) => el.child(h_flex().h(36).flex_none().px(16).gap(8).items_center().border_t(1).border_color(t.border)
      .child(dot(hue)).child(div().text_color(t.dim).child("Changed on this branch"))));
}
