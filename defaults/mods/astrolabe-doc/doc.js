// FORK(astrolabe-doc): the Doc pane's rules (CAM-2389). Pure: no herdr import, so every rule
// here is tested in bun without a host.

// Headings, in order, with the source offset each starts at. Fenced code is skipped, so a
// "# comment" in a shell block is not a heading. Front matter is skipped too.
export function outline(markdown) {
  const out = [];
  let fence = null, offset = 0;
  const lines = markdown.split("\n");
  let i = 0;
  if (lines[0] === "---") {
    const end = lines.indexOf("---", 1);
    if (end > 0) { for (; i <= end; i++) offset += lines[i].length + 1; }
  }
  for (; i < lines.length; i++) {
    const line = lines[i];
    const f = /^\s{0,3}(`{3,}|~{3,})/.exec(line);
    if (f) {
      if (!fence) fence = f[1][0];
      else if (f[1][0] === fence) fence = null;
    } else if (!fence) {
      const h = /^\s{0,3}(#{1,6})\s+(\S[^]*)$/.exec(line), text = h ? unclosed(h[2]) : "";
      if (text) out.push({ level: h[1].length, text: plain(text), offset });
    }
    offset += line.length + 1;
  }
  return out;
}

// A heading's words without the #s that may close it. No regex: one here is slow on a long run of spaces.
function unclosed(words) {
  let end = words.trimEnd().length;
  while (end > 0 && words[end - 1] === "#") end--;
  return words.slice(0, end).trimEnd();
}

// Row `i` of the outline `rows` as it stands in `others`, the outline of the same doc in another
// form (as typed, or as Source draws it), or null. An edit since can add or drop headings, so it is
// the one with the same words, counting from the top when several share them; words changed since
// leave its place in the list, while both list as many.
export function sameHeading(rows, i, others) {
  const { text } = rows[i];
  if (rows.length === others.length && others[i].text === text) return others[i];
  const nth = rows.slice(0, i).filter((h) => h.text === text).length;
  const alike = others.filter((h) => h.text === text);
  return alike[nth] ?? alike.at(-1) ?? (rows.length === others.length ? others[i] : null);
}

// Heading text without inline markup, the same whether its highlight is as typed or as Read draws it.
const unmarked = (s) => s.split(/(`[^`]*`)/).map((part, i) => i % 2 ? part
  : part.replace(/==(?=\S)([^=\n]*?\S)==/g, "$1").replace(/<\/?mark>/g, "")).join(""); // code spans keep theirs
const plain = (s) => unmarked(s).replace(/\[\[([^\]|]+)\|([^\]]+)\]\]/g, "$2").replace(/\[\[([^\]]+)\]\]/g, "$1")
  .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/[*_`]/g, "");

// Wikilinks become ordinary links the view can catch: [[note]] and [[note|shown]] point at
// `wikilink:` plus the note name. Code spans and fences keep their text.
export const WIKI = "wikilink:";
export function withWikilinks(markdown) {
  let fence = null;
  return markdown.split("\n").map((line) => {
    const f = /^\s{0,3}(`{3,}|~{3,})/.exec(line);
    if (f) { if (!fence) fence = f[1][0]; else if (f[1][0] === fence) fence = null; return line; }
    if (fence) return line;
    return line.split(/(`[^`]*`)/).map((part, i) => i % 2 ? part : part.replace(/(!?)\[\[([^\]|#\n]+)(#[^\]|\n]*)?(?:\|([^\]\n]+))?\]\]/g,
      (all, bang, note, _anchor, shown) => bang ? all : `[${(shown ?? note).trim()}](<${WIKI}${encodeURIComponent(note.trim())}>)`)).join("");
  }).join("\n");
}

const dir = (path) => path.replace(/[\\/][^\\/]*$/, "") || "/";
const MD = /\.(md|markdown)$/i;
const DOC = /\.(md|markdown|epub|pdf)$/i;
const EPUB_CHAPTER = "epub-chapter:";
const BAD_PATH_CHAR = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u2069\u3164\ufeff\u{e0000}-\u{e007f}]/u;

export { EPUB, PDF, EPUB_SCHEME, EPUB_CACHE_CAP, isEpub, isPdf, encodeFileUrl, epubChapterTarget, parseEpubMeta, epubCommentPrefix, createChapterCache, EPUB_PY } from "./epub.js";

// Folds "." and ".." out of an absolute POSIX path.
export function normal(path) {
  const out = [];
  for (const part of path.split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") out.pop(); else out.push(part);
  }
  return "/" + out.join("/");
}

// What a click on a link in the doc does: open another note in this pane ({note} for a
// wikilink, found by name; {file} for a relative or file: path to a markdown file), or open
// an http(s) address outside ({url}). Anything else does nothing (null).
export function linkTarget(url, file) {
  if (typeof url !== "string" || !url) return null;
  if (url.startsWith(EPUB_CHAPTER)) {
    const rest = url.slice(EPUB_CHAPTER.length);
    const hash = rest.indexOf("#");
    const idxPart = hash >= 0 ? rest.slice(0, hash) : rest;
    if (!/^\d+$/.test(idxPart)) return null;
    const chapter = Number(idxPart);
    if (!Number.isSafeInteger(chapter) || chapter < 0) return null;
    let anchor = null;
    if (hash >= 0 && rest.slice(hash + 1)) {
      try { anchor = decodeURIComponent(rest.slice(hash + 1)); } catch { anchor = rest.slice(hash + 1); }
      anchor = clean(anchor).trim() || null;
    }
    return { chapter, anchor };
  }
  if (url.startsWith(WIKI)) {
    let note;
    try { note = decodeURIComponent(url.slice(WIKI.length)); } catch { return null; }
    note = note.trim();
    return note && !/[\\/]\.\.(?:[\\/]|$)|^\.\.(?:[\\/]|$)/.test(note) ? { note } : null;
  }
  if (/^https?:\/\//i.test(url)) return { url };
  let path = url;
  if (/^file:\/\//i.test(path)) path = path.replace(/^file:\/\/(localhost)?/i, "");
  else if (/^[a-z][a-z0-9+.-]*:/i.test(path)) return null;
  path = path.replace(/[?#].*$/, "");
  try { path = decodeURI(path); } catch { return null; }
  if (!path || !DOC.test(path)) return null;
  return { file: normal(path.startsWith("/") ? path : `${dir(file)}/${path}`) };
}

// A note name to look for: "ADR-014 token storage" matches "ADR-014 token storage.md" in any
// folder under the root. The name is matched as a whole file name, never as a pattern.
export const noteFile = (note) => (MD.test(note) ? note : `${note}.md`).split("/").pop();

// The root a doc's links resolve against: the nearest folder up from the file that holds an
// Obsidian vault (`.obsidian`), else the pane's project folder, else the file's own folder.
export function vaultRoot(file, vaults, folder) {
  const hit = vaults.filter((v) => file.startsWith(v.endsWith("/") ? v : v + "/")).sort((a, b) => b.length - a.length)[0];
  if (hit) return { root: hit, vault: hit.split("/").filter(Boolean).pop() ?? hit };
  if (folder && file.startsWith(folder.endsWith("/") ? folder : folder + "/")) return { root: folder, vault: null };
  return { root: dir(file), vault: null };
}

// The folders from the file's up to the filesystem root (or the home), nearest first, where a
// vault marker could sit.
export function upFrom(file, home) {
  const out = [];
  let d = dir(file);
  for (;;) {
    out.push(d);
    if (d === "/" || d === home) break;
    d = dir(d);
  }
  return out;
}

// True when `path` is `root` or under it (both real, absolute paths).
export const inside = (path, root) => Boolean(path && root) && (path === root || path.startsWith(root.endsWith("/") ? root : root + "/"));

// The doc's path as the header shows it: relative to the root when inside it.
export const shown = (file, root) => root && file.startsWith(root.endsWith("/") ? root : root + "/") ? file.slice(root.replace(/\/$/, "").length + 1) : file;

// A folder for people to read: the home written as ~.
export function tilde(path, home) {
  const h = (home ?? "").replace(/\/$/, "");
  return h && (path === h || path.startsWith(h + "/")) ? "~" + path.slice(h.length) : path;
}

// A doc is a plan when it sits in a plans folder or says so in its front matter.
export function isPlan(file, markdown) {
  if (/(^|\/)plans?\//i.test(file) || /(^|[-_./])plan[-_.]/i.test(file.split("/").pop() ?? "")) return true;
  const fm = /^---\n([\s\S]*?)\n---/.exec(markdown ?? "");
  return Boolean(fm && /^(type|kind|status):\s*["']?(plan|draft|proposed)["']?\s*$/im.test(fm[1]));
}

// The agent a doc belongs to, as {terminal, name, status}, or null.
export function agentOf(agents, terminal) {
  const a = terminal ? agents.find((x) => x.address === terminal) : null;
  if (!a) return null;
  // A pane's name, else the tab's unless it is only its number, else the terminal title.
  const tab = a.tab_name && !/^\d+$/.test(a.tab_name) ? a.tab_name : null;
  return { terminal: a.address, name: a.pane_name || tab || a.title || a.program?.name || a.address, status: a.status, reason: a.reason ?? null, app: a.app ?? null, since: a.since ?? null };
}

// The same agent in the same state: no turn started or ended between two looks.
export const sameAgent = (a, b) => Boolean(a && b) && a.terminal === b.terminal && a.app === b.app && a.since === b.since && a.status === b.status;

// The agent a doc opened from the tab row ties to: the tab's focused agent, else its first.
export function tabAgent(agents, tab) {
  const inTab = agents.filter((a) => a.tab === tab);
  return (inTab.find((a) => a.focused) ?? inTab[0])?.address ?? null;
}

// Text goes to an agent only while it waits for its next message (idle, or done and not yet
// looked at). A working agent may raise a prompt at any moment and a blocked one shows one:
// the Enter that ends a message would answer it. So this is the whole gate, and it never
// presses a key on a prompt. Returns null when it may send, else why not.
export function sendRefusal(agent) {
  if (!agent) return "The agent this doc came from has ended.";
  if (agent.status === "blocked" || agent.reason) return `${agent.name} is waiting on a prompt. Answer it in its pane first.`;
  if (agent.status === "working") return `${agent.name} is working. Send when it stops.`;
  if (agent.status !== "idle" && agent.status !== "done") return `${agent.name} isn't ready for a message.`;
  return null;
}

