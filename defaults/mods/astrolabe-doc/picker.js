// FORK(astrolabe-doc-picker): the "Open a doc" tab. Docs by their titles, with the folder under each:
// the ones this agent's session wrote, the newest on the Folio shelf, the ones read last, and the rest
// by folder. A search looks in
// names and titles. main.js opens what it picks. The first half is rules only; the tests run it.
import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input, InputState, ScrollHandle } from "gpui-base";
import { appHome, checking, home, readTextFile, run, terminals } from "herdr";
import { load } from "./actions.js";
import { parseDocs, readDocsFile, unread } from "./changed.js";
import { clean, journalsOf, onShelf, recentDocs, shown, tilde } from "./doc.js";
import { parseIndex } from "./folio.js";
import { TEXT, RADIUS, lift, sink } from "./tokens.js";

const DOCS_MAX = 2000, WROTE = 6, FOLIO = 3, READ = 5, ROWS = 200, ROW_H = 52;

// Portable: macOS find has no -printf, so stat the files in batches, picking GNU or BSD stat once
// (GNU `stat -f` also succeeds: it means the filesystem).
const STAT = 'if stat -c %Y / >/dev/null 2>&1; then how=-c; form="%Y %n"; else how=-f; form="%m %N"; fi';
const PRUNE = '-maxdepth 3 \\( -name .git -o -name node_modules -o -name .obsidian \\) -prune -o';
export const LIST = `${STAT}; find "$1" ${PRUNE} -type f \\( -iname "*.md" -o -iname "*.markdown" -o -iname "*.epub" -o -iname "*.pdf" \\) -exec stat "$how" "$form" {} +`;
// Each file's first heading, or its front matter's title: "<path>\t<line>". Bytes, not characters: a
// file in another encoding would end macOS's awk, and so would one it can't open. Under 1 MB: awk holds
// a whole line, and a file can be one line.
const SMALL = "-type f -size -2048";
const TITLE = `'{ sub(/\\r$/, "") } FNR == 1 { code = 0; front = ($0 == "---"); if (front) next } !front && /^(\`\`\`|~~~)/ { code = !code } front && $0 == "---" { front = 0; next } (front && /^title:/) || (!front && !code && /^# /) { print FILENAME "\\t" substr($0, 1, 300); nextfile } FNR > 80 { nextfile }'`;
export const TITLES = `LC_ALL=C; export LC_ALL; find "$1" ${PRUNE} ${SMALL} \\( -iname "*.md" -o -iname "*.markdown" \\) -exec sh -c 'awk=$1; shift; for f do shift; [ -r "$f" ] && set -- "$@" "$f"; done; [ $# -eq 0 ] || awk "$awk" "$@"' docs ${TITLE} {} +`;
// The same two for files named one by one: their times, a line "==", their titles.
export const ABOUT = `${STAT}; stat "$how" "$form" "$@" 2>/dev/null; echo ==; LC_ALL=C; export LC_ALL; for f in "$@"; do case "$f" in *.md|*.MD|*.markdown) find -H "$f" ${SMALL} -exec awk ${TITLE} {} \\; 2>/dev/null;; esac; done; true`;
// The docs a session's transcript says it wrote or edited, the last one last. Only the agent's own
// messages count: what a tool answered can name any file.
export const WRITTEN = `grep '"type":"assistant"' "$1" | grep -E '"name":"(Write|Edit|MultiEdit)"' | grep -oE '"file_path":"/[^"\\\\]*\\.(md|markdown)"' | tail -n 400; true`;

export function titlesOf(stdout) {
  const out = new Map();
  for (const row of stdout.split("\n")) {
    const at = row.indexOf("\t");
    if (at < 1) continue;
    const title = plainTitle(row.slice(at + 1));
    if (title) out.set(row.slice(0, at), title);
  }
  return out;
}

