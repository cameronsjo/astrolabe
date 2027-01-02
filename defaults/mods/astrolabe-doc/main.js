// FORK(astrolabe-doc): the Doc pane (CAM-2389, screen 7). A markdown file beside the agent that
// wrote it: an outline and the notes that link here on the left, the doc in Read, Edit or Split
// view, and a comment box that sends a highlighted passage and a note back to that agent.
//
// Open it with `pane.split {direction, pane, mod: "astrolabe-doc", props: {file?, agent?, folder?, on?}}`:
// `file` absolute, `agent` the terminal it reports to, `folder` where to look for docs when no
// file is given, `on` the machine. The tab row's Doc toggle and a click on a markdown path in a
// terminal (link.js) open it. Needs you opens a review item with `review_dir` and `review_id` too
// (review.js).
import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex, Editor, EditorState, TextView, InputState, Input, Popover, ScrollHandle } from "gpui-base";
import { props, copyShown, home, appHome, mermaidSvg, readTextFile, writeTextFile, watchFolder, exec, hc, agents, terminals, theme, settings, checking, run, shared, setShared, spaces } from "herdr";
import {
  outline, sameHeading, withWikilinks, linkTarget, noteFile, vaultRoot, upFrom, shown, tilde, inside, isPlan, agentOf,
  sendRefusal, sameAgent, commentMessage, approveMessage, placeTab, dropTab, journalsOf, withJournal, forReading,
  mermaidBlocks, withDiagrams, diagramSwaps, movedPlace, withoutDiagrams, svgDataUrl, diagramColors, MAX_DIAGRAMS, clean, onShelf,
} from "./doc.js";
import { isEpub, isPdf, encodeFileUrl, parseEpubMeta, epubCommentPrefix, createChapterCache, EPUB_PY } from "./epub.js";
import { LEVELS, SAYS, fold, foldTarget, readingTime, samePlace, withoutFolds } from "./fold.js";
import { toHtml } from "./html.js";
import { BODY, CHAT_KEY, LOOK_KEY, OPTIONS, STEP_KEY, STYLES, activeWordColors, answered, chatText, columnWidth, lookOf, codeColors, sizeCommand, stepSize, styleOf, textBox, textParts, tint, toggleKind, wordColors } from "./look.js";
import { STOCK_PHRASES } from "./phrases.js";
import { icon, spot } from "./icons.js";
import { MODELS, MODEL_KEY, keptPicks, modelOf, parseKept, parsePicks, picksArgv, picksCover, picksFile, picksFit, picksInput, withPicks } from "./picks.js";
import { byteLength, cut, reviewItemOf, sourceText, wholeText } from "./plan.js";
import { Marks, OtherTabs } from "./marks.js";
import { Picker } from "./picker.js";
import { HEADLINE, look, spaceHue } from "astrolabe/parts.js"; // FORK(astrolabe-parts)
import { Review } from "./review.js";
import { Draft } from "./draft.js";
import { Find } from "astrolabe/find.js";
import { action, actions, commands, failure, plain, pulse, waiting } from "astrolabe/actions.js";
import { headRow, segments, toolButton, toolRow, topTab } from "astrolabe/toolbar.js";
import { TEXT, RADIUS, lift, brighten, sink, dim, dimMore, STATE, quiet, reaches, widthClass } from "astrolabe/tokens.js";

const LIMIT = 400000;
const cutOff = (text) => (text.length > LIMIT ? text.slice(0, LIMIT) + "\n\n… (file truncated)" : text);
const PICKS_TIMEOUT = 180000, PICKED_DOCS = 20;
const picked = new Map(); // Claude's picks by doc, for every Doc pane until the app restarts; picksFile has them after that
function hold(key, picks) {
  picked.delete(key); picked.set(key, picks);
  if (picked.size > PICKED_DOCS) picked.delete(picked.keys().next().value);
}
// The picks an earlier run of the app got for doc `key`, or null.
async function earlierPicks(key) {
  try {
    const had = parseKept(await readTextFile(picksFile(appHome()))).find((d) => d.key === key);
    return had ? keptPicks(had.rows, had.by) : null;
  } catch { return null; }
}
// Another pane may write the file meanwhile: it is read again. Picks that can't be kept last until the app restarts.
async function keepPicks(key, picks) {
  const file = picksFile(appHome());
  for (let tries = 0; tries < 3; tries++) {
    try { const now = await readTextFile(file), next = withPicks(parseKept(now), key, picks); if (next) await writeTextFile(file, next, now); return; } catch { /* again */ }
  }
}
// Split (editor and drawing side by side) needs about 360 px for each half.
const SPLIT_W = 720;
const PINCH = 0.25; // the change in scale that moves one zoom level
// Formatted copy passes the HTML as one argument, in bytes; macOS allows about 1 MB for all of them.
const COPY_LIMIT = 500000;
// The text Read draws back to the doc's markdown: highlights and wikilinks as written.
const fromView = (text) => text.replace(/<mark>([\s\S]*?)<\/mark>/g, "==$1==")
  .replace(/\[([^\]]*)\]\(<wikilink:([^>]*)>\)/g, (_m, shown, note) => {
    let name = note; try { name = decodeURIComponent(note); } catch { /* as is */ }
    return shown === name ? `[[${name}]]` : `[[${name}|${shown}]]`;
  });
// Split waits this long after the last keystroke before drawing a changed diagram.
const DIAGRAM_QUIET_MS = 300;
const TRANSCRIPT_LABEL = "transcript_path"; // the Timeline pane's label (astrolabe-timeline/timeline.js)
const ABSOLUTE = /^\//;
const LOOK_W = 300; // the Aa menu, and the ⋯ menu that holds its rows
const MODES = ["Read", "Edit", "Split"];
const DRAFT_MODES = ["Read", "Review", "Edit", "Split"]; // a doc the person can write in: Review reads it back (draft.js)
const REVIEW_MODES = ["Read", "Source"]; // FORK(astrolabe-doc): a review item: as drawn, and every character of it
// FORK(page-track): on a theme with the look, the room `page_track`'s gutter takes on the left.
const TRACK = 48;
// How much smaller or bigger than usual the "Headings" choice makes the track's titles, near what it does without one.
const HEADS = { Small: 0.8, Big: 1.2 };
const COMMENT_HINT = "Comment to the agent";

export default class Doc extends View {
  init(_props, cx) {
    const p = props() ?? {};
    this.on = typeof p.on === "string" && p.on ? p.on : null;
    this.agent = typeof p.agent === "string" && p.agent ? p.agent : null;
    // The program in that terminal when the pane opened: a different one later gets no message.
    this.agentApp = agentOf(agents(), this.agent)?.app ?? null;
    this.folder = typeof p.folder === "string" && ABSOLUTE.test(p.folder) ? p.folder : null;
    // FORK(review-items): a file a session raised for review (props {untrusted: true}) is drawn
    // with images and raw HTML off, so opening it fetches nothing (docs/fork/review-items.md).
    this.wary = p.untrusted === true; // every doc of this pane; `untrusted` also counts a Folio piece
    this.mode = "Read"; this.split = false; // split: the person's last pick was Split, which the next doc keeps
    this.text = null; this.error = null; this.reads = 0;
    this.selection = null; this.status = null; this.readStatus = null; this.coveredStatus = null;
    this.epubCache = createChapterCache(); this.epubMeta = null; this.epubChapter = null; this.epubIndex = 0; this.epubLoading = false; this.epubReq = 0;
    this.pdfMode = false; this.pdfUrl = null; this.pdfRealPath = null; this.pdfOpened = false; this.pdfDispatched = false; this.pdfNote = null;
    this.root = null; this.vault = null; this.linksIn = [];
    this.editor = null; this.saved = null; this.dirty = false; this.previewGen = 0; this.watching = false;
    // The docs open in this pane, one tab each; `active` is the shown one (-1: none).
    this.tabs = []; this.active = -1; this.picking = false;
    this.journal = null; // the agent's session journal, once found: the first tab, never closed
    this.remoteHome = undefined; // the home folder on `on`, asked once: undefined, then a path or null
    this.menuTab = null; // the tab whose right-click menu is open
    this.tabScroll = ScrollHandle.new(); this.tabInView = null; // the tab row scrolls; the shown tab stays in view
    this.lookOpen = false; // the Aa menu
    this.lookPage = "main"; // its page: main, customize or words; it opens on main
    // Mermaid drawings by colors + source (newest last, at most MAX_DIAGRAMS), and by image URL.
    this.diagrams = new Map(); this.diagramSources = new Map(); this.drawingDiagrams = false; this.typedAt = 0;
    this.userPicked = false; // the + list was opened: a journal found later doesn't take the view
    // The left column (outline, links in) folds away; each pane remembers its own choice.
    this.railOpen = localStorage.getItem("rail") !== "closed";
    // The layout by the pane's width (resized): narrow and medium never dock the rail, so the choice
    // above is the wide layout's and survives a trip through narrow. Until the first size, wide.
    this.width = null; this.layout = "wide"; this.splitRoom = true; this.folding = false; this.foldRefused = false;
    this.railOver = false; // medium: the rail open over the text
    this.outlineOpen = false; this.tabsOpen = false; this.moreOpen = false; // narrow's menus
    this.carets = 0; // how many times the outline moved the editor's caret
    // The zoom level Read draws at (fold.js), the blocks opened in it, and the last `fold` (null at Full). A new pane
    // starts at Full; the level holds for every doc this pane shows.
    this.level = 1; this.opened = new Set(); this.folded = null;
    this.claude = false; this.choosing = new Map(); // a fold keeps Claude's picks; the docs Claude is reading, and whether to show its picks when it is done
    this.reading = null; // when the shown doc began to load
    // What the pane runs for the person (actions.js). Claude's picks are one per doc.
    this.picksFor = actions({ id: "doc-picks", label: "Claude's picks", doing: "Claude is reading", limit: PICKS_TIMEOUT, stopped: "Nothing was picked.", failed: "Claude didn't pick.", run: (go, key, again) => this.askPicks(go, key, again) });
    this.pdfText = action({ id: "doc-pdf-extract", label: "Extract text here", doing: "Extracting", limit: 60000, stopped: "Nothing was extracted.", run: (go, options) => this.readPdfText(go, options) });
    const sent = { alone: true, doing: "Sending", done: "Sent", limit: 60000, stopped: "Nothing was sent.", failed: "Not sent.", run: (go, ...message) => this.deliverNow(go, ...message) };
    // One per doc, so what failed for one doc is never tried again on another.
    this.sendsFor = actions({ ...sent, id: "doc-send", label: "Send", again: (cx) => this.send(cx) });
    this.approvesFor = actions({ ...sent, id: "doc-approve", label: "Approve plan", again: (cx) => this.approve(cx) });
    this.using = null; // the picks in the text drawn now
    this.pinched = 0; // how far the fingers have moved since the last level a pinch changed
    this.handle = cx.focus_handle?.() ?? null; // Read's own: a level's click leaves the keys on the text
    this.top = null; // where Read is scrolled, as the view reports it
    this.find = new Find({ can: () => this.canFind(), code: () => (this.shownMode() === "Edit" ? this.editor : null), go: (offset, cx) => this.jumpTo(offset, "center", cx), top: () => this.top?.offset ?? 0, back: () => this.handle?.focus() });
    this.jump = null; this.jumps = 0; // where the drawn text was last sent, and how many times (each runs once)
    this.comment = InputState.new({ placeholder: COMMENT_HINT });
    this.hint = COMMENT_HINT;
    this.comment.on("submit", (_e, cx) => this.send(cx));
    const file = typeof p.file === "string" ? p.file : "";
    const start = file === "~" || file.startsWith("~/") ? (this.on ? "" : home() + file.slice(1)) : file;
    // Opened on a review item (props review_dir and review_id): review.js adds the strip and the
    // answer to this one tab. Items live on this computer.
    const item = p.review_dir === undefined || this.on || isEpub(start) || isPdf(start) || !ABSOLUTE.test(start) ? null : reviewItemOf(p);
    this.review = item ? new Review(this, item, start) : null;
    this.draft = null; // Review of the person's own doc, while it is the view (draft.js); `mode` is Read under it
    this.marks = null; // what changed since the doc was last read (marks.js)
    this.others = new OtherTabs(this); // and which other tabs' docs did
    if (this.review) this.wary = true;
    if (!checking()) this.sizeKeys(cx); // before the first run: commands()
    this.picker = new Picker(this, (text) => this.readAs(text), cutOff);
    if (start && ABSOLUTE.test(start)) this.open(start, cx);
    else if (file) this.error = `Give an absolute path, not "${file}"`;
    else this.pick(cx);
    if (checking()) return;
    this.tellChat(this.look()); // a look picked before chat could follow, or worked out by an older look.js
    this.review?.start(cx);
    this.findJournal(cx);
    // The poll also catches a save made before the folder watch started, and a journal started later.
    // While a local folder watch is active, only run the fallback file read every 6th tick (60 s).
    this.pollTicks = 0;
    cx.timer.every(this.on ? 5000 : 10000, (cx) => {
      if (typeof copyShown === "function" && !copyShown()) return;
      this.pollTicks = (this.pollTicks + 1) % 6;
      if (this.file && !isEpub(this.file) && !isPdf(this.file) && (this.on || !this.watching || this.pollTicks === 0)) this.load(cx);
      this.findJournal(cx);
      this.marks?.again(cx);
      if (this.pollTicks % (this.on ? 6 : 2) === 0) this.lookAtOthers(cx); // 30 s and 20 s
    });
  }

  // Whether the shown doc is drawn with images, diagrams and raw HTML off.
  get untrusted() { return this.wary || onShelf(this.file); }

  // Shows another doc in this pane once an unsaved edit is saved; a failed save stays put and
  // says so. `where` is "here" (the shown tab now holds it) or "new" (a tab of its own, or the
  // tab that already holds it). A tab that already shows the file just comes forward.
  open(file, cx, where = "here") {
    if (typeof file !== "string" || !ABSOLUTE.test(file)) return;
    this.picking = false; this.railOver = false; this.outlineOpen = false; this.tabsOpen = false;
    if (file === this.file) { cx.notify(); return; }
    this.afterSave(cx, (cx) => this.show(file, cx, where));
  }

  // Runs `next` now, or once an unsaved edit is saved; a failed save (or newer typing during
  // the write) stays put. `next` gets the cx to use: the caller's is dead once a save was waited for.
  afterSave(cx, next) {
    if (this.dirty || this.saving) {
      const pending = this.dirty ? this.save(cx) : this.saving;
      cx.spawn(async (cx) => { if (await pending && !this.dirty) next(cx); });
      return;
    }
    next(cx);
  }