// Text a doc puts into a message goes into an agent's terminal as a paste: drop control bytes
// (an ESC could end the paste and type keys), DEL, C1 and invisible or direction-changing marks.
// Tag characters (U+E0000 to U+E007F) go too: they can hide words a model reads.
export const clean = (text) => String(text ?? "").replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u061c\u180e\u200b-\u200f\u2028-\u202e\u2060-\u2069\u3164\ufeff\u{e0000}-\u{e007f}]/gu, "");

// One line, quoted: a selection's lines each start with "> ".
const quote = (text) => text.trim().split("\n").map((l) => `> ${l}`.trimEnd()).join("\n");

// The message a comment sends: the doc, the highlighted words, then the comment.
export function commentMessage(path, highlight, comment) {
  path = clean(path); highlight = highlight == null ? highlight : clean(highlight);
  const c = clean(comment).trim();
  if (!c) return null;
  return highlight && highlight.trim() ? `Comment on ${path}:\n${quote(highlight)}\n\n${c}` : `Comment on ${path}:\n\n${c}`;
}

// The message Approve plan sends: a plain chat message, never an answer to a harness prompt.
export const approveMessage = (path) => `Plan approved: ${clean(path)}. Go ahead.`;

// The docs a list command found, [{ time, file }] with `time` in seconds, newest first: one "<mtime> <path>" per line.
export function recentDocs(stdout, limit = 40) {
  return stdout.split("\n").filter(Boolean).map((row) => {
    const at = row.indexOf(" ");
    return { time: Number(row.slice(0, at)), file: row.slice(at + 1) };
  }).filter((r) => Number.isFinite(r.time) && DOC.test(r.file)).sort((a, b) => b.time - a.time).slice(0, limit);
}