// A heading or a `title:` line as words: no marks, no link addresses, nothing hidden.
export function plainTitle(line) {
  const text = clean(line.replace(/^#\s+/, "").replace(/^title:\s*/, "")).replace(/\ufffd+$/, "").replace(/\s+#+\s*$/, "")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/[`*]|<[^>]*>/g, "").replace(/^(["'])(.*)\1$/, "$2").replace(/\s+/g, " ").trim();
  return text.length > 120 ? `${text.slice(0, 119)}…` : text;
}

export function writtenOf(stdout) {
  const files = stdout.split("\n").map((row) => /^"file_path":"(.*)"$/.exec(row)?.[1]).filter(Boolean);
  return [...new Set(files.reverse())];
}

export const nameOf = (file) => clean(file.split("/").pop());
const folioFolder = () => `${home().replace(/\/$/, "")}/.local/state/astrolabe/folio`;
// A Folio piece as a doc of the list: what it is stands where a doc's folder does.
export function folioDoc(it, folder) {
  return { file: `${folder}/${it.id}.md`, time: it.updatedAtMs / 1000, title: it.title, isNew: false, folio: true, about: it.summary || it.title,
    where: `${it.kind[0].toUpperCase()}${it.kind.slice(1)}, version ${it.version}${it.nodeId === "local" ? "" : `, from ${it.nodeId}`}` };
}
const folderOf = (file) => file.replace(/\/[^/]*$/, "") || "/";
// A session's journal is a tab of its own already.
const isJournal = (file) => /\/cadence\/sessions\/[^/]+\/journal\.md$/.test(file);

// The docs whose title or path has every word.
export function found(docs, query) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return docs.filter((d) => { const text = `${d.title ?? ""} ${d.where}/${nameOf(d.file)}`.toLowerCase(); return words.every((w) => text.includes(w)); });
}

// How long ago, in as few words as fit at a row's end. `time` is in seconds.
export function ago(time, now) {
  const minutes = Math.floor((now / 1000 - time) / 60);
  if (!Number.isFinite(minutes)) return "";
  if (minutes < 1) return "Just now";
  if (minutes < 60) return `${minutes} min ago`;
  if (minutes < 1440) return `${Math.floor(minutes / 60)} h ago`;
  if (minutes < 2880) return "Yesterday";
  if (minutes < 10080) return `${Math.floor(minutes / 1440)} days ago`;
  const day = new Date(time * 1000), months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  return `${months[day.getMonth()]} ${day.getDate()}${now - time * 1000 > 300 * 86400000 ? ` ${day.getFullYear()}` : ""}`;
}

// What the list shows: [{ head, docs }]. `all`: the whole folder, folder by folder.
export function sections({ docs, wrote, folio = [], read, query, all, folder }) {
  if (query.trim()) {
    const seen = new Set(), once = (d) => !seen.has(d.file) && seen.add(d.file); // the first keeps its New
    return [{ head: null, docs: found([...wrote, ...folio, ...read, ...docs].filter(once), query) }];
  }
  if (all) {
    const by = new Map();
    for (const d of docs) by.set(d.where, [...(by.get(d.where) ?? []), d]);
    return [...by].sort(([a], [b]) => (a === folder ? -1 : b === folder ? 1 : a < b ? -1 : 1)).map(([head, docs]) => ({ head, docs }));
  }
  const top = [{ head: "This session wrote", docs: wrote }, { head: "From Folio", docs: folio.slice(0, FOLIO) }, { head: "You read lately", docs: read }].filter((s) => s.docs.length);
  const seen = new Set(top.flatMap((s) => s.docs.map((d) => d.file)));
  const rest = docs.filter((d) => !seen.has(d.file)).slice(0, Math.max(4, 12 - seen.size));
  return [...top, ...(rest.length ? [{ head: top.length ? "Changed lately" : "Newest first", docs: rest }] : [])];
}

export class Picker {
  // `view` is the Doc pane: its folder, its machine and its agent. `says(text)`: what Read draws of a
  // text, `cut(text)`: as much of a file as the pane reads. Both tell whether a doc changed since it was read.
  constructor(view, says, cut) {
    Object.assign(this, { view, says, cut, folder: null, note: null, docs: null, wrote: [], folio: [], read: [], changed: new Set(), query: "", all: false, at: 0 });
    this.scroll = ScrollHandle.new();
    this.input = InputState.new({ placeholder: "Find a doc by name or title" });
    this.input.on("change", (_e, cx) => { this.query = this.input.value(); this.at = 0; cx.notify(); });
    this.input.on("submit", (_e, cx) => this.go(cx));
    this.reads = load({ id: "doc-list", doing: "Looking for docs", limit: 20000, failed: "Couldn't list the docs.", run: (go) => this.look(go) });
  }

  // Looks again, over the rows it has.
  start(cx) {
    const { view } = this, folder = view.folder ?? view.root ?? (view.file ? folderOf(view.file) : null);
    this.query = ""; this.input.set_value?.(""); this.all = false; this.at = 0;
    this.note = !folder ? "Open the Doc pane from a project's terminal to list its docs."
      // A home or root folder is too big to walk.
      : folder === "/" || (!view.on && folder.replace(/\/$/, "") === home().replace(/\/$/, "")) ? "Open the Doc pane from a project's terminal to list its docs." : null;
    if (this.folder !== folder) {
      this.reads.drop(); // a look at the old folder must not fill the new one's list
      this.reads.at = null; // nor count as an answer for it
      Object.assign(this, { folder, docs: null, wrote: [], folio: [], read: [], changed: new Set() });
    }
    if (checking()) { this.docs ??= []; return; }
    this.reads.tick(cx);
  }

  async look(go) {
    const { view, folder } = this, sh = (script, ...args) => go.exec("sh", ["-c", script, "docs", ...args], { on: view.on, timeout: 8000 });
    const label = terminals().find((x) => x.address === view.agent)?.labels?.transcript_path;
    // The label is any process's text: only a path that names a session's transcript is read.
    const transcript = journalsOf(label, null).length ? label.trim() : null;
    const none = { stdout: "" }, quietly = (work) => work.catch(() => none);
    const [list, heads, wrote, shelf] = await Promise.all([this.note ? none : sh(LIST, folder), this.note ? none : quietly(sh(TITLES, folder)), transcript ? quietly(sh(WRITTEN, transcript)) : none,
      view.on ? null : readTextFile(`${folioFolder()}/index.json`).catch(() => null)]);
    const kept = parseDocs(await readTextFile(readDocsFile(appHome())).catch(() => null)), prefix = `${view.on ?? ""}:`;
    const opened = kept.filter((d) => d.key.startsWith(prefix)).map((d) => d.key.slice(prefix.length)).reverse();
    // Folio's own group lists these, but only for this computer's shelf.
    const grouped = (f) => !view.on && onShelf(f);
    const mine = writtenOf(wrote.stdout).filter((f) => !isJournal(f) && !grouped(f)).slice(0, 40);
    const lately = opened.filter((f) => f.startsWith("/") && !isJournal(f) && !grouped(f)).slice(0, 12);
    // A file name can hold a new line, and the rest of it would read as another file.
    const within = (file) => file.startsWith(`${folder.replace(/\/$/, "")}/`);
    const found = recentDocs(list.stdout, DOCS_MAX).filter((d) => within(d.file)), titles = new Map([...titlesOf(heads.stdout)].filter(([f]) => within(f)));
    const known = new Map(found.map((d) => [d.file, d]));
    const others = [...new Set([...mine, ...lately])].filter((f) => !known.has(f));
    if (others.length) {
      const about = (await quietly(sh(ABOUT, ...others))).stdout.split("\n"), at = about.indexOf("==");
      for (const d of recentDocs(about.slice(0, at).join("\n"), others.length)) known.set(d.file, d);
      for (const [f, title] of titlesOf(about.slice(at + 1).join("\n"))) titles.set(f, title);
    }
    const about = (d) => ({ ...d, title: titles.get(d.file) ?? null, where: this.where(d.file), isNew: false });
    const pick = (files) => files.filter((f) => known.has(f)).map((f) => about(known.get(f)));
    go.check(); // dropped while it looked
    const lit = this.at > 0 ? this.lit()?.file : null;
    this.docs = found.map(about);
    this.folio = parseIndex(shelf).map((it) => folioDoc(it, folioFolder()));
    this.wrote = pick(mine).slice(0, WROTE).map((d) => ({ ...d, isNew: !opened.includes(d.file) }));
    this.read = pick(lately.filter((f) => !this.wrote.some((d) => d.file === f))).slice(0, READ);
    if (lit) this.at = Math.max(0, this.rows().flatMap((s) => s.docs).findIndex((d) => d.file === lit)); // rows moved: the same doc stays lit
    this.compare(go.cx, kept, prefix);
  }

  // Which of the docs on top are not as they were read, and which Folio pieces, as a search finds them all:
  // after the list is on screen, one by one.
  compare(cx, kept, prefix) {
    const wasRead = new Set(kept.map((d) => d.key));
    const files = [...this.wrote.filter((d) => !d.isNew), ...this.folio.filter((d) => wasRead.has(prefix + d.file)), ...this.read].map((d) => d.file), { on } = this.view;
    cx.spawn(async (cx) => {
      const changed = new Set();
      for (const file of files) {
        await cx.sleep(0);
        try {
          const text = await readTextFile(file, { on });
          if (typeof text === "string" && !text.includes("\0") && unread(kept, prefix + file, this.cut(text), this.says)) changed.add(file);
        } catch { /* a PDF or a file out of reach: no mark */ }
      }
      this.changed = changed;
      cx.notify();
    });
  }

  where(file) {
    const dir = folderOf(file), root = (this.folder ?? "").replace(/\/$/, "");
    return clean(root && dir !== root ? tilde(shown(dir, root), home()) : tilde(dir, home()));
  }

  rows() {
    let left = ROWS;
    const parts = sections({ docs: this.docs ?? [], wrote: this.wrote, folio: this.folio, read: this.read, query: this.query, all: this.all, folder: this.where(`${this.folder ?? ""}/x`) })
      .map((s) => { const docs = s.docs.slice(0, left); left -= docs.length; return { ...s, docs, more: s.docs.length - docs.length }; });
    const shown = parts.filter((s) => s.docs.length), more = parts.reduce((n, s) => n + s.more, 0);
    return shown.map((s, i) => ({ ...s, more: i === shown.length - 1 ? more : 0 }));
  }

  // The keys go to the search field, once it is drawn.
  focus(cx) { cx.timer.after(60, () => { if (this.view.picking) this.input.focus(); }); }

  lit() { return this.rows().flatMap((s) => s.docs)[this.at]; }

  // Return: the lit row's doc.
  go(cx) {
    const doc = this.lit();
    if (doc) this.view.open(doc.file, cx, "new");
  }

  key(e, cx) {
    const count = this.rows().reduce((n, s) => n + s.docs.length, 0);
    if (e.key === "escape") { if (!this.view.file) return; this.view.stopPicking(cx); }
    else if (e.key === "down") this.at = Math.max(0, Math.min(this.at + 1, count - 1));
    else if (e.key === "up") this.at = Math.max(this.at - 1, 0);
    else return;
    this.reveal();
    cx.stop_propagation();
    cx.notify();
  }

  // Keeps the lit row in sight: scroll_to_item counts the list's children, heads included.
  reveal() {
    let n = this.at, item = 0;
    for (const s of this.rows()) {
      if (s.head) item++;
      if (n < s.docs.length) { this.scroll.scroll_to_item(this.at === 0 ? 0 : item + n); return; }
      n -= s.docs.length; item += s.docs.length;
    }
  }

  row(t, d, i, wide) {
    const file = nameOf(d.file), changed = this.changed.has(d.file), now = Date.now();
    return h_flex().id(`doc-pick-${i}`).h(ROW_H).flex_none().px(8).gap(12).items_center().rounded(RADIUS.card).cursor_pointer().tooltip(d.about ?? clean(tilde(d.file, home())))
      .when(i === this.at, (el) => el.bg(t.selected)).when(i !== this.at, (el) => el.hover(lift(t)).active(sink))
      .on_click((_e, cx) => this.view.open(d.file, cx, "new"))
      .child(svg(`mods/astrolabe-doc/${d.folio ? "folio" : "doc"}.svg`).size(16).flex_none().text_color(t.dim))
      .child(v_flex().flex_1().min_w(0)
        .child(div().w_full().truncate().font_medium().text_color(t.foreground).child(d.title ?? file))
        .child(div().w_full().truncate().text_size(TEXT.meta).text_color(t.dim).child(!d.title || d.folio ? d.where : this.query.trim() ? `${d.where}/${file}` : this.all ? file : d.where)))
      .when(d.isNew, (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.done).child("New")))
      .when(changed, (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.ansi5).child("Changed since")))
      .when(wide, (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(ago(d.time, now))));
  }

  draw(t) {
    const wide = this.view.layout !== "narrow", parts = this.rows(), count = this.docs?.length ?? 0;
    const waits = this.docs === null ? this.reads.pane(t) : null, stale = this.docs === null ? null : this.reads.stale(t);
    let i = 0;
    const none = this.query.trim() ? `No doc has "${clean(this.query.trim()).slice(0, 60)}" in its name or title.` : this.note ? null : `No docs in ${clean(tilde(this.folder ?? "", home()))} yet.`;
    const items = [];
    for (const s of parts) {
      if (s.head) items.push(div().flex_none().px(8).pt(16).pb(4).text_size(TEXT.meta).font_medium().text_color(t.dim).child(s.head));
      for (const d of s.docs) items.push(this.row(t, d, i++, wide));
      if (s.more > 0) items.push(div().flex_none().px(8).py(8).text_size(TEXT.meta).text_color(t.dim).child(`${s.more} more. Type to find one.`));
    }
    const key = (word) => div().flex_none().px(4).rounded(RADIUS.mark).bg(t.chrome ?? t.surface).border_1().border_color(t.border).child(word);
    return v_flex().id("doc-pick").flex_1().min_h(0).text_size(TEXT.body).on_key_down((e, cx) => this.key(e, cx))
      .child(h_flex().h(40).flex_none().mt(16).mx(16).px(12).gap(8).items_center().rounded(RADIUS.card).bg(t.chrome ?? t.surface)
        .child(svg("mods/workspace-chrome/search.svg").size(16).flex_none().text_color(t.dim))
        .child(Input.new(this.input).flex_1().text_size(TEXT.body).text_color(t.foreground)))
      .when(Boolean(this.note), (el) => el.child(div().flex_none().px(24).pt(16).text_color(t.dim).child(this.note)))
      .when(stale !== null, (el) => el.child(div().flex_none().px(24).pt(8).child(stale)))
      .when(waits !== null, (el) => el.child(waits))
      .when(waits === null && i === 0 && none !== null, (el) => el.child(div().id("doc-pick-none").flex_none().px(24).pt(16).text_color(t.dim).child(none)))
      .when(waits === null, (el) => el.child(v_flex().id("doc-pick-rows").flex_1().min_h(0).px(16).pb(16).overflow_y_scrollbar().track_scroll(this.scroll).children(items)))
      .child(h_flex().h(40).flex_none().px(16).gap(8).items_center().border_t(1).border_color(t.border).text_size(TEXT.meta).text_color(t.dim)
        .when(count > 0 && !this.query.trim(), (el) => el.child(h_flex().id("doc-pick-all").h(24).px(8).gap(8).items_center().rounded(RADIUS.control).cursor_pointer().text_color(t.foreground).hover(lift(t)).active(sink)
          .on_click((_e, cx) => { this.all = !this.all; this.at = 0; this.scroll.scroll_to_item(0); cx.notify(); })
          .child(this.all ? "Back to the latest" : `All ${count} docs, by folder`)))
        .when(this.folio.length > 0 && !this.query.trim(), (el) => el.child(h_flex().id("doc-pick-folio").h(24).px(8).gap(8).items_center().rounded(RADIUS.control).cursor_pointer().text_color(t.foreground).hover(lift(t)).active(sink)
          .on_click(() => run("pane.split", { direction: "right", mod: "astrolabe-folio" })).child("All of Folio")))
        .child(div().flex_1())
        .when(wide, (el) => el.child(key("↑")).child(key("↓")).child(key("Return"))));
  }
}