  show(file, cx, where = "here") {
    ({ tabs: this.tabs, active: this.active } = placeTab(this.tabs, this.active, file, where, undefined, this.journal));
    this.jump = null; this.top = null; // they pointed into the doc shown before
    this.endDraft();
    this.opened = new Set(); this.folded = null;
    this.file = file; this.text = null; this.previewed = null; this.error = null; this.selection = null; this.status = null; this.readStatus = null; this.coveredStatus = null; this.mode = "Read";
    this.epubMeta = null; this.epubChapter = null; this.epubIndex = 0; this.epubLoading = false; this.epubReq = (this.epubReq ?? 0) + 1;
    this.pdfMode = isPdf(file); this.pdfUrl = null; this.pdfRealPath = null; this.pdfOpened = false; this.pdfDispatched = false; this.pdfNote = null; this.pdfText.drop();
    this.saved = null; this.dirty = false; this.editor?.release(); this.editor = null; this.linksIn = [];
    this.watch?.cancel?.(); this.watch = null; this.watching = false;
    this.marks = checking() || isEpub(file) || isPdf(file) || this.review?.holds(file) ? null : this.newMarks(file);
    this.reload(cx);
    if (checking()) return;
    if (this.review?.holds(file)) { this.root = null; this.vault = null; cx.notify(); return; } // a session's copy: in no vault, nothing links to it, and its text holds still
    this.locate(cx);
    this.lookAtOthers(cx); // the tab just left may have marks still
    if (!this.on && !isEpub(file) && !isPdf(file)) this.follow(cx);
    cx.notify();
  }

  // A save often replaces the file, so watch its folder; filter batches to this file's basename
  // (or the watched folder itself on overflow) so sibling edits don't re-read the whole doc.
  follow(cx) {
    const folder = this.file.replace(/\/[^/]*$/, "") || "/";
    const file = this.file;
    const plain = (p) => String(p ?? "").replace(/^\\\\\?\\/, "").replace(/[\\/]+/g, "/").replace(/(.)\/+$/, "$1");
    const dir = plain(folder);
    const target = plain(file);
    const name = target.slice(target.lastIndexOf("/") + 1);
    const touchesFile = (changed) => changed.some((raw) => {
      if (typeof raw !== "string" || !raw) return true;
      const p = plain(raw);
      const base = p.slice(p.lastIndexOf("/") + 1);
      return p === dir || p === target || base === name;
    });
    this.watching = true;
    cx.spawn(async (cx) => {
      try {
        while (this.file === file) {
          this.watch = watchFolder(folder);
          const changed = await this.watch;
          if (!changed.length || this.file !== file) return;
          if (!touchesFile(changed)) continue;
          this.load(cx);
        }
      } catch { /* the poll carries on */ }
      finally { if (this.file === file) this.watching = false; }
    });
  }

  epubStorageKey(file) {
    const raw = `epub-ch:${this.on ?? ""}:${file}`;
    if (raw.length <= 512) return raw;
    let h = 2166136261;
    for (let i = 0; i < raw.length; i++) { h ^= raw.charCodeAt(i); h = Math.imul(h, 16777619); }
    return `epub-ch:${(h >>> 0).toString(16)}`;
  }

  readSavedEpubChapter(file) {
    try {
      const raw = localStorage.getItem(this.epubStorageKey(file));
      if (!raw) return 0;
      const parsed = JSON.parse(raw);
      return Number.isInteger(parsed?.chapter) && parsed.chapter >= 0 ? parsed.chapter : 0;
    } catch { return 0; }
  }

  saveEpubChapter(file, index) {
    try {
      localStorage.setItem(this.epubStorageKey(file), JSON.stringify({ chapter: index }));
    } catch { /* ignore storage quota or unavailability */ }
  }

  epubCacheKey(file, index) {
    return `${this.on ?? "local"}:${file}#${index}`;
  }

  loadEpub(cx) {
    const file = this.file, read = ++this.reads;
    this.epubLoading = true;
    cx.spawn(async (cx) => {
      let r;
      try {
        r = await exec("python3", ["-I", "-c", EPUB_PY, file, "meta"], { on: this.on, timeout: 15000 });
      } catch (e) {
        if (read !== this.reads || file !== this.file) return;
        this.epubLoading = false; this.error = `Cannot read EPUB: ${clean(String(e))}`; this.text = null; cx.notify(); return;
      }
      if (read !== this.reads || file !== this.file) return;
      if (r.code !== 0) {
        this.epubLoading = false; this.error = clean((r.stderr || r.stdout || "").trim()) || `Cannot read EPUB (exit ${r.code})`; this.text = null; cx.notify(); return;
      }
      const meta = parseEpubMeta(r.stdout);
      if (!meta || !meta.chapters.length) {
        this.epubLoading = false; this.error = "This EPUB has no readable chapters."; this.text = null; cx.notify(); return;
      }
      this.epubMeta = meta;
      const saved = this.readSavedEpubChapter(file);
      const start = Math.min(Math.max(0, saved), meta.chapters.length - 1);
      this.epubIndex = start;
      cx.notify();
      this.loadEpubChapter(start, cx);
    });
  }