// Tabs: the docs open in one pane, as absolute paths, and which one shows. `where` is "here"
// (the shown tab now holds the file) or "new" (a tab of its own, or the one that already holds
// it). Past `max` tabs the oldest other than the new one closes (the pane saved the shown one
// before calling). Pure, so the pane and tests agree.
export const MAX_TABS = 8;
// A `pinned` tab (the session's journal) is never replaced or closed by the cap.
export function placeTab(tabs, active, file, where, max = MAX_TABS, pinned = null) {
  const next = tabs.slice();
  const have = next.indexOf(file);
  if (have > -1) return { tabs: next, active: have };
  if (where === "here" && active >= 0 && active < next.length && next[active] !== pinned) { next[active] = file; return { tabs: next, active }; }
  next.push(file);
  let at = next.length - 1;
  while (next.length > max) {
    const drop = next.findIndex((f, i) => i !== at && f !== pinned);
    if (drop < 0) break;
    next.splice(drop, 1); if (drop < at) at--;
  }
  return { tabs: next, active: at };
}

// The journal a Claude Code session keeps (the cadence journaling skill), from the transcript path
// its terminal's `transcript_path` label names: `<config>/projects/<folder>/<session>.jsonl` gives
// `<home>/.local/state/cadence/sessions/<session>/journal.md`, then `<config>/cadence/sessions/<session>/journal.md`
// (the old path, for journals not moved yet; it can go after 2027-03-31). A machine that points
// `CADENCE_STATE_HOME` (other than `~/.local/state/cadence`) or `XDG_STATE_HOME` (other than `~/.local/state`)
// elsewhere keeps its journal there, and the tab is then not shown. The label is any process's text, so a path that
// isn't absolute, climbs with "..", or doesn't end in a session id under `projects/` gives [].
// The Timeline pane's `sessionOf` checks, for POSIX paths only (macOS and Linux, where Claude
// Code and this pane's agents run); mods can't import across folders.
export function journalsOf(transcript, home) {
  if (typeof transcript !== "string") return [];
  // Reject control, C1, and direction-changing characters before parsing (preserving one trailing LF).
  if (BAD_PATH_CHAR.test(transcript.replace(/^ +/, "").replace(/\n$/, ""))) return [];
  const path = transcript.trim();
  if (!path.startsWith("/") || path.includes("\n") || BAD_PATH_CHAR.test(path)) return [];
  const parts = path.split("/");
  if (parts.includes("..") || parts.length < 5 || parts.at(-3) !== "projects" || !parts.at(-2)) return [];
  const m = /^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})\.jsonl$/.exec(parts.at(-1));
  if (!m) return [];
  const old = `${parts.slice(0, -3).join("/")}/cadence/sessions/${m[1]}/journal.md`;
  // A home from another machine is untrusted text: no control or direction-changing characters, bounded length.
  if (typeof home !== "string" || home.length > 1024 || BAD_PATH_CHAR.test(home)) return [old];
  const base = home.replace(/\/+$/, "");
  if (!base.startsWith("/") || base.includes("\n") || base.split("/").includes("..")) return [old];
  return [`${base}/.local/state/cadence/sessions/${m[1]}/journal.md`, old];
}

