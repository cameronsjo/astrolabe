// FORK(astrolabe-doc): the Doc pane (CAM-2389, screen 7). A markdown file beside the agent that
// wrote it: an outline and the notes that link here on the left, the doc in Read, Edit or Split
// view, and a comment box that sends a highlighted passage and a note back to that agent.
//
// Open it with `pane.split {direction, pane, mod: "astrolabe-doc", props: {file?, agent?, folder?, on?}}`:
// `file` absolute, `agent` the terminal it reports to, `folder` where to look for docs when no
// file is given, `on` the machine. The tab row's Doc toggle and a click on a markdown path in a
// terminal (link.js) open it.
import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex, Editor, EditorState, TextView, InputState, Input, Popover } from "gpui-base";
import { props, home, mermaidSvg, readTextFile, writeTextFile, watchFolder, exec, hc, agents, terminals, theme, settings, checking, run } from "herdr";
import {
  outline, withWikilinks, linkTarget, noteFile, vaultRoot, upFrom, shown, tilde, inside, isPlan, agentOf,
  sendRefusal, sameAgent, commentMessage, approveMessage, recentDocs, placeTab, dropTab, journalsOf, withJournal, forReading,
  mermaidBlocks, withDiagrams, withoutDiagrams, svgDataUrl, diagramColors, MAX_DIAGRAMS, widthLayout, splitFits,
} from "./doc.js";
import { toHtml } from "./html.js";
import { TEXT, RADIUS, lift, liftText, brighten, sink, dim, dimMore, STATE, quiet } from "./tokens.js";