  loadEpubChapter(index, cx, anchor = null) {
    const file = this.file, meta = this.epubMeta;
    if (!meta || !Number.isInteger(index) || index < 0 || index >= meta.chapters.length) return;
    const req = ++this.epubReq;
    const key = this.epubCacheKey(file, index);
    this.epubIndex = index;
    this.saveEpubChapter(file, index);
    const cached = this.epubCache.get(key);
    if (cached) {
      this.applyEpubChapter(cached, cx, anchor);
      this.preloadNextEpubChapter(cx);
      return;
    }
    this.epubLoading = true;
    const failed = (cx, text) => {
      this.epubLoading = false;
      if (this.text === null) this.error = text; else this.status = { level: "error", text, again: (cx) => this.loadEpubChapter(index, cx, anchor) };
      cx.notify();
    };
    cx.notify();
    cx.spawn(async (cx) => {
      let r;
      try {
        r = await exec("python3", ["-I", "-c", EPUB_PY, file, "chapter", String(index)], { on: this.on, timeout: 15000 });
      } catch (e) {
        if (file !== this.file || req !== this.epubReq) return;
        failed(cx, `Cannot extract chapter: ${clean(String(e))}`); return;
      }
      if (file !== this.file || req !== this.epubReq) return;
      if (r.code !== 0) {
        failed(cx, clean((r.stderr || r.stdout || "").trim()) || `Cannot extract chapter (exit ${r.code})`); return;
      }
      let parsed;
      try { parsed = JSON.parse(r.stdout); } catch {
        failed(cx, "EPUB extractor returned invalid chapter data."); return;
      }
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        failed(cx, "EPUB extractor returned invalid chapter data."); return;
      }
      const chapter = {
        index: Number.isInteger(parsed.index) && parsed.index >= 0 ? parsed.index : index,
        title: clean(parsed.title || meta.chapters[index]?.title || `Chapter ${index + 1}`),
        href: clean(parsed.href || meta.chapters[index]?.href || ""),
        markdown: typeof parsed.markdown === "string" ? parsed.markdown : "",
        anchors: Array.isArray(parsed.anchors) ? parsed.anchors : [],
      };
      this.epubCache.set(key, chapter);
      this.applyEpubChapter(chapter, cx, anchor);
      this.preloadNextEpubChapter(cx);
    });
  }

  applyEpubChapter(chapter, cx, anchor = null) {
    this.epubChapter = chapter;
    this.epubIndex = chapter.index;
    this.epubLoading = false;
    this.error = null;
    this.mode = "Read";
    this.selection = null; // another chapter may hold the same words
    this.status = anchor ? { level: "info", text: `Opened Chapter ${chapter.index + 1} (#${clean(anchor)}).` } : null;
    const text = chapter.markdown.length > LIMIT ? chapter.markdown.slice(0, LIMIT) + "\n\n… (chapter truncated)" : chapter.markdown;
    this.truncated = chapter.markdown.length > LIMIT;
    this.adopt(text, cx);
    // A link to a heading goes to it; any other way in starts the chapter at its top.
    // The anchor keeps the heading's inline markup, and only its first 120 characters.
    const named = anchor ? chapter.anchors.find((a) => a?.id === anchor && a.level && typeof a.text === "string")?.text : null;
    const words = named ? outline(`# ${named}`)[0]?.text : null;
    this.jumpTo((words && this.heads.find((h) => named.length < 120 ? h.text === words : h.text.startsWith(words))?.offset) || 0, "top", cx);
  }

  preloadNextEpubChapter(cx) {
    const file = this.file, meta = this.epubMeta, read = this.reads;
    const next = this.epubIndex + 1;
    if (!meta || next >= meta.chapters.length) return;
    const key = this.epubCacheKey(file, next);
    if (this.epubCache.has(key)) return;
    cx.spawn(async () => {
      try {
        const r = await exec("python3", ["-I", "-c", EPUB_PY, file, "chapter", String(next)], { on: this.on, timeout: 15000 });
        if (read !== this.reads || file !== this.file || r.code !== 0) return;
        const parsed = JSON.parse(r.stdout);
        if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return;
        this.epubCache.set(key, {
          index: Number.isInteger(parsed.index) && parsed.index >= 0 ? parsed.index : next,
          title: clean(parsed.title || meta.chapters[next]?.title || `Chapter ${next + 1}`),
          href: clean(parsed.href || meta.chapters[next]?.href || ""),
          markdown: typeof parsed.markdown === "string" ? parsed.markdown : "",
          anchors: Array.isArray(parsed.anchors) ? parsed.anchors : [],
        });
      } catch { /* silent background preload */ }
    });
  }

  stepEpubChapter(delta, cx) {
    if (!this.epubMeta) return;
    const next = this.epubIndex + delta;
    if (next < 0 || next >= this.epubMeta.chapters.length) return;
    this.loadEpubChapter(next, cx);
  }

  loadPdf(cx) {
    const file = this.file, read = ++this.reads;
    this.pdfMode = true; this.mode = "Read"; this.error = null; this.pdfOpened = false; this.pdfDispatched = false; this.pdfNote = null;
    if (this.on) {
      this.pdfNote = "Remote PDF — local Browser handoff is unavailable over SSH.";
      cx.notify();
      this.extractPdfText(cx);
      return;
    }
    cx.spawn(async (cx) => {
      const realPath = (await this.real(file)) ?? file;
      if (read !== this.reads || file !== this.file) return;
      this.pdfRealPath = realPath;
      this.pdfUrl = encodeFileUrl(realPath);
      if (this.pdfUrl) {
        const res = await this.openBrowser(this.pdfUrl);
        if (read !== this.reads || file !== this.file) return;
        if (res.ok && res.confirmed) {
          this.pdfOpened = true;
          this.pdfDispatched = true;
        } else if (res.ok) {
          this.pdfDispatched = true;
          this.pdfOpened = false;
          this.pdfNote = "Sent to the Browser pane; extracting inline text preview…";
          cx.notify();
          this.extractPdfText(cx, { preserveNote: true });
          return;
        } else {
          this.pdfOpened = false;
          this.pdfDispatched = false;
          this.pdfNote = `Browser could not open local PDF (${res.error}). This requires local PDF support in the Browser pane; falling back to text extraction.`;
          cx.notify();
          this.extractPdfText(cx, { preserveNote: true });
          return;
        }
      } else {
        this.pdfNote = "Cannot build a file URL for this PDF path.";
      }
      cx.notify();
    });
  }

  reopenPdfInBrowser(cx) {
    if (this.on || !this.pdfUrl) return;
    const file = this.file, read = this.reads;
    cx.spawn(async (cx) => {
      const res = await this.openBrowser(this.pdfUrl);
      if (read !== this.reads || file !== this.file) return;
      if (res.ok && res.confirmed) {
        this.reads += 1;
        this.pdfText.drop();
        this.pdfOpened = true;
        this.pdfDispatched = true;
        this.pdfNote = null;
        this.status = { level: "info", text: "Opened PDF in the Browser pane." };
      } else if (res.ok) {
        this.pdfDispatched = true;
        this.pdfOpened = false;
        this.status = { level: "info", text: "Sent PDF open request to the Browser pane." };
      } else {
        this.pdfOpened = false;
        this.pdfDispatched = false;
        this.pdfNote = `Browser could not open local PDF (${res.error}). This requires local PDF support in the Browser pane.`;
        this.status = { level: "error", text: this.pdfNote };
        if (this.text === null) this.extractPdfText(cx, { preserveNote: true });
      }
      cx.notify();
    });
  }

  extractPdfText(cx, { preserveNote = false } = {}) {
    if (this.pdfText.busy()) return;
    const priorNote = preserveNote ? this.pdfNote : null;
    if (!preserveNote) this.pdfNote = null;
    this.pdfText.start(cx, { priorNote });
  }

  // What stopped it reads as a note over the button, which is the way to try again.
  async readPdfText(go, { priorNote }) {
    const file = this.file, read = this.reads;
    const target = this.pdfRealPath ?? file;
    const unconfirmedDispatch = this.pdfDispatched && !this.pdfOpened;
    const joinNote = (msg) => {
      if (this.pdfDispatched && !this.pdfOpened) return `Sent to the Browser pane (unconfirmed). ${msg}`;
      return priorNote ? `${priorNote} ${msg}` : msg;
    };
    let r;
    try {
      r = await go.exec("pdftotext", ["-layout", "-nopgbrk", "--", target, "-"], { on: this.on });
    } catch (e) {
      go.check();
      if (read !== this.reads || file !== this.file) return;
      this.pdfNote = joinNote(this.on
        ? `Cannot run pdftotext on ${this.on}: ${clean(String(e))}`
        : `pdftotext is not available (${clean(String(e))}). Install poppler to extract text here.`);
      return;
    }
    if (read !== this.reads || file !== this.file) return;
    if (r.code !== 0) {
      const why = clean((r.stderr || r.stdout || "").trim());
      this.pdfNote = joinNote(/not found|enoent/i.test(why)
        ? "pdftotext is not installed on this machine. Install poppler to extract text here."
        : `Could not extract PDF text: ${why || `exit ${r.code}`}`);
      return;
    }
    if (r.stdout.includes("\0")) {
      this.pdfNote = joinNote("Extracted output contained binary data and was rejected.");
      return;
    }
    const sanitized = clean(r.stdout.replace(/\r\n?/g, "\n"));
    const trimmed = sanitized.trim();
    if (!trimmed) {
      this.pdfNote = joinNote("No extractable text found in this PDF (it may contain scanned images).");
      return;
    }
    const next = sanitized.length > LIMIT ? sanitized.slice(0, LIMIT) + "\n\n… (file truncated)" : sanitized;
    this.truncated = sanitized.length > LIMIT;
    this.adopt(next, go.cx);
    if (this.pdfDispatched && !this.pdfOpened) {
      this.pdfNote = null;
      this.status = {
        level: "info",
        text: "Open request sent to the Browser pane (unconfirmed); showing extracted PDF text (read-only).",
      };
    } else if (priorNote && !unconfirmedDispatch) {
      this.status = {
        level: "error",
        text: `${priorNote} Showing extracted PDF text (read-only).`,
      };
    } else {
      this.status = {
        level: "info",
        text: "Showing extracted PDF text (read-only).",
      };
    }
  }

  // Reads the shown file from the start: on opening it, and on Try again.
  reload(cx) {
    this.error = null; this.reading = Date.now();
    const at = this.reading;
    pulse(cx, () => this.reading === at && this.text === null && this.error === null && !this.pdfMode);
    this.load(cx);
    cx.notify();
  }

  load(cx) {
    if (isEpub(this.file)) { this.loadEpub(cx); return; }
    if (isPdf(this.file)) { this.loadPdf(cx); return; }
    const file = this.file, read = ++this.reads;
    cx.spawn(async (cx) => {
      let text, error = null;
      // A review item's text is read once, with its hash, and holds still while it is answered.
      try { text = this.review?.holds(file) ? await this.review.read(cx) : await readTextFile(file, { on: this.on }); }
      catch (e) { error = `Cannot read this file: ${e}`; }
      if (read !== this.reads || file !== this.file) return;
      if (!error && text === null) error = "This file is no longer available";
      else if (!error && text.includes("\0")) error = "Binary file · not markdown";
      // The journal moves between folders: look for it again now, not at the next poll.
      if (text === null && file === this.journal) this.findJournal(cx);
      if (error && this.dirty) {
        // An unsaved edit stays on screen; findJournal may find the file moved and save it there.
        // Preserve any prior non-read status (e.g. "Not saved" / "Not sent") across transient read failures.
        if (this.status !== null && this.status !== this.readStatus) this.coveredStatus = this.status;
        this.status = this.readStatus = { level: "error", text: text === null ? "This file is no longer here. Your edit is still on screen." : `${error}. Your edit is still on screen.` };
      } else if (error) {
        if (this.error === error && this.text === null) return;
        this.error = error; this.text = null;
      } else {
        const next = cutOff(text);
        // Only the status the failed read above set goes; a save failure or a send's stays (or comes back if covered).
        const cleared = this.status !== null && this.status === this.readStatus;
        if (cleared) this.status = this.coveredStatus ?? null;
        this.readStatus = null;
        this.coveredStatus = null;
        if (next === this.text && !this.error) { if (cleared) cx.notify(); return; }
        this.truncated = text.length > LIMIT;
        if (this.review?.holds(file)) this.review.cut = this.truncated;
        // An unsaved edit wins over the disk: its save meets the stale check and says so.
        if (this.dirty) { this.planAtFull(next); this.preview(this.editor.value(), cx); this.text = next; }
        else {
          const opened = this.text === null; // not a doc read again because it changed
          this.adopt(next, cx);
          if (opened) this.keepSplit(cx);
        }
        this.error = null;
        if (this.editor && !this.dirty) { this.saved = next; this.editor.set_value(next); this.dirty = false; this.find.changed(); }
      }
      cx.notify();
    });
  }

  // The doc's text, and what Read and the outline draw from it.
  // The view comes first: a text is never there to answer over what was drawn before it.
  adopt(text, cx) { this.planAtFull(text); this.preview(text, cx); this.text = text; }

  // A plan opens at Full, and so does a doc that becomes one: it can be approved from here.
  planAtFull(text) {
    const plan = (doc) => doc !== null && isPlan(this.file ?? "", doc);
    if (plan(text) && !plan(this.text)) { this.level = 1; this.pinched = 0; }
  }

  // What Read draws. A highlight stays on its words when the change is all after them, or all before
  // them (then it moves along). Otherwise its range may point at other words, so it goes.
  draws(next) {
    const old = this.view, s = this.selection, same = this.drawnMode === this.mode;
    this.view = next; this.drawnMode = this.mode;
    // The reader's place holds: a list with more or fewer blocks would start over from its top.
    if (same && typeof old === "string" && old !== next && this.top && !this.top.at_top) {
      this.top = { ...this.top, offset: movedPlace(old, next, this.top.offset) };
      this.jump = { offset: this.top.offset, align: "hold", request: ++this.jumps };
    }
    if (!s || old === next) return;
    if (s.range && typeof old === "string") {
      const { start, end } = s.range, by = next.length - old.length;
      // One character more on the changed side, so a word that grew or shrank isn't taken as unchanged.
      if (old.slice(0, end + 1) === next.slice(0, end + 1)) return;
      const from = Math.max(0, start - 1);
      if (from + by >= 0 && old.slice(from) === next.slice(from + by)) { this.selection = { ...s, range: { start: start + by, end: end + by } }; return; }
    }
    this.selection = null;
    if (!this.status && this.comment?.value().trim()) this.status = { level: "info", text: "The doc changed around the highlight, so the comment no longer quotes it." };
  }
  // A review item's markdown as Read draws it: no image, and no link into a vault it doesn't have.
  asDrawn(text) { return forReading(wholeText(text)).text.replace(/!(?=\[)/g, "!\u2060"); }
  preview(text, cx) {
    this.previewed = text;
    if (isEpub(this.file) || isPdf(this.file)) {
      this.props = [];
      // Book and extracted PDF text stay untrusted: neutralize image syntax so no remote fetches fire.
      this.draws(String(text ?? "").replace(/!(?=\[)/g, "!\u2060"));
      this.heads = isEpub(this.file) ? outline(this.view) : [];
      return;
    }
    if (text == null) return; // the next doc is still loading
    // A review item has no vault to link into, and a link by name hides part of what it says.
    const item = Boolean(this.review?.holds(this.file));
    const key = this.diagramKey(), read = this.drawnFrom(text, key), whole = read.text;
    this.props = read.props; this.whole = whole; this.plain = read.plain; this.swaps = read.swaps;
    this.folded = this.level > 1 && this.folds() ? fold(whole, this.level, this.opened, this.picks()) : null;
    this.using = this.folded ? this.picks() : null;
    this.uncovered = Boolean(this.using) && !picksCover(this.using, whole);
    this.draws(this.folded?.text ?? whole);
    this.draft?.follow();
    if (!item || this.mode !== "Source") this.heads = outline(this.view); // Source keeps Read's outline
    if (cx && !this.untrusted && this.mode !== "Edit" && this.wantedDiagram(read.source, key) != null) this.drawDiagrams(cx);
    if (cx) this.marks?.drew(cx);
  }

  // A markdown text as Read draws it whole: { text, props, source, plain, swaps }. `props` is its
  // front matter, `source` the text its diagrams are found in, `plain` the text before they are put
  // in, and `swaps` what putting them in changed.
  drawnFrom(text, key = this.diagramKey()) {
    const item = Boolean(this.review?.holds(this.file));
    const read = item && this.mode === "Source" ? { props: [], text: sourceText(text) } : forReading(item ? wholeText(text) : withWikilinks(text));
    // An untrusted file: a word joiner between every `!` and `[`, so no image is drawn, and its
    // diagrams stay code (a drawn diagram is an image made from the file's text).
    const drawn = (source) => this.diagrams.get(key + source);
    const plain = this.untrusted ? read.text.replace(/!(?=\[)/g, "!\u2060") : read.text;
    return { text: this.untrusted ? plain : withDiagrams(plain, drawn), props: read.props, source: read.text, plain, swaps: this.untrusted ? [] : diagramSwaps(plain, drawn) };
  }

  // Not the journal: its agent writes in it all the time, so its dot would never go out.
  lookAtOthers(cx) {
    const files = this.tabs.filter((f) => f !== this.file && f !== this.journal && !isEpub(f) && !isPdf(f) && !this.review?.holds(f));
    this.others.look(files, cutOff, (text) => this.readAs(text), cx);
  }
  newMarks(file) { return new Marks(this, file); }
  // Whether a list of changes is drawn in place of the doc.
  listsChanges() { return this.review?.holds(this.file) ? Boolean(this.review.showing && this.review.diff?.changes) : Boolean(this.marks?.listing()); }
  // Back to the doc from the list of changes.
  hideChanges() { if (this.review?.holds(this.file)) this.review.showing = false; else if (this.marks) this.marks.showing = false; }

  // Whether the zoom levels apply: a markdown file in Read. A review item is answered as raised, so
  // it is always drawn whole, and so is a draft in Review; Split shows what is being typed.
  folds() { return this.mode === "Read" && !this.draft && Boolean(this.file) && !isEpub(this.file) && !isPdf(this.file) && !this.review?.holds(this.file); }

  docKey() { return JSON.stringify([this.on ?? null, this.file]); }
  picks() { return this.claude ? picked.get(this.docKey()) ?? null : null; }

  // The Claude that reads a doc when asked: one choice for every Doc pane, kept by the app.
  model() { return modelOf(shared(MODEL_KEY)); }

  // First sentences or Claude's. Claude reads the doc only when asked here, and once: its picks are
  // kept, across a restart too, until `again`. The doc can change meanwhile; a paragraph it no longer has is just not found.
  choose(claude, cx, again = false) {
    const key = this.docKey(), doc = this.whole;
    const show = (cx) => { this.preview(this.previewed, cx); cx.notify(); };
    if (this.choosing.has(key)) this.choosing.set(key, claude); // the last press wins when the answer lands
    if (!claude || (picked.has(key) && !again)) {
      const asked = this.picksFor.of(key);
      if (asked.state === "failed" || asked.state === "stopped") { asked.drop(); cx.notify(); }
      this.claude = claude;
      if (this.picks() !== this.using) show(cx);
      return;
    }
    if (this.picksFor.of(key).busy()) return;
    if (!picksInput(doc)) { this.status = { level: "info", text: "This doc is too long for Claude's picks, or has nothing to choose from." }; cx.notify(); return; }
    this.status = null;
    this.picksFor.of(key).start(cx, key, again);
  }

  // Asks Claude about the doc as it is now, and shows its picks unless First ones was pressed since.
  async askPicks(go, key, again) {
    const doc = this.whole, input = this.docKey() === key ? picksInput(doc) : null;
    if (!input) throw failure("This doc is too long for Claude's picks, or has nothing to choose from.");
    this.choosing.set(key, true);
    let wanted;
    try {
      const kept = again ? null : await earlierPicks(key);
      if (kept && picksFit(kept, doc)) hold(key, kept);
      else {
        const by = this.model(), [claude, ...args] = picksArgv(by), r = await go.must(claude, args, { cwd: home(), stdin: input }, "Claude didn't pick.");
        const picks = parsePicks(r.stdout, doc);
        if (!picks?.size) throw failure("Claude's answer named no sentences.", clean(r.stdout));
        picks.by = by;
        hold(key, picks);
        await keepPicks(key, picks);
      }
    } finally {
      wanted = this.choosing.get(key);
      this.choosing.delete(key);
    }
    if (this.docKey() !== key || !wanted) return;
    this.claude = true;
    if (this.previewed != null) this.preview(this.previewed, go.cx);
  }

  // Zooms Read to `level`, keeping the paragraph at the top of the view in place.
  zoom(level, cx) {
    if (!LEVELS[level - 1] || level === this.level || !this.folds() || this.previewed == null) return;
    const before = this.folded, top = this.top;
    this.level = level; this.opened = new Set(); this.selection = null;
    this.hideChanges();
    this.preview(this.previewed, cx);
    if (top && !top.at_top) this.jumpTo(samePlace(before, this.folded, top.offset), "top", cx);
    cx.notify();
  }

  // Read's keys: 1 to 4 pick a level. A chord is someone else's.
  key(e, cx) {
    const { control, alt, platform, shift } = e.modifiers ?? {};
    if (control || alt || platform || shift || !/^[1-4]$/.test(e.key) || !this.folds()) return;
    cx.stop_propagation();
    if (!e.is_held) this.zoom(Number(e.key), cx);
  }

  // Fingers together show less, apart show more: a level for each PINCH of movement.
  pinch(e, cx) {
    if (e.touch_phase === "started") this.pinched = 0;
    if (!this.folds()) return;
    this.pinched += e.delta;
    if (Math.abs(this.pinched) < PINCH) return;
    const level = this.level + (this.pinched < 0 ? 1 : -1);
    this.pinched = 0;
    this.zoom(level, cx);
  }

  // A press on a cut's link: that block opens in full, or folds again.
  toggleFold(i, cx) {
    const key = this.folded?.keys[i];
    if (key === undefined) return;
    if (!this.opened.delete(key)) this.opened.add(key);
    this.jump = null;
    this.preview(this.previewed, cx);
    cx.notify();
  }

  // The first of the doc's diagrams (at most MAX_DIAGRAMS of them) not drawn yet.
  wantedDiagram(text, key) {
    return [...new Set(mermaidBlocks(text))].slice(0, MAX_DIAGRAMS).find((s) => !this.diagrams.has(key + s));
  }

  // Diagrams follow the theme: a theme change draws them again at the next preview.
  diagramKey() { this.colors = diagramColors(theme()); return JSON.stringify(this.colors) + "\n"; }

  // Draws the doc's mermaid blocks one at a time, each once (by source and colors). Split
  // waits for typing to pause; a block edited away while waiting is never drawn.
  drawDiagrams(cx) {
    if (this.drawingDiagrams) return;
    this.drawingDiagrams = true;
    cx.spawn(async (cx) => {
      let busy = 0;
      try {
        for (;;) {
          if (this.mode === "Split") while (Date.now() - this.typedAt < DIAGRAM_QUIET_MS) await cx.sleep(DIAGRAM_QUIET_MS);
          // Follows whatever the pane shows now: another tab's text, once loaded, is drawn next.
          if (this.previewed == null || this.mode === "Edit" || this.untrusted) return;
          const key = this.diagramKey(), text = forReading(withWikilinks(this.previewed)).text;
          const source = this.wantedDiagram(text, key);
          if (source == null) return;
          let entry;
          try { entry = { url: svgDataUrl(await mermaidSvg(source, this.colors)) }; }
          catch (e) {
            const why = String(e?.message ?? e);
            // A busy drawer (other panes drawing) is not this diagram's fault: wait and try again, a
            // few times; a stopped one is tried again at the next change.
            if (/waiting to be drawn/.test(why) && ++busy <= 10) { await cx.sleep(1000); continue; }
            if (/waiting to be drawn|worker/.test(why)) return;
            entry = { error: why };
          }
          busy = 0;
          this.diagrams.set(key + source, entry);
          if (entry.url) this.diagramSources.set(entry.url, source);
          // Forget drawings this doc no longer shows, oldest first; the doc's own stay.
          const shown = new Set(mermaidBlocks(text).map((s) => key + s));
          for (const [k, old] of this.diagrams) {
            if (this.diagrams.size <= MAX_DIAGRAMS) break;
            if (shown.has(k)) continue;
            this.diagrams.delete(k);
            if (old.url) this.diagramSources.delete(old.url);
          }
          this.preview(this.previewed);
          cx.notify();
        }
      } finally { this.drawingDiagrams = false; }
    });
  }

  // Finds the vault (a folder up from the file holding `.obsidian`), then the notes linking here.
  locate(cx) {
    const file = this.file;
    cx.spawn(async (cx) => {
      const ups = upFrom(file, this.on ? null : home());
      let vaults = [];
      try {
        const r = await exec("sh", ["-c", 'for d in "$@"; do [ -d "$d/.obsidian" ] && printf "%s\\n" "$d"; done; true', "doc", ...ups], { on: this.on, timeout: 5000 });
        vaults = r.stdout.split("\n").filter(Boolean);
      } catch { /* no vault: the project folder is the root */ }
      if (file !== this.file) return;
      const { root, vault } = vaultRoot(file, vaults, this.folder);
      this.root = root; this.vault = vault;
      cx.notify();
      if (!isEpub(file) && !isPdf(file)) this.backlinks(cx);
    });
  }

  // Notes under the root that link to this one, by wikilink or by a markdown link to its file name.
  backlinks(cx) {
    const file = this.file, root = this.root;
    const name = file.split("/").pop(), stem = name.replace(/\.(md|markdown)$/i, "");
    cx.spawn(async (cx) => {
      let found = [];
      try {
        const r = await exec("grep", ["-rlF", "--include=*.md", "--include=*.markdown", "--exclude-dir=.git", "--exclude-dir=node_modules",
          "--exclude-dir=.obsidian", "-e", `[[${stem}]]`, "-e", `[[${stem}|`, "-e", `[[${stem}#`, "-e", `(${name})`, "-e", `/${name})`, "--", root], { on: this.on, timeout: 8000 });
        found = r.stdout.split("\n").filter((f) => f && f !== file).slice(0, 20);
      } catch { /* none shown */ }
      if (file !== this.file) return;
      this.linksIn = found;
      cx.notify();
    });
  }

  // A bare Doc pane, or the + button: the docs to open (picker.js).
  pick(cx) { this.picker.start(cx); }
  // A text as Read draws it, to tell whether a doc changed since it was read.
  readAs(text) { const { text: plain, props } = forReading(withWikilinks(text)); return { plain, props }; }

  // Retained: made from a handler, never from render.
  makeEditor() {
    const t = theme();
    const state = EditorState.new({ language: "md", readonly: Boolean(this.on || this.truncated), value: this.text ?? "", font_family: settings().font_family, font_size: 13, soft_wrap: true, line_numbers: false,
      syntax: { heading: t.accent, strong: t.foreground, emphasis: t.foreground, code: t.ansi2, quote: t.dim, list: t.accent, link: t.ansi4 } });
    // Split shows the edit as it is typed; debounce the full markdown/outline scan so rapid
    // typing on large docs stays responsive.
    state.on("change", (_e, cx) => {
      const value = state.value();
      const wasDirty = this.dirty;
      this.find.changed();
      this.dirty = value !== this.saved;
      this.foldRefused = false;
      if (this.mode === "Split") {
        this.typedAt = Date.now();
        if (cx?.timer?.after) {
          const gen = ++this.previewGen;
          if (wasDirty !== this.dirty) cx.notify();
          cx.timer.after(150, (cx) => {
            if (gen !== this.previewGen || this.mode !== "Split" || !this.editor) return;
            this.preview(this.editor.value(), cx);
            cx.notify();
          });
          return;
        }
        this.preview(value, cx);
      }
      cx.notify();
    });
    state.on("blur", (_e, cx) => { if (this.dirty) this.save(cx); });
    this.saved = this.text;
    return state;
  }

  // Shows another item, already read, in this item's tab: the new plan (review.js showNext).
  showReview(next, cx) {
    this.review.stop();
    this.review = next;
    next.start(cx);
    this.show(next.file, cx, "here");
  }

  // Never edited: a book, a PDF, or a review item, whose answer is for the text as raised.
  readOnly() { return isEpub(this.file) || isPdf(this.file) || Boolean(this.review?.holds(this.file)); }

  // The views this doc offers.
  modes() { return this.review?.holds(this.file) ? REVIEW_MODES : this.readOnly() ? ["Read"] : this.drafts() ? DRAFT_MODES : MODES; }

  // Whether Review is offered: a doc on this computer that isn't an agent's own (its journal, a Folio piece).
  drafts() { return !this.on && !this.untrusted && this.file !== this.journal; }
  endDraft() { this.draft?.stop(); this.draft = null; }
  // The view as its button names it: Review is Read with more around it.
  viewName() { return this.draft ? "Review" : this.shownMode(); }

  // Review opens over Read, on the doc as saved. Leaving it keeps the notes that weren't saved.
  setDraft(cx) {
    if (this.draft || this.text === null) return;
    this.setMode("Read", cx);
    this.selection = null; this.status = null;
    this.draft = new Draft(this, this.file);
    this.preview(this.previewed, cx); // whole: Review never folds
    cx.notify();
  }

  setMode(mode, cx) {
    if (!this.modes().includes(mode)) return;
    if (mode === "Review") return this.setDraft(cx);
    if (this.draft) {
      this.endDraft();
      this.selection = null;
      if (mode === "Read") { this.hideChanges(); this.preview(this.previewed, cx); cx.notify(); return; }
    }
    if (this.modes().includes("Split") && (mode !== "Split" || this.splitRoom)) this.split = mode === "Split";
    if (mode === this.mode || (mode === "Split" && !this.splitRoom)) return;
    this.selection = null; this.jump = null;
    this.hideChanges();
    if (this.dirty) { this.save(cx); this.preview(this.editor.value(), cx); }
    this.mode = mode;
    if (mode !== "Read" && !this.readOnly() && !this.editor && this.text !== null) this.editor = this.makeEditor();
    if (mode !== "Edit" && this.previewed != null) this.preview(this.previewed, cx); // draws what Edit skipped
    cx.notify();
  }

  // A doc opens in Split while that was the last view picked. Edit isn't kept: it hides the doc.
  keepSplit(cx) {
    if (!this.split || this.mode !== "Read" || !this.splitRoom || !this.modes().includes("Split")) return;
    this.editor ??= this.makeEditor();
    this.mode = "Split";
    this.preview(this.previewed, cx); // whole: Split never folds
  }

  // Saves the edit only if the file still holds what was loaded; else says so and keeps the edit.
  // One save at a time: a second waits for the first, so it compares against the text the first
  // wrote, not the text both started from. Resolves true when nothing is left unsaved.
  save(cx) {
    if (!this.editor || this.on || this.truncated) return Promise.resolve(!this.dirty);
    let finish;
    const done = new Promise((resolve) => { finish = resolve; });
    const prior = this.saving, file = this.file;
    this.saving = done;
    cx.spawn(async (cx) => {
      await prior;
      let ok = true;
      if (this.editor && file === this.file && this.dirty) {
        const next = this.editor.value(), was = this.saved;
        try {
          await writeTextFile(file, next, was);
          // The pane may show another file by now (a journal followed to a new path): leave its state alone.
          if (file === this.file) { this.marks?.saved(was, next); this.saved = next; this.dirty = this.editor?.value() !== next; this.adopt(next, cx); this.status = null; this.readStatus = null; this.coveredStatus = null; }
        } catch (e) {
          ok = false;
          if (file === this.file) this.status = { level: "error", text: `Not saved: the file changed on disk. Your edit is still here. (${e})` };
        }
      }
      if (this.saving === done) this.saving = null;
      finish(ok);
      cx.notify();
    });
    return done;
  }

  // Opens one URL in the right-hand Browser pane. `run("browser.open")` returns `null`
  // synchronously after queueing the request without propagating URL validation errors back to JS,
  // so `null`/`undefined` returns `{ ok: true, confirmed: false, error: null }`. Only an explicit
  // `true` or `{ ok: true }` (with no error) marks `confirmed: true`.
  async openBrowser(url) {
    try {
      const res = await run("browser.open", { url, place: "right" });
      if (res === false) return { ok: false, confirmed: false, error: "Browser refused the URL." };
      if (typeof res === "string" && res.trim()) return { ok: false, confirmed: false, error: clean(res.trim()) };
      if (res && typeof res === "object" && (res.ok === false || res.error)) {
        const msg = typeof res.error === "string" ? res.error : res.message ?? "Browser refused the URL.";
        return { ok: false, confirmed: false, error: clean(String(msg)) };
      }
      if (res === null || res === undefined) return { ok: true, confirmed: false, error: null };
      if (res === true || (typeof res === "object" && res.ok === true && !res.error)) {
        return { ok: true, confirmed: true, error: null };
      }
      return { ok: true, confirmed: false, error: null };
    } catch (e) {
      return { ok: false, confirmed: false, error: clean(String(e?.message ?? e)) || "Browser refused the URL." };
    }
  }

  // A link in the doc: another note under the root opens here; a web address opens outside.
  followLink(url, cx) {
    const cut = foldTarget(url);
    if (cut !== null) { this.toggleFold(cut, cx); return; }
    const target = linkTarget(url, this.file);
    if (!target) return;
    if (target.chapter != null) { if (this.epubMeta) this.loadEpubChapter(target.chapter, cx, target.anchor); return; }
    if (target.url) {
      cx.spawn(async (cx) => {
        const res = await this.openBrowser(target.url);
        if (!res.ok) {
          this.status = { level: "error", text: `Could not open link in Browser: ${res.error}` };
          cx.notify();
        }
      });
      return;
    }
    const root = this.root ?? this.file.replace(/\/[^/]*$/, "");
    cx.spawn(async (cx) => {
      let hit = target.file ?? null;
      if (target.note) {
        try {
          // `find -quit` is GNU-only; take the first line instead. Obsidian matches names in any case.
          const r = await exec("sh", ["-c", 'find "$1" \\( -name .git -o -name node_modules \\) -prune -o -type f -iname "$2" -print | head -n 1', "doc", root, noteFile(target.note).replace(/[[\]*?\\]/g, "\\$&")], { on: this.on, timeout: 8000 });
          hit = r.stdout.split("\n")[0] || null;
        } catch { /* not found */ }
        if (!hit) { this.status = { level: "info", text: `No note named "${target.note}" under ${tilde(root, home())}.` }; cx.notify(); return; }
      }
      // A link opens only a file whose real path is under the root: a doc can't point the pane at
      // a file elsewhere, or through a symlink, and an edit can't write there. One path per call,
      // and a path with a newline is refused, so output lines can't be confused.
      const realRoot = await this.real(root), realHit = await this.real(hit);
      if (!realHit) { this.status = { level: "info", text: `Not opened: ${hit} doesn't exist.` }; cx.notify(); return; }
      if (realRoot && inside(realHit, realRoot)) this.open(realHit, cx, "new");
      else { this.status = { level: "info", text: `Not opened: ${hit} is outside ${tilde(root, home())}.` }; cx.notify(); }
    });
  }

  // The real path of one file or folder, or null (missing, unreadable, or a newline in it).
  async real(path) {
    if (!path || path.includes("\n")) return null;
    try {
      const r = await exec("realpath", ["--", path], { on: this.on, timeout: 5000 });
      const out = r.stdout.replace(/\n$/, "");
      return r.code === 0 && out && !out.includes("\n") && ABSOLUTE.test(out) ? out : null;
    } catch { return null; }
  }

  // Sends one message to the doc's agent, only while it waits for a message (doc.js sendRefusal).
  // The agent must still be the one clicked for: same program, no state change since the click.
  // `by` is the button that was pressed: one of the two sends at a time.
  deliver(message, cx, after, by = this.sends) {
    const agent = agentOf(agents(), this.agent);
    if (agent && !this.agentApp) this.agentApp = agent.app;
    const refusal = sendRefusal(agent) ?? (this.agentApp && agent.app !== this.agentApp ? `${agent.name} is not the agent this doc came from.` : null);
    if (refusal) { this.status = { level: "info", text: refusal }; cx.notify(); return; }
    if (this.sending?.busy()) return;
    this.status = null;
    this.sends.drop(); this.approves.drop(); // what the last try said, on either button
    this.sending = by;
    by.start(cx, agent, message, after);
  }

  async deliverNow(go, agent, message, after) {
    const now = agentOf(agents(), this.agent);
    const again = sendRefusal(now) ?? (sameAgent(agent, now) ? null : `${agent.name} changed since you clicked.`);
    if (again) throw failure(again);
    const doc = this.docKey(), name = this.file?.split("/").pop();
    // Another doc is on screen by now: its bottom row says it too, with no Try again of this one's.
    const lost = (says, details) => {
      if (this.docKey() !== doc) this.status = { level: "error", text: clean(`${name}: ${says}`) };
      return failure(says, clean(details));
    };
    go.commit(); // a message on its way can't be called back
    let r;
    try { r = await hc(["send", agent.terminal, message]); } catch (e) { throw lost(`Couldn't tell if ${agent.name} got the message. Look at its terminal before you send again.`, String(e)); }
    if (r.code !== 0) throw lost(`${agent.name} didn't take the message.`, (r.stderr || r.stdout).trim());
    this.status = { level: "info", text: `Sent to ${agent.name}.` };
    after?.();
  }

  get sends() { return this.sendsFor.of(this.docKey()); }
  get approves() { return this.approvesFor.of(this.docKey()); }

  get pdfExtracting() { return this.pdfText.busy(); }

  // The two ways to answer the doc's agent, and what they said when it didn't work. The box keeps its
  // words until they have arrived. A button that can't be pressed has its reason in the label or box.
  sendButton(t, agent, refusal, { primary = true, label } = {}) {
    return this.sends.button(t, { primary, label, off: !this.sends.busy() && (!agent || Boolean(refusal) || Boolean(this.sending?.busy())), press: (cx) => this.send(cx) });
  }
  approveButton(t, refusal) {
    return this.approves.button(t, { off: !this.approves.busy() && (Boolean(refusal) || Boolean(this.sending?.busy())), press: (cx) => this.approve(cx) });
  }
  sendLine(t) { return this.sends.line(t) ?? (isPlan(this.file ?? "", this.text ?? "") ? this.approves.line(t) : null); }

  send(cx) {
    // The joiners an untrusted file or EPUB is drawn with aren't in the file: a quote leaves them out.
    const isBook = isEpub(this.file);
    const quote = (this.untrusted || isBook || isPdf(this.file)) ? this.selection?.text?.replaceAll("\u2060", "") : this.selection?.text;
    const targetPath = isBook && this.epubMeta && this.epubChapter
      ? epubCommentPrefix(this.path(), this.epubChapter.index, this.epubChapter.title)
      : this.path();
    const typed = this.comment.value(), message = commentMessage(targetPath, quote, typed);
    if (!message) return;
    const words = this.selection?.text;
    this.deliver(message, cx, () => { if (this.comment.value() === typed) this.comment.set_value(""); if (this.selection?.text === words) this.selection = null; });
  }

  // The journal of the agent's Claude Code session, named by its terminal's `transcript_path`
  // label (set by the person's status line). Found, it becomes the first tab; a pane that opened
  // on the doc list shows it instead. Checked on every poll: when the terminal moves to another
  // session (`/clear`, a resume), the new journal takes the old one's place.
  findJournal(cx) {
    const label = terminals().find((x) => x.address === this.agent)?.labels?.[TRANSCRIPT_LABEL];
    if (typeof label !== "string" || this.seeking) return;
    this.seeking = true;
    cx.spawn(async (cx) => {
      let text = null, path = null, paths = [];
      try {
        paths = journalsOf(label, await this.journalHome());
        // Shown at the old path: only the new one is worth reading. Shown at the new one: nothing to find.
        const tries = this.journal === paths[0] ? [] : this.journal === paths[1] ? paths.slice(0, 1) : paths;
        for (const p of tries) {
          try { text = await readTextFile(p, { on: this.on }); } catch { text = null; }
          if (typeof text === "string") { path = p; break; }
        }
      } finally { this.seeking = false; }
      if (typeof text !== "string" || path === this.journal) return;
      // The shown journal has an unsaved edit and the file moved with its text unchanged: the same
      // journal. Follow it, keep the editor, and save there (the save still checks the new file).
      // Only from this label's old path to its new one: another session's journal is never taken over.
      if (this.journal === paths[1] && path === paths[0] && this.file === this.journal && this.dirty && text === this.saved) {
        const old = this.journal;
        this.file = path; this.journal = path; this.reads++;
        this.marks?.moved(path, cx);
        this.tabs = this.tabs.filter((f) => f !== path).map((f) => (f === old ? path : f));
        this.active = this.tabs.indexOf(path);
        this.watch?.cancel?.(); this.watch = null; this.watching = false;
        if (!checking()) { this.locate(cx); if (!this.on) this.follow(cx); }
        this.status = null; this.readStatus = null; this.coveredStatus = null;
        this.save(cx);
        cx.notify();
        return;
      }
      // Read again when it runs: a save may finish after the person picked another doc or a third session began.
      const swap = (cx) => {
        if (path === this.journal) return;
        const old = this.journal, oldShown = Boolean(old) && this.file === old;
        this.journal = path;
        if (old) { this.tabs = this.tabs.filter((f) => f !== old); this.active = this.tabs.indexOf(this.file); }
        ({ tabs: this.tabs, active: this.active } = withJournal(this.tabs, this.active, path));
        if (oldShown || (!this.file && !this.userPicked && !this.error)) this.open(path, cx);
        cx.notify();
      };
      // The old journal on screen saves first; a failed save keeps it (and its tab), and a later poll tries again.
      if (this.journal && this.file === this.journal) this.afterSave(cx, swap); else swap(cx);
    });
  }

  // The home folder where the journal is read: this app's, or the other machine's, asked once.
  // An answer that fails or isn't a path gives null, and journalsOf then returns only the old path.
  async journalHome() {
    if (!this.on) return home();
    // Cached only after the command ran and exited 0; a failure leaves it unset, so a later poll asks again.
    if (this.remoteHome === undefined) {
      try {
        const r = await exec("sh", ["-c", 'printf %s "$HOME"'], { on: this.on, timeout: 5000 });
        if (r.code === 0) this.remoteHome = r.stdout.trim() || null;
      } catch { /* the old path only, for now */ }
    }
    return this.remoteHome ?? null;
  }

  // Closes tab `i`. The shown tab saves first; the next tab shows, or the folder's docs when none is left.
  closeTab(i, cx) {
    const leaving = this.tabs[i];
    if (!leaving) return;
    // Found again by its file when it runs: a save may have finished after other tabs closed.
    const drop = (cx) => {
      const at = this.tabs.indexOf(leaving);
      if (at < 0) return;
      const wasShown = at === this.active;
      ({ tabs: this.tabs, active: this.active } = dropTab(this.tabs, this.active, at));
      if (!wasShown) { cx.notify(); return; }
      if (this.active >= 0) { this.picking = false; this.show(this.tabs[this.active], cx, "here"); return; }
      this.endDraft();
      this.file = null; this.text = null; this.previewed = null; this.error = null; this.status = null; this.readStatus = null; this.coveredStatus = null; this.selection = null; this.mode = "Read";
      this.epubMeta = null; this.epubChapter = null; this.epubIndex = 0; this.epubLoading = false; this.epubReq = (this.epubReq ?? 0) + 1;
      this.pdfMode = false; this.pdfUrl = null; this.pdfRealPath = null; this.pdfOpened = false; this.pdfDispatched = false; this.pdfText.drop(); this.pdfNote = null;
      this.saved = null; this.dirty = false; this.editor?.release(); this.editor = null; this.linksIn = [];
      this.watch?.cancel?.(); this.watch = null; this.reads++;
      this.picking = true; this.pick(cx);
      cx.notify();
    };
    if (i === this.active) this.afterSave(cx, drop); else drop(cx);
  }

  // What Copy takes: the highlighted part's markdown when something is highlighted in Read, else
  // the whole doc (as it is now in the editor, when it is being edited).
  copySource() {
    if (this.selection?.range && this.view && this.mode !== "Edit") {
      const stripJoiner = this.untrusted || isEpub(this.file) || isPdf(this.file);
      const picked = this.view.slice(this.selection.range.start, this.selection.range.end);
      const part = (this.folded ? withoutFolds(picked) : picked).replaceAll(stripJoiner ? "\u2060" : "\u0000", "");
      if (part.trim()) return { markdown: withoutDiagrams(fromView(part), (url) => this.diagramSources.get(url)), part: true };
    }
    return { markdown: this.editor ? this.editor.value() : this.text ?? "", part: false };
  }

  // Copy as markdown, as HTML source (both plain text), or as formatted text: the HTML turned
  // into rich text by macOS `textutil` and put on the clipboard by `pbcopy`, so a paste into
  // mail or a document keeps headings, emphasis and tables. Formatted copy is macOS only.
  copy(how, cx) {
    const { markdown, part } = this.copySource();
    const what = part ? "The highlighted part" : "The doc";
    if (how === "markdown") { cx.write_to_clipboard(markdown); this.status = { level: "info", text: `${what} is on the clipboard as markdown.` }; return; }
    // HTML and formatted copies carry the drawings (formatted only while it fits); markdown keeps
    // the diagram text.
    const key = this.diagramKey();
    const drawn = (source) => { const d = this.untrusted ? null : this.diagrams.get(key + source); return d?.url ? d : null; };
    const isDrawing = (url) => this.diagramSources.has(url);
    let html = toHtml(withDiagrams(markdown.replace(/\r\n?/g, "\n"), drawn), isDrawing);
    if (how === "html") { cx.write_to_clipboard(html); this.status = { level: "info", text: `${what} is on the clipboard as HTML.` }; return; }
    if (byteLength(html) > COPY_LIMIT) html = toHtml(markdown);
    if (byteLength(html) > COPY_LIMIT) { this.status = { level: "error", text: "Too long to copy as formatted text. Copy as HTML instead." }; return; }
    cx.spawn(async (cx) => {
      let ok = false, why = "";
      try {
        const page = `<!DOCTYPE html><html><head><meta charset="utf-8"></head><body>${html}</body></html>`;
        // textutil runs first and alone (-noload: no images or other files fetched), so a failure
        // leaves the clipboard as it was.
        const r = await exec("sh", ["-c", 'command -v textutil >/dev/null && command -v pbcopy >/dev/null || { echo "needs macOS (textutil and pbcopy)" >&2; exit 3; }; rtf=$(printf "%s" "$1" | textutil -noload -stdin -format html -convert rtf -stdout) || exit 4; printf "%s" "$rtf" | pbcopy -Prefer rtf', "doc", page], { timeout: 10000 });
        ok = r.code === 0; why = (r.stderr || "").trim() || `exit ${r.code}`;
      } catch (e) { why = String(e?.message ?? e); }
      this.status = ok ? { level: "info", text: `${what} is on the clipboard as formatted text.` }
        : { level: "error", text: `Not copied as formatted text: ${why.slice(0, 160)}` };
      cx.notify();
    });
  }

  // A second Doc pane beside this one, on the same doc and agent: two docs side by side.
  // The split goes beside the focused pane, which is this one after the click that asked.
  openBeside(file) {
    run("pane.split", { direction: "right", mod: "astrolabe-doc", props: { ...(this.review?.holds(file) ? this.review.props() : {}), file, agent: this.agent, folder: this.folder, on: this.on, untrusted: this.wary } });
  }

  // The + button: a tab with the docs to open; a pick takes its place.
  addTab(cx) {
    this.userPicked = true;
    this.picking = true;
    this.pick(cx);
    this.picker.focus(cx);
    cx.notify();
  }

  // Back to the doc that was on screen.
  stopPicking(cx) { this.picking = false; this.tabInView = null; cx.notify(); }

  // The pane's width, after layout. Redraws only when the layout or Split's room changes, so a
  // divider drag costs nothing in between; a menu open under the old layout closes.
  resized(width, cx) {
    this.width = width;
    const layout = widthClass(width, this.layout);
    let room = reaches(width, SPLIT_W, this.splitRoom);
    // Split folding to Read hides the editor, so an unsaved edit is saved first, and Split folds
    // only once nothing is left unsaved. A save refused (the file changed on disk) keeps Split on
    // screen with its status line, so the edit stays visible.
    if (!room && this.splitRoom && this.mode === "Split" && (this.dirty || this.saving)) {
      room = true;
      // One try per edit: a refused save isn't retried on every size event (foldRefused clears on typing).
      if (!this.folding && !this.foldRefused) {
        this.folding = true;
        const pending = this.dirty ? this.save(cx) : this.saving;
        cx.spawn(async (cx) => {
          const ok = await pending;
          this.folding = false;
          if (!ok) this.foldRefused = true;
          // Typing during the write leaves it dirty again: the next size event tries once more.
          else if (this.width != null) this.resized(this.width, cx);
        });
      }
    }
    if (layout === this.layout && room === this.splitRoom) return;
    this.layout = layout; this.splitRoom = room;
    if (room && this.text !== null) this.keepSplit(cx); // a doc opened while there was no room
    this.railOver = false; this.lookOpen = false; this.menuTab = null;
    this.outlineOpen = false; this.tabsOpen = false; this.moreOpen = false;
    cx.notify();
  }

  // Whether this draw has the text in it: not Edit, the list of docs, or a review's Changes.
  drawsText() {
    return Boolean(this.file) && !this.picking && this.text !== null && this.shownMode() !== "Edit" && !this.listsChanges();
  }

  // Whether Find has something to look in: the text drawn, or the editor alone in Edit.
  canFind() { return this.drawsText() || Boolean(this.file && this.text !== null && this.editor && !this.picking && this.shownMode() === "Edit"); }

  // Scrolls the drawn text to `offset` in it, once: the reader can scroll away again.
  jumpTo(offset, align, cx) {
    this.jump = { offset, align, request: ++this.jumps };
    cx.notify();
  }

  // A press on outline row `i`: the doc goes to that heading in the view that is open, and in Split
  // both sides do. The outline over the text, or in its menu, closes so the heading can be seen.
  goToHeading(i, cx) {
    if (!this.heads?.[i]) return;
    this.railOver = false; this.outlineOpen = false;
    const mode = this.shownMode();
    if (this.editor && (mode === "Edit" || mode === "Split")) {
      const typed = sameHeading(this.heads, i, outline(this.editor.value()));
      if (typed) this.editorTo(typed.offset, cx);
    }
    this.hideChanges(); // the Changes view has no headings
    let to = this.heads[i].offset;
    if (mode === "Source") { // drawn as one code block: its first line is the fence
      const from = this.view.indexOf("\n") + 1;
      const row = sameHeading(this.heads, i, outline(this.view.slice(from)));
      to = row ? from + row.offset : null;
    }
    if (mode !== "Edit" && to !== null) this.jumpTo(to, "top", cx);
    cx.notify();
  }

  // Puts the editor's caret at `offset`, its line at the top. The editor scrolls only as far as it
  // must, so it goes to the end first and comes up from there once that is drawn.
  editorTo(offset, cx) {
    const editor = this.editor, text = editor.value(), go = ++this.carets;
    const caret = (at) => editor.set_selected_range({ start: at, end: at });
    caret(text.length);
    cx.timer.after(50, () => { if (go === this.carets && editor === this.editor && editor.value() === text) caret(offset); });
  }

  // The outline's rows. The hover fill reaches 6 px past the words on each side.
  outlineRows(t) {
    const heads = this.heads ?? [];
    if (!heads.length) return [div().text_color(t.dim).child("No headings")];
    const top = heads.reduce((least, h) => Math.min(least, h.level), 6);
    return heads.map((h, i) => div().id(`doc-h-${i}`).mx(-6).pr(6).pl(6 + (h.level - top) * 10).rounded(RADIUS.control).truncate()
      .when(h.level === top, (el) => el.font_semibold()).text_color(t.foreground)
      .cursor_pointer().hover(lift(t)).active(sink).on_click((_e, cx) => this.goToHeading(i, cx)).child(isEpub(this.file) ? clean(h.text) : h.text));
  }

  // The view drawn: Split shows Read while the pane is too narrow, and comes back as it widens.
  shownMode() { return this.mode === "Split" && !this.splitRoom ? "Read" : this.mode; }

  toggleRail(cx) {
    if (this.layout !== "wide") { this.railOver = !this.railOver; cx.notify(); return; }
    this.railOpen = !this.railOpen;
    if (this.railOpen) localStorage.removeItem("rail"); else localStorage.setItem("rail", "closed");
    cx.notify();
  }

  approve(cx) {
    this.deliver(approveMessage(this.path()), cx, null, this.approves);
  }

  path() { return shown(this.file, this.root); }

  // Last chance for an unsaved edit; a stale file is left alone (the edit is lost with the pane).
  async close() {
    this.review?.keep(); this.draft?.stop();
    this.watch?.cancel?.();
    if (this.dirty && this.editor && !this.on && !this.truncated && !this.saving) {
      const was = this.saved, next = this.editor.value();
      try { await writeTextFile(this.file, next, was); await this.marks?.close(was, next); } catch { /* left alone */ }
    }
  }

  // ---- drawing ----

  link(t, id, text, onClick) {
    return div().id(id).cursor_pointer().text_color(t.muted).hover(brighten(t)).active(dimMore).on_click((_e, cx) => onClick(cx)).child(text);
  }

  button(t, id, text, primary, enabled, onClick) {
    return h_flex().id(id).h(32).px(14).flex_none().items_center().rounded(RADIUS.control).border_1().text_size(TEXT.body).font_medium()
      .border_color(primary ? t.solid : t.border).when(primary, (el) => el.bg(t.solid)).text_color(primary ? t.solid_foreground : t.foreground)
      .when(!enabled, (el) => el.opacity(STATE.disabled))
      .when(enabled, (el) => el.cursor_pointer().hover(dim).active(dimMore).on_click((_e, cx) => onClick(cx)))
      .child(text);
  }

  // A popover's box takes no styles and is as wide as its trigger, so a long name in it would push
  // what follows out of the row. This box around it can shrink, and the name in it then ends in "…".
  shrinking(id, popover) { return div().id(id).min_w(0).flex_shrink(1).child(popover); }

  // One tab: the file's name, its path on hover, and a close mark.
  tab(t, file, i) {
    const on = i === this.active && !this.picking;
    const journal = file === this.journal;
    const name = journal ? "Journal" : file.split("/").pop();
    // The name and the close mark are siblings, so a click on the mark never also opens the tab.
    return topTab(t, `doc-tab-${i}`, on)
      .child(this.shrinking(`doc-tab-name-${i}`, Popover.new(`doc-tab-pop-${i}`).anchor("top_left").mouse_button("right").open(this.menuTab === i)
        // A right-click opens the menu; a press outside or Escape closes it.
        .on_open_change((open, cx) => { if (open) this.menuTab = i; else if (this.menuTab === i) this.menuTab = null; cx.notify(); })
        .trigger(div().id(`doc-tab-open-${i}`).min_w(0).h(26).pl(10).pr(4).flex().items_center().tooltip(shown(file, this.root))
          .when(!on, (el) => el.cursor_pointer().on_click((_e, cx) => this.open(file, cx, "new")))
          .when(journal, (el) => el.child(svg("mods/astrolabe-doc/journal.svg").size(12).flex_none().mr(6).text_color(t.dim)))
          .child(div().min_w(0).truncate().child(name))
          .when(this.others.has(file), (el) => el.child(this.others.dot(t, `doc-tab-dot-${i}`).ml(6))))
        .content(this.tabMenu(t, file, i, journal))))
      .when(!journal, (el) => el.child(spot(div().id(`doc-tab-close-${i}`)).hover(lift(t)).active(sink).on_click((_e, cx) => this.closeTab(i, cx)).child(icon(t, "close", 12))))
      .when(journal, (el) => el.pr(6));
  }

  // The tab the docs to open are listed in. Its ✕ goes back to the open doc.
  pickTab(t) {
    return topTab(t, "doc-tab-pick", true).pl(12).child(div().min_w(0).truncate().child("Open a doc"))
      .when(Boolean(this.file), (el) => el.child(spot(div().id("doc-tab-pick-close")).hover(lift(t)).active(sink).on_click((_e, cx) => this.stopPicking(cx)).child(icon(t, "close", 12))))
      .when(!this.file, (el) => el.pr(12));
  }

  // One row of a menu. A disabled row says why on its right and takes no click.
  menuItem(t, id, text, act, why = null) {
    return h_flex().id(id).h(26).px(10).gap(16).items_center().rounded(RADIUS.control)
      .when(Boolean(why), (el) => el.text_color(t.dim).child(div().flex_1().child(text)).child(div().text_color(t.dim).child(why)))
      .when(!why, (el) => el.cursor_pointer().text_color(t.foreground).hover(lift(t)).active(sink)
        .on_click((_e, cx) => { act(cx); cx.notify(); }).child(text));
  }

  menuRule(t, id) { return div().id(id).h(1).my(4).mx(2).bg(t.border); }

  menuBox(t, id, w) {
    return v_flex().id(id).w(w).mt(4).p(4).gap(1).text_size(TEXT.meta).bg(t.popover).border_1().border_color(t.border).rounded(RADIUS.card).shadow_md();
  }

  // Copy's rows, in the ⋯ menu.
  copyItems(t, close) {
    return [["markdown", "Copy as markdown"], ["formatted", "Copy as formatted text"], ["html", "Copy as HTML source"]]
      .map(([how, text]) => this.menuItem(t, `doc-copy-${how}`, text, (cx) => { close(); this.copy(how, cx); }));
  }

  // The views as menu rows (narrow's ⋯); Split says why it's off while the pane is too narrow.
  modeItems(t, close, menu) {
    return this.modes().map((m) => this.menuItem(t, `doc-${menu}-${m}`, m === this.viewName() ? `${m} ✓` : m,
      (cx) => { close(); this.setMode(m, cx); }, m === "Split" && !this.splitRoom ? "wider pane" : null));
  }

  // A menu row that is on or off. The menu stays open, so the text shows each change.
  // `swatch` is the color the row is for; `dim` a row that does nothing until pressed.
  checkItem(t, id, text, on, act, { swatch = null, dim = false, mark = on ? "✓" : "" } = {}) {
    return h_flex().id(id).h(26).px(10).gap(8).items_center().rounded(RADIUS.control).cursor_pointer().text_color(dim ? t.dim : t.foreground)
      .hover(lift(t)).active(sink).on_click((_e, cx) => { act(cx); cx.notify(); })
      .when(Boolean(swatch), (el) => el.child(div().size(12).flex_none().rounded(RADIUS.mark).bg(swatch).opacity(dim ? STATE.disabled : 1)))
      .child(div().flex_1().child(text)).child(div().text_color(t.dim).child(mark));
  }

  // How Read draws the text: one choice for every Doc pane, kept by the app.
  look() { return lookOf(shared(LOOK_KEY)); }

  setLook(next) {
    setShared(LOOK_KEY, next);
    this.tellChat(next);
  }

  // Leaves chat its half of the look; the same value again changes nothing.
  tellChat(look) { setShared(CHAT_KEY, chatText(look, settings().font_family)); }

  // ⌘+, ⌘− and ⌘0 (ctrl off a Mac) while a Doc pane has the keyboard (keys.json, "mod:astrolabe-doc").
  sizeKeys(cx) {
    const me = Math.random().toString(36).slice(2);
    commands(cx, (command, cx) => {
      if (this.find.hear(command, cx)) return;
      if (command === "comment") return (this.draft?.input ?? this.comment).focus(); // "Add a comment" in the right-click menu (mod.json)
      const now = Date.now();
      const next = answered(shared(STEP_KEY), me, now) ? null : sizeCommand(this.look(), command);
      if (!next) return;
      setShared(STEP_KEY, { by: me, at: now });
      this.setLook(next);
    });
  }

  // The menu's first row: smaller, the size (a press goes back to where it started), bigger.
  sizeRow(t, look, set) {
    const step = (id, glyph, tip, next) => h_flex().id(id).size(24).flex_none().items_center().justify_center().rounded(RADIUS.control).tooltip(tip)
      .when(!next, (el) => el.text_color(t.dim).opacity(STATE.disabled))
      .when(Boolean(next), (el) => el.text_color(t.foreground).cursor_pointer().hover(lift(t)).active(sink)
        .on_click((_e, cx) => { set(next); cx.notify(); }))
      .child(glyph);
    return h_flex().id("doc-look-text").h(26).pl(10).pr(4).gap(2).items_center().text_color(t.foreground)
      .child(div().flex_1().child("Text size"))
      .child(step("doc-look-smaller", "−", "Smaller text", stepSize(look, -1)))
      .child(h_flex().id("doc-look-size").w(28).h(24).flex_none().items_center().justify_center().rounded(RADIUS.control).cursor_pointer()
        .hover(lift(t)).active(sink).tooltip(`Back to ${BODY}`).on_click((_e, cx) => { set({ ...look, size: BODY }); cx.notify(); }).child(String(look.size)))
      .child(step("doc-look-bigger", "+", "Bigger text", stepSize(look, 1)));
  }

  // The ready-made styles, each a small sample of itself. The one in use has the accent's border.
  styleTiles(t, look, set) {
    const using = styleOf(look);
    const sample = (name) => {
      const { family } = textBox(STYLES[name], settings().font_family);
      return div().h(24).flex().items_center().text_size(STYLES[name].size).text_color(name === "Strong" ? tint(t) : t.foreground)
        .when(Boolean(family), (el) => el.font_family(family)).when(name === "Strong", (el) => el.font_bold()).child("Aa");
    };
    return h_flex().id("doc-look-styles").px(6).pt(4).pb(6).gap(4).children(Object.keys(STYLES).map((name) =>
      v_flex().id(`doc-look-style-${name}`).flex_1().min_w(0).py(6).items_center().rounded(RADIUS.control).border_1().cursor_pointer()
        .border_color(name === using ? tint(t) : t.border).text_color(name === using ? t.foreground : t.muted).hover(lift(t)).active(sink)
        .on_click((_e, cx) => { set({ ...look, ...STYLES[name] }); cx.notify(); }).child(sample(name)).child(name)));
  }

  // One row of Customize: its name and its choices side by side.
  choiceRow(t, look, set, [field, name, choices]) {
    return h_flex().id(`doc-look-${field}`).h(28).pl(10).pr(4).gap(2).items_center().text_color(t.foreground)
      .child(div().flex_1().child(name))
      .children(choices.map((choice) => {
        const on = look[field] === choice;
        return h_flex().id(`doc-look-${field}-${choice}`).h(24).px(8).flex_none().items_center().rounded(RADIUS.control).cursor_pointer()
          .text_color(on ? t.foreground : t.muted).when(on, (el) => el.bg(t.selected).font_semibold())
          .hover(lift(t)).active(sink).on_click((_e, cx) => { set({ ...look, [field]: choice }); cx.notify(); }).child(choice);
      }));
  }

  lookItems(t) {
    const look = this.look();
    const set = (next) => this.setLook(next);
    const page = (name) => () => { this.lookPage = name; };
    if (this.lookPage === "customize") {
      return [
        this.menuItem(t, "doc-look-back", "‹  Customize", page("main")),
        this.menuRule(t, "doc-look-rule-back"),
        ...OPTIONS.map((option) => this.choiceRow(t, look, set, option)),
        this.menuRule(t, "doc-look-rule-reset"),
        this.menuItem(t, "doc-look-reset", "Reset to Standard", () => set({ ...look, ...STYLES.Standard })),
      ];
    }
    if (this.lookPage === "words") {
      return [
        this.menuItem(t, "doc-look-back", "‹  Word colors", page("main")),
        this.menuRule(t, "doc-look-rule-back"),
        this.checkItem(t, "doc-look-words", "Color words", look.words, () => set({ ...look, words: !look.words })),
        ...wordColors(t).map(([kind, name, color]) => this.checkItem(t, `doc-look-${kind}`, name, look.kinds.includes(kind),
          () => set(toggleKind(look, kind)), { swatch: color, dim: !look.words })),
        this.menuRule(t, "doc-look-rule-verbs"),
        this.checkItem(t, "doc-look-contractions", "Color I'm, it's, they're", look.contractions,
          () => set({ ...look, contractions: !look.contractions }), { dim: !look.words || !look.kinds.includes("verb") }),
        this.checkItem(t, "doc-look-weak-verbs", "Dim weak 'be' verbs", look.weakVerbs,
          () => set({ ...look, weakVerbs: !look.weakVerbs }), { dim: !look.words || !look.kinds.includes("verb") }),
      ];
    }
    return [
      this.sizeRow(t, look, set),
      this.styleTiles(t, look, set),
      this.checkItem(t, "doc-look-customize", "Customize", false, page("customize"), { mark: styleOf(look) ? "›" : "Changed ›" }),
      this.checkItem(t, "doc-look-chat", "Use in chat too", look.chat, () => set({ ...look, chat: !look.chat })),
      this.menuRule(t, "doc-look-rule"),
      this.checkItem(t, "doc-look-word-page", "Word colors", look.words, page("words"), { mark: look.words ? "On ›" : "Off ›" }),
      this.checkItem(t, "doc-look-stock", "Underline stock phrases", look.stock, () => set({ ...look, stock: !look.stock })),
      this.checkItem(t, "doc-look-code", "Code colors", look.code, () => set({ ...look, code: !look.code })),
    ];
  }

  // Read's text is on screen: the Aa menu has something to change.
  readable() {
    const mode = this.shownMode();
    return mode === "Split" || (mode === "Read" && !this.listsChanges());
  }

  // The Aa menu in the second row; narrow has its rows under ⋯.
  lookMenu(t) {
    return Popover.new("doc-look-pop").anchor("top_right").open(this.lookOpen)
      .on_open_change((open, cx) => { this.lookOpen = open; this.lookPage = "main"; cx.notify(); })
      .trigger(toolButton(t, "doc-look", this.lookOpen).tooltip("Text size and style").child("Aa"))
      .content(this.menuBox(t, "doc-look-items", LOOK_W).children(this.lookItems(t)));
  }

  levelTip(i) { return `${SAYS[i][0].toUpperCase()}${SAYS[i].slice(1)} (key ${i + 1})`; }

  // The levels, Claude's picks and how much is left out, so a short page is never taken for the whole one.
  zoomBar(t) {
    const narrow = this.layout === "narrow";
    const levels = segments(t, "doc-levels", LEVELS.map((label, i) => ({ id: `doc-level-${label}`, label, on: this.level === i + 1, tip: this.levelTip(i), press: (cx) => { this.zoom(i + 1, cx); this.handle?.focus(); } })));
    if (!this.folded) return [levels];
    const { shown, total } = this.folded, picks = Boolean(this.using), asking = this.picksFor.of(this.docKey());
    const short = narrow || !this.splitRoom; // under 720 px or so the star stands alone
    const model = MODELS.find(([id]) => id === this.model());
    const star = svg("mods/astrolabe-doc/picks.svg").size(12).flex_none().text_color(tint(t));
    // Off means the first sentence of each paragraph.
    const claude = asking.busy() ? asking.button(t, { small: true })
      : toolButton(t, "doc-picks-claude", picks).tooltip(picks ? `${MODELS.find(([id]) => id === this.using.by)?.[1] ?? "Claude"} picked these sentences. Press for the first ones instead` : `Claude picks the sentences. Sends this doc to ${model[1]}, unless its picks are saved`)
        .on_click((_e, cx) => this.choose(!picks, cx)).child(star).when(!short, (el) => el.child("Claude's picks"));
    // A model picked here is used from the next ask on; the picks shown stay until Pick again.
    const menu = Popover.new("doc-picks-pop").anchor("top_left").open(this.modelOpen)
      .on_open_change((open, cx) => { this.modelOpen = open; cx.notify(); })
      .trigger(spot(div().id("doc-picks-model"), 24).ml(-8).tooltip(`${model[1]} reads the doc when you ask. Press to change it`).hover(lift(t)).active(sink).child(icon(t, "down", 12)))
      .content(this.menuBox(t, "doc-picks-models", 230).children([
        ...MODELS.map(([id, name, says]) => this.checkItem(t, `doc-picks-model-${id}`, name, id === model[0], () => setShared(MODEL_KEY, id), { mark: id === model[0] ? `${says} ✓` : says })),
        ...(picks && !asking.busy() ? [this.menuRule(t, "doc-picks-rule"), this.checkItem(t, "doc-picks-again-item", "Pick again", false, (cx) => { this.modelOpen = false; this.choose(true, cx, true); })] : [])]));
    return [levels, claude, menu,
      ...(picks && !asking.busy() && this.uncovered ? [toolButton(t, "doc-picks-again", false).tooltip("The doc changed since Claude read it").on_click((_e, cx) => this.choose(true, cx, true)).child("Pick again")] : []),
      div().id("doc-fold").flex_shrink(1).min_w(0).truncate().font_normal().text_color(t.dim).tooltip(`${shown} of ${total} words · ${readingTime(shown)}`).child(this.layout === "wide" ? `${shown} of ${total} words · ${readingTime(shown)}` : `${shown} of ${total}`)];
  }

  // The second row: the outline and how much of the doc Read shows on the left; the view, its look and
  // the rest on the right.
  tools(t, changes) {
    const narrow = this.layout === "narrow", modes = this.modes();
    const railOn = this.layout === "wide" ? this.railOpen : this.railOver;
    return toolRow(t, "doc-bar")
      .child(narrow ? this.outlineMenu(t) : this.railIcon(t, railOn).tooltip("Outline").on_click((_e, cx) => this.toggleRail(cx)))
      .children(this.folds() && !changes ? this.zoomBar(t) : [])
      .child(div().flex_1())
      .when(modes.length > 1 && !narrow, (el) => el.child(segments(t, "doc-modes", modes.map((m) => ({ id: `doc-mode-${m}`, label: m, on: m === this.viewName(),
        off: m === "Split" && !this.splitRoom ? "Split needs a wider pane" : null, press: (cx) => this.setMode(m, cx) })))))
      .when(this.readable() && !narrow, (el) => el.child(this.lookMenu(t)))
      .child(this.moreMenu(t));
  }

  // A tab's right-click menu.
  tabMenu(t, file, i, journal) {
    const item = (id, text, act) => div().id(`doc-tab-menu-${i}-${id}`).h(26).px(10).flex().items_center().rounded(RADIUS.control).cursor_pointer()
      .text_color(t.foreground).hover(lift(t)).active(sink).on_click((_e, cx) => { this.menuTab = null; act(cx); cx.notify(); }).child(text);
    return v_flex().id(`doc-tab-menu-${i}`).w(170).mt(4).p(4).gap(1).text_size(TEXT.meta).bg(t.popover).border_1().border_color(t.border).rounded(RADIUS.card).shadow_md()
      .child(item("beside", "Open beside", () => this.openBeside(file)))
      .child(item("path", "Copy path", (cx) => cx.write_to_clipboard(file)))
      .when(!journal, (el) => el.child(item("close", "Close", (cx) => this.closeTab(i, cx))));
  }

  // Where the doc sits and who it reports to: the rail's top line, or the row's when the rail is shut.
  where() {
    const agent = agentOf(agents(), this.agent);
    return [this.vault ? `Vault: ${this.vault}` : null, agent ? `linked from ${agent.name}` : null].filter(Boolean).join(" · ");
  }

  // Scrolls the tab row to the shown tab when that tab, its place or the row's width changed. The
  // person's own scroll stays put otherwise.
  revealTab() {
    const at = this.picking ? "picking" : this.active < 0 ? null : `${this.active}:${this.tabs.length}:${this.tabs[this.active]}`;
    if (at === this.tabInView) return;
    this.tabInView = at;
    if (at !== null) this.tabScroll.scroll_to_item(this.picking ? this.tabs.length : this.active);
  }

  // The rail button's look; narrow wraps it in the outline menu instead of a click.
  railIcon(t, on) {
    return h_flex().id("doc-rail").size(24).flex_none().items_center().justify_center().rounded(RADIUS.control).cursor_pointer()
      .when(on, (el) => el.bg(t.selected)).hover(lift(t)).active(sink)
      .child(svg("mods/astrolabe-doc/rail.svg").size(14).text_color(on ? t.foreground : t.dim));
  }

  // The first row: the open docs, then where this one sits when the rail doesn't say it.
  header(t) {
    if (this.layout === "narrow") return headRow(t, "doc-head").child(this.tabSwitcher(t));
    const where = this.layout === "wide" ? this.where() : "", asks = this.picking || !this.file;
    const add = spot(div().id("doc-tab-add"), 24).mt(6).hover(lift(t)).active(sink) // level with the tabs' names, which stand on the row's lower edge
      .tooltip("Open another doc").on_click((_e, cx) => this.addTab(cx)).child(icon(t, "plus"));
    this.revealTab();
    return headRow(t, "doc-head")
      .child(h_flex().id("doc-tabs").h_full().flex_shrink(1).min_w(0).gap(2).items_end().overflow_x_scroll().track_scroll(this.tabScroll)
        .on_size_change((_size, cx) => { this.tabInView = null; cx.notify(); })
        .children([...this.tabs.map((f, i) => this.tab(t, f, i)), ...(asks ? [this.pickTab(t)] : [])]))
      .when(!asks, (el) => el.child(add))
      .child(div().flex_1())
      .when(!this.railOpen && Boolean(where) && !this.picking, (el) => el.child(div().id("doc-where").min_w(0).flex_shrink(1).truncate().font_normal().text_color(t.dim).child(where)))
      .when(this.dirty, (el) => el.child(div().flex_none().font_normal().text_color(t.dim).child("Unsaved")));
  }

  outlineMenu(t) {
    return Popover.new("doc-outline-pop").anchor("top_left").open(this.outlineOpen)
      .on_open_change((open, cx) => { this.outlineOpen = open; cx.notify(); })
      .trigger(this.railIcon(t, this.outlineOpen).tooltip("Outline"))
      // The rows scroll inside the box: a box that scrolls itself loses its bottom edge to its top margin.
      .content(this.menuBox(t, "doc-outline-box", 240).p(0).child(v_flex().id("doc-outline").max_h(420).p(12).gap(8).overflow_y_scrollbar().children(this.navRows(t))));
  }

  // The shown tab's name (or "Docs"), with the open tabs and "Open another doc" in its menu.
  tabSwitcher(t) {
    const file = this.picking ? null : this.tabs[this.active];
    const journal = Boolean(file) && file === this.journal;
    const name = !file ? "Open a doc" : journal ? "Journal" : file.split("/").pop();
    const close = () => { this.tabsOpen = false; };
    const row = (f, i) => h_flex().id(`doc-tab-${i}`).h(26).pl(10).pr(4).gap(8).items_center().rounded(RADIUS.control)
      .text_color(i === this.active && !this.picking ? t.foreground : t.muted).when(i === this.active && !this.picking, (el) => el.bg(t.selected))
      .when(!(i === this.active && !this.picking), (el) => el.hover(lift(t)).active(sink))
      .child(div().id(`doc-tab-open-${i}`).flex_1().min_w(0).truncate().cursor_pointer().tooltip(shown(f, this.root))
        .on_click((_e, cx) => { close(); this.open(f, cx, "new"); }).child(f === this.journal ? "Journal" : f.split("/").pop()))
      .when(this.others.has(f), (el) => el.child(this.others.dot(t, `doc-tab-dot-${i}`)))
      .when(f !== this.journal, (el) => el.child(spot(div().id(`doc-tab-close-${i}`)).hover(lift(t)).active(sink).on_click((_e, cx) => { close(); this.closeTab(i, cx); }).child(icon(t, "close", 12))));
    const trigger = h_flex().id("doc-tab-switch").h(26).min_w(0).flex_shrink(1).px(10).gap(6).items_center().rounded(RADIUS.control).cursor_pointer()
      .bg(t.selected).text_color(t.foreground).hover(lift(t)).active(sink)
      .when(journal, (el) => el.child(svg("mods/astrolabe-doc/journal.svg").size(12).flex_none().text_color(t.dim)))
      .child(div().min_w(0).truncate().child(name))
      .when(this.dirty, (el) => el.child(div().id("doc-unsaved-dot").size(6).flex_none().rounded(RADIUS.pill).bg(t.accent).tooltip("Unsaved")))
      .when(this.others.any(), (el) => el.child(this.others.dot(t, "doc-tabs-dot", "Another open doc changed since you last read it")))
      .child(icon(t, "down", 12));
    return this.shrinking("doc-tab-switch-slot", Popover.new("doc-tab-switch-pop").anchor("top_left").open(this.tabsOpen)
      .on_open_change((open, cx) => { this.tabsOpen = open; cx.notify(); })
      .trigger(trigger)
      .content(this.menuBox(t, "doc-tab-list", 240)
        .children(this.tabs.map(row))
        .when(this.tabs.length > 0, (el) => el.child(this.menuRule(t, "doc-tab-rule")))
        .child(this.menuItem(t, "doc-tab-add", "Open another doc", (cx) => { close(); this.addTab(cx); }))));
  }

  // ⋯: what else this doc can do; narrow has the views and the text's look here too.
  moreMenu(t) {
    const close = () => { this.moreOpen = false; };
    const file = this.file, narrow = this.layout === "narrow";
    return Popover.new("doc-more-pop").anchor("top_right").open(this.moreOpen)
      .on_open_change((open, cx) => { this.moreOpen = open; this.lookPage = "main"; cx.notify(); })
      .trigger(toolButton(t, "doc-more", this.moreOpen).tooltip("More").child(icon(t, "more", 16)))
      .content(this.menuBox(t, "doc-more-items", LOOK_W)
        .when(narrow && this.modes().length > 1, (el) => el.children(this.modeItems(t, close, "more-mode")).child(this.menuRule(t, "doc-more-rule-0")))
        .when(narrow && this.readable(), (el) => el.children(this.lookItems(t)).child(this.menuRule(t, "doc-more-rule-look")))
        .children(this.copyItems(t, close))
        .child(this.menuRule(t, "doc-more-rule-1"))
        .child(this.menuItem(t, "doc-more-beside", "Open beside", () => { close(); this.openBeside(file); }))
        .child(this.menuItem(t, "doc-more-path", "Copy path", (cx) => { close(); cx.write_to_clipboard(file); })));
  }

  // The rail's rows: where the doc sits, its outline, and the notes that link here. The docked
  // rail (wide), the rail over the text (medium) and the outline menu (narrow) all draw these.
  navRows(t) {
    const where = this.where();
    const book = this.epubMeta;
    if (book) {
      return [
        ...(where ? [div().id("doc-where").text_color(t.dim).child(where), div().h(4)] : []),
        div().id("doc-epub-title").font_semibold().text_color(t.foreground).child(clean(book.title)),
        ...(book.creator ? [div().id("doc-epub-author").text_color(t.dim).child(clean(book.creator))] : []),
        div().mt(8).text_color(t.dim).child("Chapters"),
        ...book.chapters.map((c, i) => {
          const active = i === this.epubIndex;
          return div().id(`doc-epub-ch-${i}`).px(6).py(2).rounded(RADIUS.control).truncate()
            .when(active, (el) => el.bg(t.selected).font_semibold().text_color(t.foreground))
            .when(!active, (el) => el.cursor_pointer().text_color(t.muted).hover(lift(t)).active(sink).on_click((_e, cx) => this.loadEpubChapter(i, cx)))
            .child(clean(c.title));
        }),
        div().mt(12).text_color(t.dim).child("Outline"),
        ...this.outlineRows(t),
      ];
    }
    return [
      ...(where ? [div().id("doc-where").text_color(t.dim).child(where), div().h(4)] : []),
      div().text_color(t.dim).child("Outline"),
      ...this.outlineRows(t),
      ...(this.linksIn.length > 0 ? [div().mt(12).text_color(t.dim).child("Links in"),
        ...this.linksIn.map((f, i) => this.link(t, `doc-in-${i}`, f.split("/").pop().replace(/\.(md|markdown)$/i, ""), (cx) => this.open(f, cx, "new")).truncate())] : []),
    ];
  }

  epubBar(t) {
    const meta = this.epubMeta, ch = this.epubChapter;
    if (!meta || !ch) return div();
    const total = meta.chapters.length;
    const prevOk = ch.index > 0 && !this.epubLoading;
    const nextOk = ch.index < total - 1 && !this.epubLoading;
    const step = (id, label, enabled, delta) => div().id(id).flex_none().px(8).py(3).rounded(RADIUS.control)
      .when(!enabled, (el) => el.text_color(t.dim).opacity(STATE.disabled))
      .when(enabled, (el) => el.cursor_pointer().text_color(t.foreground).hover(lift(t)).active(sink).on_click((_e, cx) => this.stepEpubChapter(delta, cx)))
      .child(label);
    return h_flex().id("doc-epub-bar").flex_none().h(34).px(16).gap(10).items_center().border_b(1).border_color(t.border).text_size(TEXT.meta)
      .child(step("doc-epub-prev", "‹ Prev", prevOk, -1))
      .child(div().flex_1().min_w(0).truncate().text_color(t.foreground).child(`Chapter ${ch.index + 1} / ${total}: ${clean(ch.title)}`))
      .child(step("doc-epub-next", "Next ›", nextOk, 1));
  }

  pdfBanner(t) {
    const label = this.pdfDispatched && !this.pdfOpened
      ? "Open request sent to the Browser pane (unconfirmed); viewing extracted text below."
      : "Extracted PDF text (read-only)";
    return h_flex().id("doc-pdf-bar").flex_none().h(34).px(16).gap(10).items_center().border_b(1).border_color(t.border).text_size(TEXT.meta)
      .child(div().flex_1().min_w(0).truncate().text_color(t.dim).child(label))
      .when(!this.on && Boolean(this.pdfUrl), (el) => el.child(this.link(t, "doc-pdf-open-bar", "Reopen in Browser", (cx) => this.reopenPdfInBrowser(cx))));
  }

  pdfPanel(t) {
    const name = clean((this.file ?? "").split("/").pop());
    const desc = this.on
      ? "Remote PDF — local Browser handoff is unavailable over SSH."
      : this.pdfOpened
        ? "Opened in the Browser pane using PDFKit."
        : this.pdfDispatched
          ? "Sent to the Browser pane. If it does not open there, local PDF support may be unavailable — extract text below."
          : "Open this PDF in the Browser pane (requires local PDF support in the Browser pane), or extract its text here.";
    return v_flex().id("doc-pdf-panel").flex_1().min_h(0).items_center().justify_center().p(32).gap(12).text_size(TEXT.body)
      .child(div().font_semibold().text_color(t.foreground).child(name))
      .child(div().text_size(TEXT.meta).text_color(t.dim).child(desc))
      .when(Boolean(this.pdfNote), (el) => el.child(div().id("doc-pdf-note").text_size(TEXT.meta).text_color(t.blocked).child(this.pdfNote)))
      .child(h_flex().gap(10).pt(4)
        .when(!this.on && Boolean(this.pdfUrl), (el) => el.child(this.button(t, "doc-pdf-open", "Reopen in Browser", true, true, (cx) => this.reopenPdfInBrowser(cx))))
        .child(this.pdfText.button(t, { primary: Boolean(this.on), press: (cx) => this.extractPdfText(cx) })))
      .when(this.pdfText.line(t) !== null, (el) => el.child(this.pdfText.line(t)));
  }

  nav(t) {
    return v_flex().id("doc-outline").w(190).flex_none().h_full().border_r(1).border_color(t.border).p(14).gap(8).text_size(TEXT.meta).overflow_y_scrollbar()
      .bg(t.background).children(this.navRows(t));
  }

  // The highlight stays until another is picked, it is sent or its ✕ is pressed (see also `draws`): any press outside the text, the
  // comment box and Copy included, ends the text's own selection. One with no range can't be drawn or
  // followed (the text was being replaced), so it ends then. A review holds its words itself.
  selected(s, cx) {
    const held = this.review?.holds(this.file);
    if (s?.text && this.folded) { const text = withoutFolds(s.text).replaceAll("\u2060", "").trim(); s = text ? { ...s, text } : null; } // a cut's link is not the doc's
    if (s?.text) this.selection = s; else if (held || !this.selection?.range) this.selection = null;
    if (held) this.review.selected(s); else this.draft?.selected(this.selection);
    cx.notify();
  }

  // The comment box's label, with the highlighted words it will quote and a ✕ to let them go.
  footLabel(t, label) {
    const text = this.selection ? this.selection.text.replace(/\s+/g, " ") : "";
    const line = div().id("doc-comment-on").min_w(0).text_size(TEXT.meta).text_color(t.dim).truncate();
    if (!text) return line.child(label);
    return h_flex().gap(4).items_center().child(line.child(`${label} · on “${cut(text, 60)}${cut(text, 60) === text ? "" : "…"}”`))
      .child(spot(div().id("doc-comment-off")).tooltip("Clear the highlight")
        .hover(lift(t)).active(sink).on_click((_e, cx) => { this.selection = null; cx.notify(); }).child(icon(t, "close", 12)));
  }

  // The markdown source, at the size the doc is read at.
  source() { return Editor.new(this.editor).size_full().text_size(this.look().size); }

  reader(t) {
    let view = TextView.markdown("doc-text", this.view).scrollable(true).selectable(true).size_full()
      .on_link_click((url, cx) => this.followLink(url, cx))
      .on_selection_change((s, cx) => this.selected(s, cx))
      .on_scroll_change((at) => { this.top = at; });
    const look = this.look();
    // Fenced code keeps the theme's size, whatever the app's zoom, unless told; the rest follows the box around the view.
    // FORK(page-track): the track draws titles and sections itself, so Small and Big headings scale its own sizes.
    const track = this.track(t);
    for (const [part, property, value] of textParts(look, t)) {
      if (!(track && property === "size" && (part === "heading1" || part === "heading2"))) view = view.text_part(part, property, value);
    }
    const { family, line } = textBox(look, settings().font_family);
    if (look.code) for (const [name, color] of codeColors(t)) view = view.code_color(name, color);
    for (const [kind, color] of activeWordColors(t, look)) view = view.word_color(kind, color);
    // For reading closely: a shorter level is for a quick look, so it goes without.
    if ((this.draft ? this.draft.shows("phrases") : look.stock) && !this.folded) view = view.mark_phrases(STOCK_PHRASES, t.ansi1);
    if (this.untrusted) view = view.raw_html(false);
    if (isEpub(this.file) || isPdf(this.file)) view = view.raw_html(false);
    if (this.selection?.range) view = view.highlight_range(this.selection.range.start, this.selection.range.end, t.accent + "40");
    if (this.review?.holds(this.file)) view = this.review.mark(view, t); else if (this.marks) view = this.marks.mark(view, t);
    if (this.draft) view = this.draft.mark(view, t);
    if (track) view = view.page_track(track.line, track.ring, track.ground, HEADLINE.face, t.working, look.size * (HEADS[look.head] ?? 1));
    view = this.find.mark(view, t, `${this.on ?? ""} ${this.file}`);
    if (this.jump) view = view.scroll_to_offset(this.jump.offset, this.jump.align, this.jump.request);
    const props = this.props ?? [];
    const column = v_flex().id("doc-read").flex_1().min_w(0).min_h(0).gap(12)
      .when(Boolean(this.handle), (el) => el.track_focus(this.handle))
      .on_key_down((e, cx) => this.key(e, cx)).on_pinch((e, cx) => this.pinch(e, cx))
      .when(this.layout === "narrow", (el) => el.p(16)).when(this.layout === "medium", (el) => el.p(24)).when(this.layout === "wide", (el) => el.px(32).py(24))
      .when(Boolean(track), (el) => el.pl(4)) // the gutter is the margin
      .when(props.length > 0, (el) => el.child(h_flex().id("doc-props").flex_none().when(Boolean(track), (el) => el.pl(TRACK)).flex_wrap().gap(6).text_size(TEXT.meta)
        .children(props.map((p, i) => h_flex().id(`doc-prop-${i}`).gap(4).px(9).py(2).rounded(RADIUS.pill).bg(t.surface)
          .child(div().text_color(t.dim).child(p.key)).child(div().text_color(t.foreground).font_medium().child(p.value))))))
      .child(div().id("doc-body").flex_1().min_h(0).text_size(look.size)
        .when(Boolean(family), (el) => el.font_family(family)).when(Boolean(line), (el) => el.line_height(`${line * 100}%`)).child(view));
    return this.capped(column);
  }

  // FORK(page-track): the line down the left of the text, in the hue of the project the doc's
  // agent works in (or the one on screen), or null when the theme doesn't name the look.
  track(t) {
    if (!look(t)) return null;
    const space = agents().find((a) => a.address === this.agent)?.space ?? (spaces() ?? []).find((s) => s?.active)?.id;
    return { line: spaceHue(t, space, shared("space.colors")) ?? t.dim, ring: t.foreground, ground: t.chrome };
  }

  // Wide: the column stops at the look's width and sits centered. Narrower layouts use the whole width.
  // `less` is the padding the text has and `el` doesn't.
  within(el, less = 0) {
    const max = columnWidth(this.look());
    return max === null ? el : el.max_w(max - less);
  }

  capped(el) {
    if (this.layout !== "wide") return el;
    return h_flex().flex_1().min_w(0).min_h(0).justify_center().child(this.within(el.h_full()));
  }

  foot(t) {
    if (this.review?.holds(this.file)) {
      const foot = this.review.foot(t);
      if (!foot || this.layout !== "wide") return foot ?? div();
      return h_flex().flex_none().justify_center().child(this.within(foot.flex_1(), 64));
    }
    if (this.draft) {
      const foot = this.draft.foot(t);
      return this.layout === "wide" ? h_flex().flex_none().justify_center().child(this.within(foot.flex_1(), 64)) : foot;
    }
    const agent = agentOf(agents(), this.agent);
    const refusal = sendRefusal(agent);
    const plan = isPlan(this.file, this.text);
    const label = !agent ? "No agent tied to this doc" : refusal ?? `Comment to ${agent.name}`;
    // With the look the box names the agent itself; elsewhere it keeps its own words.
    const hint = agent && (look(t) || this.layout === "narrow" && refusal) ? label : COMMENT_HINT;
    if (this.hint !== hint) { this.hint = hint; this.comment.set_placeholder(hint); }
    if (this.layout === "narrow") return this.narrowFoot(t, agent, refusal, plan, label);
    if (look(t)) return this.oneRowFoot(t, agent, refusal, plan, label);
    const foot = h_flex().id("doc-foot").flex_none().gap(10).items_end().pt(12).mx(32).mb(16).border_t(1).border_color(t.border)
      .child(v_flex().flex_1().min_w(0).gap(4)
        .child(this.footLabel(t, label))
        .child(h_flex().h(36).px(10).items_center().rounded(RADIUS.card).border_1().border_color(t.input).bg(t.surface)
          .child(Input.new(this.comment).flex_1().text_size(TEXT.body).text_color(t.foreground))))
      .when(plan && Boolean(agent), (el) => el.child(this.approveButton(t, refusal)))
      .child(this.sendButton(t, agent, refusal));
    return this.layout === "wide" ? h_flex().flex_none().justify_center().child(this.within(foot.flex_1(), 64)) : foot;
  }

  // FORK(page-track): on a theme with the look, the box and its buttons are one filled row with
  // no border, and the label shows only when it quotes a highlight: the box names the agent itself.
  oneRowFoot(t, agent, refusal, plan, label) {
    const foot = v_flex().id("doc-foot").flex_none().gap(8).mx(12).mt(8).mb(12)
      .when(Boolean(this.selection) || !agent, (el) => el.child(div().px(16).child(this.footLabel(t, label))))
      .child(h_flex().h(48).pl(16).pr(8).gap(8).items_center().rounded(RADIUS.card).bg(t.chrome).tooltip(label)
        .child(Input.new(this.comment).flex_1().text_size(TEXT.body).text_color(t.foreground))
        .when(plan && Boolean(agent), (el) => el.child(this.approveButton(t, refusal)))
        .child(this.sendButton(t, agent, refusal, { primary: false })));
    return this.layout === "wide" ? h_flex().flex_none().justify_center().child(this.within(foot.flex_1())) : foot;
  }

  // Narrow: one row (the box and a ↑ send), the label only when it quotes a highlight, and
  // Approve plan on a line of its own, since the row can't hold it.
  narrowFoot(t, agent, refusal, plan, label) {
    return v_flex().id("doc-foot").flex_none().gap(8).pt(12).px(12).pb(12).border_t(1).border_color(t.border)
      .when(Boolean(this.selection), (el) => el.child(this.footLabel(t, label)))
      .child(h_flex().gap(8).items_center()
        .child(h_flex().flex_1().min_w(0).h(36).px(10).items_center().rounded(RADIUS.card).border_1().border_color(t.input).bg(t.surface)
          .tooltip(label).child(Input.new(this.comment).flex_1().text_size(TEXT.body).text_color(t.foreground)))
        .child(this.sendButton(t, agent, refusal, { label: "↑" })))
      .when(plan && Boolean(agent), (el) => el.child(this.approveButton(t, refusal).justify_center()));
  }

  render(cx) {
    const t = theme();
    // The view forgets which jumps it made once it isn't drawn, so an old one would run again.
    if (!this.drawsText()) this.jump = null;
    const root = v_flex().id("astrolabe-doc").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
      .on_size_change(({ width }, cx) => this.resized(width / (settings().zoom || 1), cx))
      .child(this.header(t));
    const failed = () => quiet(div, t, { id: "doc-error", error: true, title: "This doc didn't open", hint: this.error, action: this.file ? { label: "Try again", onClick: (cx) => this.reload(cx) } : undefined });
    if (!this.file) return root.child(this.error ? failed() : this.picker.draw(t));
    if (this.picking) return root.child(this.picker.draw(t));
    if (this.pdfMode && this.text === null) return root.child(this.error ? failed() : this.pdfPanel(t));
    if (this.text === null) return root.child(this.error ? failed() : waiting(t, "doc-loading", "Reading the file", this.reading ?? Date.now()));
    const mode = this.shownMode();
    const editing = mode !== "Read" && this.editor;
    const changes = (this.review?.holds(this.file) ? this.review : this.marks)?.changes(t);
    const body = mode === "Edit" && editing
      ? div().id("doc-edit").flex_1().min_w(0).min_h(0).child(this.source())
      : mode === "Split" && editing
        ? h_flex().flex_1().min_w(0).min_h(0)
          .child(div().id("doc-edit").flex_1().min_w(0).h_full().border_r(1).border_color(t.border).child(this.source()))
          // A row centers its children: without its own full height the drawing side is 0 px tall.
          .child(this.reader(t).h_full())
        : changes ? this.capped(changes) : this.reader(t);
    const says = this.review?.holds(this.file) ? null : this.sendLine(t)
      // Claude's picks speak under the second row; with the levels off screen, here.
      ?? (this.folded && mode !== "Edit" && !changes ? null : this.picksFor.of(this.docKey()).line(t));
    const strip = (this.review?.holds(this.file) ? this.review : this.marks)?.strip(t);
    // What Claude's picks are doing, or why they didn't come.
    const asked = this.folds() && !changes && this.folded ? this.picksFor.of(this.docKey()).line(t) : null;
    return root
      .child(this.tools(t, changes))
      .when(asked !== null, (el) => el.child(div().id("doc-picks-says").flex_none().px(16).py(8).border_b(1).border_color(t.border).child(asked)))
      .when(Boolean(strip), (el) => el.child(strip))
      .when(Boolean(this.draft), (el) => el.child(this.draft.strip(t)))
      .when(Boolean(this.status), (el) => el.child(h_flex().id("doc-status").flex_none().px(16).py(6).gap(8).items_center().text_size(TEXT.meta)
        .text_color(this.status.level === "error" ? t.blocked : t.dim).child(div().min_w(0).child(this.status.text))
        .when(Boolean(this.status.again), (el) => el.child(plain(t, "doc-status-again", this.status.label ?? "Try again", (_e, cx) => { const { again } = this.status; this.status = null; again(cx); })))))
      .when(Boolean(this.epubMeta && this.epubChapter), (el) => el.child(this.epubBar(t)))
      .when(this.pdfMode && this.text !== null, (el) => el.child(this.pdfBanner(t)))
      .child(h_flex().flex_1().min_h(0).relative()
        .when(this.layout === "wide" && this.railOpen, (el) => el.child(this.nav(t)))
        .child(v_flex().flex_1().min_w(0).h_full()
          .when(this.layout === "medium" && this.railOver, (el) => el.on_mouse_down("left", (_e, cx) => { this.railOver = false; cx.notify(); }))
          .child(this.find.area(v_flex().flex_1().min_w(0).min_h(0).child(body), t, cx)).when(says !== null, (el) => el.child(div().id("doc-send-says").flex_none().px(16).py(8).border_t(1).border_color(t.border).child(says))).child(this.foot(t)))
        // Medium: the rail opens over the text, so the text keeps its width. Opening a linked note,
        // a press on the text or the rail button closes it.
        .when(this.layout === "medium" && this.railOver, (el) => el.child(this.nav(t).absolute().top(0).left(0).bottom(0).shadow_md()
          // A press inside the rail stays there, so it doesn't close the rail through the text below.
          .on_mouse_down("left", (_e, cx) => cx.stop_propagation()))));
  }
}