// Puts the journal first among the tabs (once), keeping the shown tab shown.
export function withJournal(tabs, active, journal, max = MAX_TABS) {
  if (!journal || tabs[0] === journal) return { tabs, active };
  const rest = tabs.filter((f) => f !== journal);
  const shownFile = tabs[active];
  const next = [journal, ...rest];
  // Over the cap, the oldest tab that isn't shown closes.
  while (next.length > max) { const drop = next.findIndex((f, i) => i > 0 && f !== shownFile); if (drop < 0) break; next.splice(drop, 1); }
  return { tabs: next, active: shownFile === undefined ? -1 : next.indexOf(shownFile) };
}

// Closing tab `i`: the tab to its right shows next, else the one to its left; -1 when none is left.
export function dropTab(tabs, active, i) {
  if (i < 0 || i >= tabs.length) return { tabs, active };
  const next = tabs.filter((_f, j) => j !== i);
  if (!next.length) return { tabs: next, active: -1 };
  if (i < active) return { tabs: next, active: active - 1 };
  if (i > active) return { tabs: next, active };
  return { tabs: next, active: Math.min(i, next.length - 1) };
}

// What Read draws, from the doc's text: front matter lifted out as properties (shown as chips
// above the doc), Obsidian callouts (`> [!note] Title`) given a bold title line, and `==marked==`
// text as a highlight (`<mark>`, which the view draws). Fenced code and code spans keep their text.
const CALLOUT_ICONS = { note: "ⓘ", info: "ⓘ", abstract: "≡", summary: "≡", tldr: "≡", todo: "☐", tip: "✦", hint: "✦", important: "!",
  success: "✓", check: "✓", done: "✓", question: "?", help: "?", faq: "?", warning: "⚠", caution: "⚠", attention: "⚠",
  failure: "✕", fail: "✕", missing: "✕", danger: "⚠", error: "✕", bug: "✕", example: "▸", quote: "❝", cite: "❝" };