const LIMIT = 400000;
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
const MODES = ["Read", "Edit", "Split"];
// On a wide pane the text column stops near 72 characters a line; the rest is margin.
const READ_MAX = 680;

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
    this.untrusted = p.untrusted === true;
    this.mode = "Read";
    this.text = null; this.error = null; this.reads = 0;
    this.selection = null; this.status = null; this.sending = false;
    this.root = null; this.vault = null; this.linksIn = []; this.recent = null;
    this.editor = null; this.saved = null; this.dirty = false; this.previewGen = 0; this.watching = false;
    // The docs open in this pane, one tab each; `active` is the shown one (-1: none).
    this.tabs = []; this.active = -1; this.picking = false; this.pickFolder = null; this.pickNote = null;
    this.journal = null; // the agent's session journal, once found: the first tab, never closed
    this.remoteHome = undefined; // the home folder on `on`, asked once: undefined, then a path or null
    this.menuTab = null; // the tab whose right-click menu is open
    this.copyOpen = false; // the Copy menu
    // Mermaid drawings by colors + source (newest last, at most MAX_DIAGRAMS), and by image URL.
    this.diagrams = new Map(); this.diagramSources = new Map(); this.drawingDiagrams = false; this.typedAt = 0;
    this.userPicked = false; // the + list was opened: a journal found later doesn't take the view
    // The left column (outline, links in) folds away; each pane remembers its own choice.
    this.railOpen = localStorage.getItem("rail") !== "closed";
    // The layout by the pane's width (resized): narrow and medium never dock the rail, so the choice
    // above is the wide layout's and survives a trip through narrow. Until the first size, wide.
    this.width = null; this.layout = "wide"; this.splitRoom = true; this.folding = false; this.foldRefused = false;
    this.railOver = false; // medium: the rail open over the text
    this.outlineOpen = false; this.tabsOpen = false; this.modeOpen = false; this.moreOpen = false; // narrow's menus
    this.comment = InputState.new({ placeholder: "Comment to the agent" });
    this.comment.on("submit", (_e, cx) => this.send(cx));
    const file = typeof p.file === "string" ? p.file : "";
    const start = file === "~" || file.startsWith("~/") ? (this.on ? "" : home() + file.slice(1)) : file;
    if (start && ABSOLUTE.test(start)) this.open(start, cx);
    else if (file) this.error = `Give an absolute path, not "${file}"`;
    else this.pick(cx);
    if (checking()) return;
    this.findJournal(cx);
    // The poll also catches a save made before the folder watch started, and a journal started later.
    // While a local folder watch is active, only run the fallback file read every 6th tick (60 s).
    this.pollTicks = 0;
    cx.timer.every(this.on ? 5000 : 10000, (cx) => {
      this.pollTicks = (this.pollTicks + 1) % 6;
      if (this.file && (this.on || !this.watching || this.pollTicks === 0)) this.load(cx);
      this.findJournal(cx);
    });
  }

  // Shows another doc in this pane once an unsaved edit is saved; a failed save stays put and
  // says so. `where` is "here" (the shown tab now holds it) or "new" (a tab of its own, or the
  // tab that already holds it). A tab that already shows the file just comes forward.
  open(file, cx, where = "here") {
    if (typeof file !== "string" || !ABSOLUTE.test(file)) return;
    this.picking = false; this.railOver = false; this.outlineOpen = false; this.tabsOpen = false;
    if (file === this.file) { cx.notify(); return; }
    this.afterSave(cx, () => this.show(file, cx, where));
  }

  // Runs `next` now, or once an unsaved edit is saved; a failed save (or newer typing during
  // the write) stays put.
  afterSave(cx, next) {
    if (this.dirty || this.saving) {
      const pending = this.dirty ? this.save(cx) : this.saving;
      cx.spawn(async (cx) => { if (await pending && !this.dirty) next(); });
      return;
    }
    next();
  }

  show(file, cx, where = "here") {
    ({ tabs: this.tabs, active: this.active } = placeTab(this.tabs, this.active, file, where, undefined, this.journal));
    this.file = file; this.text = null; this.error = null; this.selection = null; this.status = null; this.mode = "Read";
    this.saved = null; this.dirty = false; this.editor?.release(); this.editor = null; this.linksIn = [];
    this.watch?.cancel?.(); this.watch = null; this.watching = false;
    this.load(cx);
    if (checking()) return;
    this.locate(cx);
    if (!this.on) this.follow(cx);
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

  load(cx) {
    const file = this.file, read = ++this.reads;
    cx.spawn(async (cx) => {
      let text, error = null;
      try { text = await readTextFile(file, { on: this.on }); }
      catch (e) { error = `Cannot read this file: ${e}`; }
      if (read !== this.reads || file !== this.file) return;
      if (!error && text === null) error = "This file is no longer available";
      else if (!error && text.includes("\0")) error = "Binary file · not markdown";
      // The journal moves between folders: look for it again now, not at the next poll.
      if (text === null && file === this.journal) this.findJournal(cx);
      if (error && this.dirty) {
        // An unsaved edit stays on screen; findJournal may find the file moved and save it there.
        this.status = this.readStatus = { level: "error", text: text === null ? "This file is no longer here. Your edit is still on screen." : `${error}. Your edit is still on screen.` };
      } else if (error) {
        if (this.error === error && this.text === null) return;
        this.error = error; this.text = null;
      } else {
        const next = text.length > LIMIT ? text.slice(0, LIMIT) + "\n\n… (file truncated)" : text;
        // Only the status the failed read above set goes; a save failure or a send's stays.
        const cleared = this.status !== null && this.status === this.readStatus;
        if (cleared) this.status = null;
        this.readStatus = null;
        if (next === this.text && !this.error) { if (cleared) cx.notify(); return; }
        this.adopt(next, cx); this.error = null;
        this.truncated = text.length > LIMIT;
        // An unsaved edit wins over the disk: its save meets the stale check and says so.
        if (this.editor && !this.dirty) { this.saved = next; this.editor.set_value(next); this.dirty = false; }
        else if (this.dirty) this.preview(this.editor.value(), cx);
      }
      cx.notify();
    });
  }

  // The doc's text, and what Read and the outline draw from it.
  adopt(text, cx) { if (text !== this.text) this.selection = null; this.text = text; this.preview(text, cx); }
  preview(text, cx) {
    this.previewed = text;
    const read = forReading(withWikilinks(text));
    this.props = read.props;
    const key = this.diagramKey();
    // An untrusted file: a word joiner between every `!` and `[`, so no image is drawn, and its
    // diagrams stay code (a drawn diagram is an image made from the file's text).
    this.view = this.untrusted ? read.text.replace(/!(?=\[)/g, "!\u2060") : withDiagrams(read.text, (source) => this.diagrams.get(key + source));
    this.heads = outline(this.view);
    if (cx && !this.untrusted && this.mode !== "Edit" && this.wantedDiagram(read.text, key) != null) this.drawDiagrams(cx);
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
          if (this.previewed == null || this.mode === "Edit") return;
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
          // The view's text changed under any highlight: its range no longer points at the same words.
          this.selection = null;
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
      this.backlinks(cx);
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

  // A bare Doc pane, or the + button, lists the folder's markdown files, newest first: the pane's
  // project folder, else the open doc's root or folder. With a doc open, a problem shows in the
  // list instead of replacing the doc.
  pick(cx) {
    const folder = this.folder ?? this.root ?? (this.file ? this.file.replace(/\/[^/]*$/, "") || "/" : null);
    const say = (text) => { if (this.file) this.pickNote = text; else this.error = text; };
    this.pickNote = null;
    if (!folder) { say("No folder to look in"); return; }
    // A home or root folder is too big to walk: open the pane from a project's terminal.
    if (folder === "/" || (!this.on && folder.replace(/\/$/, "") === home().replace(/\/$/, ""))) { say("Open the Doc pane from a project's terminal to list its docs"); return; }
    if (this.pickFolder !== folder) { this.pickFolder = folder; this.recent = null; }
    if (checking()) { this.recent = []; return; }
    cx.spawn(async (cx) => {
      try {
        // Portable: macOS find has no -printf, so stat the files in batches, picking GNU or BSD
        // stat once (GNU `stat -f` also succeeds: it means the filesystem). Sorted newest first here.
        const r = await exec("sh", ["-c", 'if stat -c %Y "$1" >/dev/null 2>&1; then set -- "$1" -c "%Y %n"; else set -- "$1" -f "%m %N"; fi; find "$1" -maxdepth 3 \\( -name .git -o -name node_modules -o -name .obsidian \\) -prune -o -type f \\( -iname "*.md" -o -iname "*.markdown" \\) -exec stat "$2" "$3" {} +', "docs", folder], { on: this.on, timeout: 8000 });
        this.recent = recentDocs(r.stdout);
      } catch (e) { this.recent = []; say(`Cannot list ${folder}: ${e}`); }
      cx.notify();
    });
  }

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
      this.dirty = value !== this.saved;
      this.foldRefused = false;
      if (this.mode === "Split") {
        this.selection = null;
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

  setMode(mode, cx) {
    if (mode === this.mode || (mode === "Split" && !this.splitRoom)) return;
    this.selection = null;
    if (this.dirty) { this.save(cx); this.preview(this.editor.value(), cx); }
    this.mode = mode;
    if (mode !== "Read" && !this.editor && this.text !== null) this.editor = this.makeEditor();
    if (mode !== "Edit" && this.previewed != null) this.preview(this.previewed, cx); // draws what Edit skipped
    cx.notify();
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
        const next = this.editor.value();
        try {
          await writeTextFile(file, next, this.saved);
          // The pane may show another file by now (a journal followed to a new path): leave its state alone.
          if (file === this.file) { this.saved = next; this.dirty = this.editor?.value() !== next; this.adopt(next, cx); this.status = null; }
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

  // A link in the doc: another note under the root opens here; a web address opens outside.
  followLink(url, cx) {
    const target = linkTarget(url, this.file);
    if (!target) return;
    if (target.url) { run("browser.open", { url: target.url, place: "right" }); return; }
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
  deliver(message, cx, after) {
    const agent = agentOf(agents(), this.agent);
    if (agent && !this.agentApp) this.agentApp = agent.app;
    const refusal = sendRefusal(agent) ?? (this.agentApp && agent.app !== this.agentApp ? `${agent.name} is not the agent this doc came from.` : null);
    if (refusal) { this.status = { level: "info", text: refusal }; cx.notify(); return; }
    if (this.sending) return;
    this.sending = true; cx.notify();
    cx.spawn(async (cx) => {
      let ok = false, why = "";
      const now = agentOf(agents(), this.agent);
      const again = sendRefusal(now) ?? (sameAgent(agent, now) ? null : `${agent.name} changed since you clicked. Try again.`);
      if (again) why = again;
      else {
        try { const r = await hc(["send", agent.terminal, message]); ok = r.code === 0; why = (r.stderr || r.stdout).trim(); }
        catch (e) { why = String(e); }
      }
      this.sending = false;
      this.status = ok ? { level: "info", text: `Sent to ${agent.name}.` } : { level: "error", text: `Not sent: ${why || "the agent did not take it"}` };
      if (ok) after?.();
      cx.notify();
    });
  }

  send(cx) {
    // The joiners an untrusted file is drawn with aren't in the file: a quote leaves them out.
    const quote = this.untrusted ? this.selection?.text?.replaceAll("\u2060", "") : this.selection?.text;
    const message = commentMessage(this.path(), quote, this.comment.value());
    if (!message) return;
    this.deliver(message, cx, () => { this.comment.set_value(""); this.selection = null; });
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
        this.tabs = this.tabs.filter((f) => f !== path).map((f) => (f === old ? path : f));
        this.active = this.tabs.indexOf(path);
        this.watch?.cancel?.(); this.watch = null; this.watching = false;
        if (!checking()) { this.locate(cx); if (!this.on) this.follow(cx); }
        this.status = null;
        this.save(cx);
        cx.notify();
        return;
      }
      // Read again when it runs: a save may finish after the person picked another doc or a third session began.
      const swap = () => {
        if (path === this.journal) return;
        const old = this.journal, oldShown = Boolean(old) && this.file === old;
        this.journal = path;
        if (old) { this.tabs = this.tabs.filter((f) => f !== old); this.active = this.tabs.indexOf(this.file); }
        ({ tabs: this.tabs, active: this.active } = withJournal(this.tabs, this.active, path));
        if (oldShown || (!this.file && !this.userPicked && !this.error)) this.open(path, cx);
        cx.notify();
      };
      // The old journal on screen saves first; a failed save keeps it (and its tab), and a later poll tries again.
      if (this.journal && this.file === this.journal) this.afterSave(cx, swap); else swap();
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
    const drop = () => {
      const at = this.tabs.indexOf(leaving);
      if (at < 0) return;
      const wasShown = at === this.active;
      ({ tabs: this.tabs, active: this.active } = dropTab(this.tabs, this.active, at));
      if (!wasShown) { cx.notify(); return; }
      if (this.active >= 0) { this.picking = false; this.show(this.tabs[this.active], cx, "here"); return; }
      this.file = null; this.text = null; this.error = null; this.status = null; this.selection = null; this.mode = "Read";
      this.saved = null; this.dirty = false; this.editor?.release(); this.editor = null; this.linksIn = [];
      this.watch?.cancel?.(); this.watch = null; this.reads++;
      this.picking = true; this.pick(cx);
      cx.notify();
    };
    if (i === this.active) this.afterSave(cx, drop); else drop();
  }

  // What Copy takes: the highlighted part's markdown when something is highlighted in Read, else
  // the whole doc (as it is now in the editor, when it is being edited).
  copySource() {
    if (this.selection?.range && this.view && this.mode !== "Edit") {
      const part = this.view.slice(this.selection.range.start, this.selection.range.end).replaceAll(this.untrusted ? "\u2060" : "\u0000", "");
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
    const drawn = (source) => { const d = this.diagrams.get(key + source); return d?.url ? d : null; };
    const isDrawing = (url) => this.diagramSources.has(url);
    let html = toHtml(withDiagrams(markdown.replace(/\r\n?/g, "\n"), drawn), isDrawing);
    if (how === "html") { cx.write_to_clipboard(html); this.status = { level: "info", text: `${what} is on the clipboard as HTML.` }; return; }
    if (new TextEncoder().encode(html).length > COPY_LIMIT) html = toHtml(markdown);
    if (new TextEncoder().encode(html).length > COPY_LIMIT) { this.status = { level: "error", text: "Too long to copy as formatted text. Copy as HTML instead." }; return; }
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
    run("pane.split", { direction: "right", mod: "astrolabe-doc", props: { file, agent: this.agent, folder: this.folder, on: this.on, untrusted: this.untrusted } });
  }

  // The + button: the folder's docs, newest first; a pick opens in a tab of its own.
  addTab(cx) {
    this.userPicked = true;
    this.picking = !this.picking;
    if (this.picking) this.pick(cx);
    cx.notify();
  }

  // The pane's width, after layout. Redraws only when the layout or Split's room changes, so a
  // divider drag costs nothing in between; a menu open under the old layout closes.
  resized(width, cx) {
    this.width = width;
    const layout = widthLayout(width, this.layout);
    let room = splitFits(width, this.splitRoom);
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
    this.railOver = false; this.copyOpen = false; this.menuTab = null;
    this.outlineOpen = false; this.tabsOpen = false; this.modeOpen = false; this.moreOpen = false;
    cx.notify();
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
    this.deliver(approveMessage(this.path()), cx);
  }

  path() { return shown(this.file, this.root); }

  // Last chance for an unsaved edit; a stale file is left alone (the edit is lost with the pane).
  async close() {
    this.watch?.cancel?.();
    if (this.dirty && this.editor && !this.on && !this.truncated && !this.saving) await writeTextFile(this.file, this.editor.value(), this.saved).catch(() => {});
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

  // One tab: the file's name, its path on hover, and a close mark.
  tab(t, file, i) {
    const on = i === this.active && !this.picking;
    const journal = file === this.journal;
    const name = journal ? "Journal" : file.split("/").pop();
    // The name and the close mark are siblings, so a click on the mark never also opens the tab.
    return h_flex().id(`doc-tab-${i}`).h(26).max_w(200).flex_none().pr(4).gap(2).items_center().rounded(RADIUS.control)
      .text_color(on ? t.foreground : t.dim).when(on, (el) => el.bg(t.selected)).when(!on, (el) => el.hover(lift(t)).active(sink))
      .child(Popover.new(`doc-tab-pop-${i}`).anchor("top_left").mouse_button("right").open(this.menuTab === i)
        // A right-click opens the menu; a press outside or Escape closes it.
        .on_open_change((open, cx) => { if (open) this.menuTab = i; else if (this.menuTab === i) this.menuTab = null; cx.notify(); })
        .trigger(div().id(`doc-tab-open-${i}`).min_w(0).h(26).pl(10).pr(4).flex().items_center().tooltip(shown(file, this.root))
          .when(!on, (el) => el.cursor_pointer().on_click((_e, cx) => this.open(file, cx, "new")))
          .when(journal, (el) => el.child(svg("mods/astrolabe-doc/journal.svg").size(12).flex_none().mr(6).text_color(t.accent)))
          .child(div().min_w(0).truncate().child(name)))
        .content(this.tabMenu(t, file, i, journal)))
      .when(!journal, (el) => el.child(div().id(`doc-tab-close-${i}`).flex_none().px(4).rounded(RADIUS.control).text_color(t.dim).cursor_pointer()
        .hover(liftText(t)).active(sink).on_click((_e, cx) => this.closeTab(i, cx)).child("✕")))
      .when(journal, (el) => el.pr(6));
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

  // The Copy menu's rows, also in narrow's ⋯ menu.
  copyItems(t, close) {
    return [["markdown", "Copy as markdown"], ["formatted", "Copy as formatted text"], ["html", "Copy as HTML source"]]
      .map(([how, text]) => this.menuItem(t, `doc-copy-${how}`, text, (cx) => { close(); this.copy(how, cx); }));
  }

  // Read, Edit and Split as menu rows (narrow); Split says why it's off while the pane is too narrow.
  modeItems(t, close, menu) {
    return MODES.map((m) => this.menuItem(t, `doc-${menu}-${m}`, m === this.shownMode() ? `${m} ✓` : m,
      (cx) => { close(); this.setMode(m, cx); }, m === "Split" && !this.splitRoom ? "wider pane" : null));
  }

  // The Copy menu in the pane's row.
  copyMenu(t) {
    return Popover.new("doc-copy-pop").anchor("top_right").open(this.copyOpen)
      .on_open_change((open, cx) => { this.copyOpen = open; cx.notify(); })
      .trigger(h_flex().id("doc-copy").flex_none().px(8).py(3).gap(4).items_center().rounded(RADIUS.control).cursor_pointer()
        .text_color(t.accent).when(this.copyOpen, (el) => el.bg(t.selected)).hover(lift(t)).active(sink)
        .tooltip(this.selection ? "Copy the highlighted part" : "Copy the doc").child("Copy").child(div().text_color(t.dim).child("⌄")))
      .content(this.menuBox(t, "doc-copy-items", 210).children(this.copyItems(t, () => { this.copyOpen = false; })));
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

  // The rail button's look; narrow wraps it in the outline menu instead of a click.
  railIcon(t, on) {
    return h_flex().id("doc-rail").size(24).flex_none().items_center().justify_center().rounded(RADIUS.control).cursor_pointer()
      .when(on, (el) => el.bg(t.selected)).hover(lift(t)).active(sink)
      .child(svg("mods/astrolabe-doc/rail.svg").size(14).text_color(on ? t.foreground : t.dim));
  }

  // A quiet 24 px button holding a glyph: narrow's ⋯.
  glyphButton(t, id, glyph, on) {
    return h_flex().id(id).size(24).flex_none().items_center().justify_center().rounded(RADIUS.control).cursor_pointer()
      .text_color(on ? t.foreground : t.dim).when(on, (el) => el.bg(t.selected)).hover(lift(t)).active(sink).child(glyph);
  }

  header(t) {
    if (this.layout === "narrow") return this.narrowHeader(t);
    const where = this.layout === "wide" ? this.where() : "";
    const railOn = this.layout === "wide" ? this.railOpen : this.railOver;
    const railButton = this.railIcon(t, railOn).on_click((_e, cx) => this.toggleRail(cx));
    const add = div().id("doc-tab-add").flex_none().px(6).py(2).rounded(RADIUS.control).cursor_pointer()
      .text_color(this.picking ? t.foreground : t.dim).when(this.picking, (el) => el.bg(t.selected)).hover(lift(t)).active(sink)
      .tooltip("Open another doc").on_click((_e, cx) => this.addTab(cx)).child("+");
    return h_flex().id("doc-head").h(36).flex_none().pl(10).pr(16).gap(4).items_center().text_size(TEXT.meta).font_medium()
      .when(Boolean(this.file) && this.text !== null && !this.picking, (el) => el.child(railButton))
      .child(h_flex().id("doc-tabs").flex_shrink(1).min_w(0).gap(2).items_center().overflow_hidden()
        .children(this.tabs.map((f, i) => this.tab(t, f, i))))
      .when(this.tabs.length > 0, (el) => el.child(add))
      .when(this.tabs.length === 0, (el) => el.child(div().flex_none().text_color(t.foreground).child("Docs")))
      .child(div().flex_1())
      .when(!this.railOpen && Boolean(where) && !this.picking, (el) => el.child(div().id("doc-where").min_w(0).flex_shrink(1).truncate().font_normal().text_color(t.dim).child(where)))
      .when(this.dirty, (el) => el.child(div().flex_none().font_normal().text_color(t.dim).child("Unsaved")))
      .when(Boolean(this.file) && this.text !== null && !this.picking, (el) => el.child(this.copyMenu(t)))
      .when(Boolean(this.file) && this.text !== null && !this.picking, (el) => el.children(MODES.map((m) => m === this.shownMode()
        ? div().id(`doc-mode-${m}`).flex_none().px(8).py(3).rounded(RADIUS.control).bg(t.selected).text_color(t.foreground).child(m)
        : m === "Split" && !this.splitRoom
          ? div().id(`doc-mode-${m}`).flex_none().px(8).py(3).text_color(t.dim).opacity(STATE.disabled).tooltip("Split needs a wider pane").child(m)
          : this.link(t, `doc-mode-${m}`, m, (cx) => this.setMode(m, cx)).flex_none().px(8).py(3))));
  }

  // Narrow: the outline in a menu, one switcher for the tabs, the view in a menu, and the rest
  // (Copy, Open beside, Copy path) under ⋯.
  narrowHeader(t) {
    const ready = Boolean(this.file) && this.text !== null && !this.picking;
    return h_flex().id("doc-head").h(36).flex_none().px(8).gap(4).items_center().text_size(TEXT.meta).font_medium()
      .when(ready, (el) => el.child(this.outlineMenu(t)))
      .child(this.tabSwitcher(t))
      .child(div().flex_1())
      .when(ready, (el) => el.child(this.modeMenu(t)).child(this.moreMenu(t)));
  }

  outlineMenu(t) {
    return Popover.new("doc-outline-pop").anchor("top_left").open(this.outlineOpen)
      .on_open_change((open, cx) => { this.outlineOpen = open; cx.notify(); })
      .trigger(this.railIcon(t, this.outlineOpen).tooltip("Outline"))
      .content(this.menuBox(t, "doc-outline", 240).max_h(420).p(12).gap(8).overflow_y_scrollbar().children(this.navRows(t)));
  }

  // The shown tab's name (or "Docs"), with the open tabs and "Open another doc" in its menu.
  tabSwitcher(t) {
    const file = this.picking ? null : this.tabs[this.active];
    const journal = Boolean(file) && file === this.journal;
    const name = !file ? "Docs" : journal ? "Journal" : file.split("/").pop();
    const close = () => { this.tabsOpen = false; };
    const row = (f, i) => h_flex().id(`doc-tab-${i}`).h(26).pl(10).pr(4).gap(8).items_center().rounded(RADIUS.control)
      .text_color(i === this.active && !this.picking ? t.foreground : t.muted).when(i === this.active && !this.picking, (el) => el.bg(t.selected))
      .when(!(i === this.active && !this.picking), (el) => el.hover(lift(t)).active(sink))
      .child(div().id(`doc-tab-open-${i}`).flex_1().min_w(0).truncate().cursor_pointer().tooltip(shown(f, this.root))
        .on_click((_e, cx) => { close(); this.open(f, cx, "new"); }).child(f === this.journal ? "Journal" : f.split("/").pop()))
      .when(f !== this.journal, (el) => el.child(div().id(`doc-tab-close-${i}`).flex_none().px(4).rounded(RADIUS.control).text_color(t.dim).cursor_pointer()
        .hover(liftText(t)).active(sink).on_click((_e, cx) => { close(); this.closeTab(i, cx); }).child("✕")));
    const trigger = h_flex().id("doc-tab-switch").h(26).min_w(0).flex_shrink(1).px(10).gap(6).items_center().rounded(RADIUS.control).cursor_pointer()
      .bg(t.selected).text_color(t.foreground).hover(lift(t)).active(sink)
      .when(journal, (el) => el.child(svg("mods/astrolabe-doc/journal.svg").size(12).flex_none().text_color(t.accent)))
      .child(div().min_w(0).truncate().child(name))
      .when(this.dirty, (el) => el.child(div().id("doc-unsaved-dot").size(6).flex_none().rounded(RADIUS.pill).bg(t.accent).tooltip("Unsaved")))
      .child(div().flex_none().text_color(t.dim).child("⌄"));
    return Popover.new("doc-tab-switch-pop").anchor("top_left").open(this.tabsOpen)
      .on_open_change((open, cx) => { this.tabsOpen = open; cx.notify(); })
      .trigger(trigger)
      .content(this.menuBox(t, "doc-tab-list", 240)
        .children(this.tabs.map(row))
        .when(this.tabs.length > 0, (el) => el.child(this.menuRule(t, "doc-tab-rule")))
        .child(this.menuItem(t, "doc-tab-add", "Open another doc", (cx) => { close(); this.addTab(cx); })));
  }

  modeMenu(t) {
    const close = () => { this.modeOpen = false; };
    return Popover.new("doc-mode-pop").anchor("top_right").open(this.modeOpen)
      .on_open_change((open, cx) => { this.modeOpen = open; cx.notify(); })
      .trigger(h_flex().id("doc-mode").flex_none().px(8).py(4).gap(4).items_center().rounded(RADIUS.control).cursor_pointer()
        .text_color(t.accent).when(this.modeOpen, (el) => el.bg(t.selected)).hover(lift(t)).active(sink)
        .child(this.shownMode()).child(div().text_color(t.dim).child("⌄")))
      .content(this.menuBox(t, "doc-mode-items", 180).children(this.modeItems(t, close, "mode-item")));
  }

  moreMenu(t) {
    const close = () => { this.moreOpen = false; };
    const file = this.file;
    return Popover.new("doc-more-pop").anchor("top_right").open(this.moreOpen)
      .on_open_change((open, cx) => { this.moreOpen = open; cx.notify(); })
      .trigger(this.glyphButton(t, "doc-more", "⋯", this.moreOpen).tooltip("More"))
      .content(this.menuBox(t, "doc-more-items", 220)
        .children(this.modeItems(t, close, "more-mode"))
        .child(this.menuRule(t, "doc-more-rule-0"))
        .children(this.copyItems(t, close))
        .child(this.menuRule(t, "doc-more-rule-1"))
        .child(this.menuItem(t, "doc-more-beside", "Open beside", () => { close(); this.openBeside(file); }))
        .child(this.menuItem(t, "doc-more-path", "Copy path", (cx) => { close(); cx.write_to_clipboard(file); })));
  }

  // The rail's rows: where the doc sits, its outline, and the notes that link here. The docked
  // rail (wide), the rail over the text (medium) and the outline menu (narrow) all draw these.
  navRows(t) {
    const heads = this.heads ?? [];
    const top = Math.min(...heads.map((h) => h.level), 6);
    const where = this.where();
    return [
      ...(where ? [div().id("doc-where").text_color(t.dim).child(where), div().h(4)] : []),
      div().text_color(t.dim).child("Outline"),
      ...(heads.length ? heads.map((h, i) => div().id(`doc-h-${i}`).truncate().pl((h.level - top) * 10)
        .when(h.level === top, (el) => el.font_semibold()).text_color(t.foreground).child(h.text)) : [div().text_color(t.dim).child("No headings")]),
      ...(this.linksIn.length > 0 ? [div().mt(12).text_color(t.dim).child("Links in"),
        ...this.linksIn.map((f, i) => this.link(t, `doc-in-${i}`, f.split("/").pop().replace(/\.(md|markdown)$/i, ""), (cx) => this.open(f, cx, "new")).truncate())] : []),
    ];
  }

  nav(t) {
    return v_flex().id("doc-outline").w(190).flex_none().h_full().border_r(1).border_color(t.border).p(14).gap(8).text_size(TEXT.meta).overflow_y_scrollbar()
      .bg(t.background).children(this.navRows(t));
  }

  reader(t) {
    let view = TextView.markdown("doc-text", this.view).scrollable(true).selectable(true).size_full()
      .on_link_click((url, cx) => this.followLink(url, cx))
      .on_selection_change((s, cx) => { this.selection = s && s.text ? s : null; cx.notify(); });
    if (this.untrusted) view = view.raw_html(false);
    if (this.selection?.range) view = view.highlight_range(this.selection.range.start, this.selection.range.end, t.accent + "40");
    const props = this.props ?? [];
    const column = v_flex().id("doc-read").flex_1().min_w(0).min_h(0).gap(12)
      .when(this.layout === "narrow", (el) => el.p(16)).when(this.layout === "medium", (el) => el.p(24)).when(this.layout === "wide", (el) => el.px(32).py(24))
      .when(props.length > 0, (el) => el.child(h_flex().id("doc-props").flex_none().flex_wrap().gap(6).text_size(TEXT.meta)
        .children(props.map((p, i) => h_flex().id(`doc-prop-${i}`).gap(4).px(9).py(2).rounded(RADIUS.pill).bg(t.surface)
          .child(div().text_color(t.dim).child(p.key)).child(div().text_color(t.foreground).font_medium().child(p.value))))))
      .child(div().flex_1().min_h(0).child(view));
    return this.capped(column);
  }

  // Wide: the column stops at READ_MAX and sits centered. Narrower layouts use the whole width.
  capped(el) {
    if (this.layout !== "wide") return el;
    return h_flex().flex_1().min_w(0).min_h(0).justify_center().child(el.h_full().max_w(READ_MAX));
  }

  foot(t) {
    const agent = agentOf(agents(), this.agent);
    const refusal = sendRefusal(agent);
    const plan = isPlan(this.file, this.text);
    const label = agent ? `Comment to ${agent.name}` : "No agent tied to this doc";
    if (this.layout === "narrow") return this.narrowFoot(t, agent, refusal, plan, label);
    const foot = h_flex().id("doc-foot").flex_none().gap(10).items_end().pt(12).mx(32).mb(16).border_t(1).border_color(t.border)
      .child(v_flex().flex_1().min_w(0).gap(4)
        .child(div().text_size(TEXT.meta).text_color(t.dim).truncate()
          .child(this.selection ? `${label} · on "${this.selection.text.replace(/\s+/g, " ").slice(0, 60)}"` : label))
        .child(h_flex().h(36).px(10).items_center().rounded(RADIUS.card).border_1().border_color(t.input).bg(t.surface)
          .child(Input.new(this.comment).flex_1().text_size(TEXT.body).text_color(t.foreground))))
      .when(plan && Boolean(agent), (el) => el.child(this.button(t, "doc-approve", "Approve plan", false, !refusal && !this.sending, (cx) => this.approve(cx))))
      .child(this.button(t, "doc-send", this.sending ? "Sending…" : "Send", true, Boolean(agent) && !refusal && !this.sending, (cx) => this.send(cx)));
    return this.layout === "wide" ? h_flex().flex_none().justify_center().child(foot.flex_1().max_w(READ_MAX - 64)) : foot;
  }

  // Narrow: one row (the box and a ↑ send), the label only when it quotes a highlight, and
  // Approve plan on a line of its own, since the row can't hold it.
  narrowFoot(t, agent, refusal, plan, label) {
    const ok = Boolean(agent) && !refusal && !this.sending;
    const send = h_flex().id("doc-send").size(32).flex_none().items_center().justify_center().rounded(RADIUS.control).font_semibold()
      .bg(t.solid).text_color(t.solid_foreground).tooltip(this.sending ? "Sending…" : label)
      .when(!ok, (el) => el.opacity(STATE.disabled))
      .when(ok, (el) => el.cursor_pointer().hover(dim).active(dimMore).on_click((_e, cx) => this.send(cx)))
      .child("↑");
    return v_flex().id("doc-foot").flex_none().gap(8).pt(12).px(12).pb(12).border_t(1).border_color(t.border)
      .when(Boolean(this.selection), (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).truncate()
        .child(`${label} · on "${this.selection.text.replace(/\s+/g, " ").slice(0, 60)}"`)))
      .child(h_flex().gap(8).items_center()
        .child(h_flex().flex_1().min_w(0).h(36).px(10).items_center().rounded(RADIUS.card).border_1().border_color(t.input).bg(t.surface)
          .tooltip(label).child(Input.new(this.comment).flex_1().text_size(TEXT.body).text_color(t.foreground)))
        .child(send))
      .when(plan && Boolean(agent), (el) => el.child(this.button(t, "doc-approve", "Approve plan", false, !refusal && !this.sending, (cx) => this.approve(cx)).justify_center()));
  }

  picker(t) {
    const rows = this.pickNote ? [] : this.recent;
    const folder = tilde(this.pickFolder ?? this.folder ?? "", home());
    const head = this.pickNote ?? (rows === null ? "Looking for docs…" : rows.length ? `Markdown in ${folder}, newest first` : `No markdown files in ${folder}`);
    return v_flex().id("doc-pick").flex_1().min_h(0).p(20).gap(6).text_size(TEXT.body).overflow_y_scrollbar()
      .child(div().text_color(t.dim).text_size(TEXT.meta).child(head))
      .children((rows ?? []).map((f, i) => h_flex().id(`doc-pick-${i}`).h(28).px(8).gap(8).items_center().rounded(RADIUS.control).cursor_pointer()
        .hover(lift(t)).active(sink).on_click((_e, cx) => this.open(f, cx, "new"))
        .child(div().truncate().text_color(t.foreground).child(shown(f, this.pickFolder ?? this.folder)))));
  }

  render(_cx) {
    const t = theme();
    const root = v_flex().id("astrolabe-doc").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
      .on_size_change(({ width }, cx) => this.resized(width, cx))
      .child(this.header(t));
    const failed = () => quiet(div, t, { id: "doc-error", error: true, title: "This doc didn't open", hint: this.error });
    if (!this.file) return root.child(this.error ? failed() : this.picker(t));
    if (this.picking) return root.child(this.picker(t));
    if (this.text === null) return root.child(this.error ? failed() : quiet(div, t, { id: "doc-loading", title: "Loading…" }));
    const mode = this.shownMode();
    const editing = mode !== "Read" && this.editor;
    const body = mode === "Edit" && editing
      ? div().id("doc-edit").flex_1().min_w(0).min_h(0).child(Editor.new(this.editor).size_full())
      : mode === "Split" && editing
        ? h_flex().flex_1().min_w(0).min_h(0)
          .child(div().id("doc-edit").flex_1().min_w(0).h_full().border_r(1).border_color(t.border).child(Editor.new(this.editor).size_full()))
          .child(this.reader(t))
        : this.reader(t);
    return root
      .when(Boolean(this.status), (el) => el.child(div().id("doc-status").flex_none().px(16).py(6).text_size(TEXT.meta)
        .text_color(this.status.level === "error" ? t.blocked : t.dim).child(this.status.text)))
      .child(h_flex().flex_1().min_h(0).relative()
        .when(this.layout === "wide" && this.railOpen, (el) => el.child(this.nav(t)))
        .child(v_flex().flex_1().min_w(0).h_full()
          .when(this.layout === "medium" && this.railOver, (el) => el.on_mouse_down("left", (_e, cx) => { this.railOver = false; cx.notify(); }))
          .child(body).child(this.foot(t)))
        // Medium: the rail opens over the text, so the text keeps its width. Opening a linked note,
        // a press on the text or the rail button closes it.
        .when(this.layout === "medium" && this.railOver, (el) => el.child(this.nav(t).absolute().top(0).left(0).bottom(0).shadow_md()
          // A press inside the rail stays there, so it doesn't close the rail through the text below.
          .on_mouse_down("left", (_e, cx) => cx.stop_propagation()))));
  }
}