export const MAX_PROPS = 8;
export function forReading(markdown) {
  let lines = markdown.replace(/\r\n?/g, "\n").split("\n");
  const props = [];
  if (lines[0] === "---") {
    const end = lines.indexOf("---", 1);
    if (end > 0) {
      for (const line of lines.slice(1, end)) {
        const m = /^([A-Za-z0-9_][\w.-]*):\s*(.*?)\s*$/.exec(line);
        if (!m || !m[2] || props.length >= MAX_PROPS) continue;
        const value = m[2].replace(/^(["'])(.*)\1$/, "$2");
        props.push({ key: m[1], value: value.length > 60 ? value.slice(0, 59) + "…" : value });
      }
      lines = lines.slice(end + 1);
    }
  }
  let fence = null;
  const out = [];
  for (const line of lines) {
    const f = /^\s{0,3}(`{3,}|~{3,})/.exec(line);
    if (f) { if (!fence) fence = f[1][0]; else if (f[1][0] === fence) fence = null; out.push(line); continue; }
    if (fence) { out.push(line); continue; }
    const c = /^(\s{0,3}>\s?)\[!([A-Za-z-]+)\][+-]?\s*(.*)$/.exec(line);
    if (c) {
      const type = c[2].toLowerCase();
      const title = c[3].trim() || type[0].toUpperCase() + type.slice(1);
      out.push(`${c[1]}**${CALLOUT_ICONS[type] ?? "ⓘ"} ${title}**`, c[1].trimEnd());
      continue;
    }
    // An indented code line, and code spans and link addresses in a line, keep their `==`.
    if (/^( {4}|\t)/.test(line) && !/^\s*([-*+]|\d+[.)])\s/.test(line)) { out.push(line); continue; }
    out.push(line.split(/(`[^`]*`|\]\([^)]*\))/).map((part, i) => i % 2 ? part : part.replace(/==(?=\S)([^=\n]*?\S)==/g, "<mark>$1</mark>")).join(""));
  }
  return { text: out.join("\n"), props };
}

// Mermaid diagrams. Read shows each ```mermaid block as the drawing the app makes of it
// (`mermaidSvg`), as an inline SVG image; a block that didn't draw keeps its text and says why.
// Fences open and close as `forReading` and `withWikilinks` read them (a fence line of the same
// character closes), so all three agree on which lines are code.
export const DIAGRAM_ALT = "Mermaid diagram";
export const MAX_DIAGRAMS = 32;
function fences(lines, each) {
  let open = null; // { char, start, mermaid }
  lines.forEach((line, i) => {
    const f = /^\s{0,3}(`{3,}|~{3,})\s*([^\s`]*)/.exec(line);
    if (!open) {
      if (f) open = { char: f[1][0], start: i, mermaid: f[2].toLowerCase() === "mermaid" };
      return;
    }
    if (f && f[1][0] === open.char) {
      if (open.mermaid) each(open.start, i, lines.slice(open.start + 1, i).join("\n"));
      open = null;
    }
  });
}
export function mermaidBlocks(markdown) {
  const found = [];
  fences(markdown.split("\n"), (_s, _e, source) => { if (source.trim()) found.push(source); });
  return found;
}
// `drawn(source)` gives `{url}` (draw it), `{error}` (keep the text, say why) or nothing (keep).
function swapsIn(lines, drawn) {
  const swaps = [];
  fences(lines, (start, end, source) => {
    const d = source.trim() ? drawn(source) : null;
    if (d?.url) swaps.push([start, end, [`![${DIAGRAM_ALT}](${d.url})`]]);
    else if (d?.error) swaps.push([start, end, [...lines.slice(start, end + 1), "", `*⚠ Diagram didn't draw: ${mdText(d.error)}. Showing the text.*`]]);
  });
  return swaps;
}
export function withDiagrams(markdown, drawn) {
  const lines = markdown.split("\n");
  for (const [start, end, put] of swapsIn(lines, drawn).reverse()) lines.splice(start, end - start + 1, ...put);
  return lines.join("\n");
}
// The blocks withDiagrams changes, as { from, to, by, image }: offsets into `markdown`, how much
// longer the text gets there, and whether a drawing took the block's place.
export function diagramSwaps(markdown, drawn) {
  const lines = markdown.split("\n"), starts = [];
  let at = 0;
  for (const line of lines) { starts.push(at); at += line.length + 1; }
  return swapsIn(lines, drawn).map(([start, end, put]) => {
    const from = starts[start], to = starts[end] + lines[end].length;
    return { from, to, by: put.join("\n").length - (to - from), image: put.length === 1 };
  });
}
// The drawn images back to their mermaid blocks: what Copy as markdown gives for a highlighted part.
export function withoutDiagrams(markdown, sourceOf) {
  return markdown.replace(new RegExp(String.raw`!\[${DIAGRAM_ALT}\]\((data:image\/svg\+xml[^)\s]*)\)`, "g"),
    (all, url) => { const s = sourceOf(url); return s == null ? all : "```mermaid\n" + s + "\n```"; });
}
const mdText = (s) => String(s).split("\n")[0].slice(0, 160).replace(/[\\`*_[\]<>]/g, "\\$&").replace(/\.$/, "");
// An SVG as a data URL a markdown image can hold: `(`, `)` and the rest percent-encoded.
export function svgDataUrl(svg) {
  return "data:image/svg+xml;utf8," + encodeURIComponent(svg).replace(/[!'()*]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());
}
// The colors a diagram is drawn in, from the theme: dark when the surface is dark.
export function diagramColors(t, font) {
  const c = { dark: isDark(t), fill: t.raised ?? t.surface, border: t.accent, line: t.dim, text: t.foreground, background: t.surface };
  if (font) c.font = font;
  for (const k of Object.keys(c)) if (c[k] == null) delete c[k];
  return c;
}

// Whether the theme's page is dark; one that can't be read counts as light.
export function isDark(t) {
  const hex = /^#([0-9a-f]{6})/i.exec(t.surface ?? "");
  return Boolean(hex) && [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16)).reduce((a, c, i) => a + c * [0.299, 0.587, 0.114][i], 0) / 255 < 0.5;
}

// The pane's layout by its width (CAM-3211): "narrow" folds the rail into a menu and the toolbar
// into two menus, "medium" opens the rail over the text, "wide" docks it and caps the line length.
// A layout changes only once the width is HYSTERESIS past a cut, so dragging a divider near one
// doesn't flip layouts every pixel. An unknown width keeps the last layout (wide at first).
export const WIDTH_CUTS = Object.freeze({ medium: 560, wide: 900, split: 720 });
const HYSTERESIS = 8;
const LAYOUTS = ["narrow", "medium", "wide"];
export function widthLayout(width, prev) {
  if (!Number.isFinite(width) || width <= 0) return LAYOUTS.includes(prev) ? prev : "wide";
  const at = LAYOUTS.indexOf(prev);
  // At or above the cut into layout `i`: easier to stay than to arrive.
  const reaches = (cut, i) => width >= (at >= i ? cut - HYSTERESIS : cut + HYSTERESIS);
  return reaches(WIDTH_CUTS.wide, 2) ? "wide" : reaches(WIDTH_CUTS.medium, 1) ? "medium" : "narrow";
}
// Whether Split (editor and drawing side by side) has room: each half needs about 360 px.
export function splitFits(width, prev = true) {
  if (!Number.isFinite(width) || width <= 0) return prev;
  return width >= (prev ? WIDTH_CUTS.split - HYSTERESIS : WIDTH_CUTS.split + HYSTERESIS);
}

// Where the line at `offset` of `before` is in `after`, the same doc drawn again: the reader's place
// when text came in or went above it. A line that is there twice, or changed, goes by the nearest
// one that is there once in both.
export function movedPlace(before, after, offset) {
  if (before === after) return offset;
  // The block must be the same to its end, and the line after it: text put in above often begins
  // like it does (a heading of the same name, a table with the same columns).
  const past = /\n[ \t\r]*\n\s*[^\n]*\n?/g;
  past.lastIndex = offset;
  const end = past.exec(before) ? past.lastIndex : before.length;
  if (before.slice(0, end) === after.slice(0, end)) return offset;
  // By pieces first: drawings make the text megabytes long, and a step has 500 ms.
  const n = Math.min(before.length, after.length), from = (s, k, size) => s.slice(s.length - k - size, s.length - k);
  let tail = 0;
  for (const size of [65536, 4096, 256, 16, 1]) while (tail + size <= n && from(before, tail, size) === from(after, tail, size)) tail += size;
  if (offset >= before.length - tail) return offset + after.length - before.length;
  const a = before.split("\n"), b = after.split("\n"), starts = [];
  let line = 0;
  for (let at = 0, i = 0; i < b.length; i++) { starts.push(at); at += b[i].length + 1; }
  for (let at = 0; line < a.length - 1 && at + a[line].length < offset; line++) at += a[line].length + 1;
  const once = (list) => { const at = new Map(); list.forEach((x, i) => { if (x.length < 4000 && x.trim()) at.set(x, at.has(x) ? -1 : i); }); return at; };
  const inA = once(a), inB = once(b);
  for (let d = 0; d < a.length; d++) for (const i of d ? [line + d, line - d] : [line]) {
    if (i < 0 || i >= a.length || inA.get(a[i]) !== i) continue;
    const j = inB.get(a[i]) ?? -1;
    if (j < 0) continue;
    const to = Math.max(0, Math.min(j - (i - line), b.length - 1));
    return starts[to] + b[to].length - b[to].trimStart().length; // a block starts after its indent
  }
  return Math.min(offset, after.length); // nothing of it is left
}

// Any text on the shelf is an agent's, maybe from another machine. However it is opened, it is drawn untrusted.
export const onShelf = (file) => typeof file === "string" && /\/astrolabe\/folio\//i.test(normal(file));
