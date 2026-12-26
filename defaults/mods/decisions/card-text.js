// FORK(decisions): how a card's text is drawn. A card's `context` (and the slate's `intro`) is
// Markdown: bold, bullets, code, links, ```mermaid diagrams. The first paragraph of a context
// with more than one is the card's lead, drawn with an accent edge. A `>` quote folds into one
// row the person can open. No `herdr` import, so scripts/fork/decisions.test.ts runs it under Bun.

export const DIAGRAM_ALT = "Mermaid diagram";
export const MAX_DIAGRAMS = 8;
const QUOTE = /^\s{0,3}>/;
// A fence opener, CommonMark's way: 3+ backticks (no backtick in its info) or 3+ tildes.
function opener(line) {
  const m = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
  if (!m || (m[1][0] === "`" && m[2].includes("`"))) return null;
  return { char: m[1][0], len: m[1].length, info: m[2].trim().split(/\s+/)[0].toLowerCase() };
}
// Closes `open` only with the same character, at least as long, and nothing after it.
const closes = (line, open) => new RegExp(`^ {0,3}\\${open.char}{${open.len},}\\s*$`).test(line);

/**
 * Card text as the pane draws it, in order: `lead` (the first paragraph, when more follow),
 * `md` (Markdown, which may hold mermaid fences), and `quote` (a run of `>` lines, its markers
 * stripped). Fenced code is never split, so a `>` inside a fence stays code.
 */
export function cardParts(text, { lead = true } = {}) {
  const lines = String(text ?? "").replace(/\r\n?/g, "\n").split("\n");
  const parts = [];
  let buf = [], kind = "md", fence = null;
  const flush = () => {
    const body = buf.join("\n").replace(/^\n+|\n+$/g, "");
    if (body) parts.push({ kind, text: body });
    buf = [];
  };
  for (const line of lines) {
    if (fence) {
      buf.push(line);
      if (closes(line, fence)) fence = null;
      continue;
    }
    const quoted = QUOTE.test(line);
    if (quoted !== (kind === "quote")) { flush(); kind = quoted ? "quote" : "md"; }
    if (quoted) { buf.push(line.replace(/^\s{0,3}>\s?/, "")); continue; }
    fence = opener(line);
    buf.push(line);
  }
  flush();
  // The lead: a plain first paragraph (not a list, heading, fence, table or quote), and only
  // when something follows it, so a one-paragraph card reads as before.
  if (lead && parts[0]?.kind === "md") {
    // Only the first paragraph break splits; the rest stays as written (a fence's blank lines too).
    const text0 = parts[0].text, brk = /\n[ \t]*\n/.exec(text0);
    const first = brk ? text0.slice(0, brk.index) : text0;
    const rest = brk ? [text0.slice(brk.index + brk[0].length).replace(/^\n+/, "")].filter(Boolean) : [];
    const plain = !/^\s{0,3}([-*+]\s|\d+[.)]\s|#|\|)/.test(first) && !first.split("\n").some(opener);
    if (plain && (rest.length > 0 || parts.length > 1)) {
      parts.splice(0, 1, { kind: "lead", text: first.trim() }, ...(rest.length ? [{ kind: "md", text: rest[0] }] : []));
    }
  }
  return parts;
}

// An ATX heading's text, or null: trims first, then strips a closing `#` run (a space before
// it), so a long run of spaces costs linear time, not quadratic.
function headingText(line) {
  const m = /^ {0,3}#{1,6}(?:[ \t]+(.*))?$/.exec(line.trimEnd());
  if (!m) return null;
  let text = m[1] ?? "";
  // A closing `#` run counts only after a space (or alone); found by hand, not by a regex.
  let end = text.length;
  while (end > 0 && text[end - 1] === "#") end--;
  if (end < text.length && (end === 0 || text[end - 1] === " " || text[end - 1] === "\t")) text = text.slice(0, end);
  text = text.trim();
  return text || null;
}

// A link reference definition on one line: `[label]: target` (CommonMark allows 3 spaces before).
// A footnote (`[^1]: …`) is not one: it would draw once per part.
const REF_DEF = /^ {0,3}\[(?!\^)(?:[^\]\\]|\\.)+\]:[ \t]*\S/;

/**
 * The text's one-line link reference definitions, outside fences, joined. Each card part is drawn
 * as its own Markdown, so a `[docs][1]` in the lead needs the `[1]: …` line from further down;
 * the pane adds these to every part (a definition draws nothing, and the first one wins).
 */
export function linkRefs(text) {
  const defs = [];
  let fence = null;
  // Fences are tracked as cardParts tracks them: only on lines outside a quote.
  for (const line of String(text ?? "").replace(/\r\n?/g, "\n").split("\n")) {
    if (fence) { if (closes(line, fence)) fence = null; continue; }
    if (QUOTE.test(line)) { const inner = line.replace(/^\s{0,3}>\s?/, ""); if (REF_DEF.test(inner)) defs.push(inner.trim()); continue; }
    fence = opener(line);
    if (!fence && REF_DEF.test(line)) defs.push(line.trim());
  }
  return defs.join("\n");
}

/** A quote's fold row: its first words on one line. */
export function quotePreview(text, max = 90) {
  const one = String(text ?? "").replace(/\*\*|`/g, "").replace(/(^|\W)__(\S(?:.*?\S)?)__(?=\W|$)/g, "$1$2").replace(/^[#>\s]+/gm, "").replace(/\s+/g, " ").trim();
  const points = [...one];
  return points.length > max ? `${points.slice(0, max - 1).join("")}…` : one;
}

// Calls `each(start, end, source)` for every ```mermaid fence, by line index (end = closing fence).
function mermaidFences(lines, each) {
  let open = null;
  lines.forEach((line, i) => {
    if (!open) { const o = opener(line); if (o) open = { ...o, start: i }; return; }
    if (closes(line, open)) {
      if (open.info === "mermaid") each(open.start, i, lines.slice(open.start + 1, i).join("\n"));
      open = null;
    }
  });
}

/** The mermaid sources in a piece of card text, in order, once each. */
export function mermaidBlocks(markdown) {
  const found = [];
  mermaidFences(String(markdown ?? "").split("\n"), (_s, _e, source) => { if (source.trim() && !found.includes(source)) found.push(source); });
  return found;
}

/**
 * Card text made safe to hand the Markdown view (which the pane draws with `raw_html(false)`, so
 * HTML shows as text). An image needs `![` side by side; every `!` before a `[` gets a word
 * joiner (U+2060, drawn as nothing) between them, everywhere, code included, so no escape,
 * indent or fence trick turns author text into a picture loaded from the web. Then each mermaid
 * fence that `drawn` has a picture for becomes that picture (the only images a card shows); one
 * that failed keeps its text and says why. `drawn(source)` gives `{url}`, `{error}` or nothing
 * (not drawn yet: shown as code).
 */
export const JOINER = "\u2060";
export function forView(markdown, drawn = () => null) {
  const lines = String(markdown ?? "").split("\n");
  const safe = lines.map((line) => line.replace(/!(?=\[)/g, `!${JOINER}`));
  const swaps = [];
  // Fences are found on the author's lines, so a source matches what mermaidBlocks drew.
  mermaidFences(lines, (start, end, source) => {
    const d = source.trim() ? drawn(source) : null;
    if (d?.url) swaps.push([start, end, [`![${DIAGRAM_ALT}](${d.url})`]]);
    else if (d?.error) swaps.push([start, end, [...safe.slice(start, end + 1), "", `*Diagram didn't draw: ${oneLine(d.error)}. Showing the text.*`]]);
  });
  for (const [start, end, put] of swaps.reverse()) safe.splice(start, end - start + 1, ...put);
  return safe.join("\n");
}
const oneLine = (s) => String(s).split("\n")[0].slice(0, 160).replace(/[\\`*_[\]<>]/g, "\\$&").replace(/\.$/, "");

/** A link a card may open: http(s) only. */
export function openableLink(url) {
  try {
    const u = new URL(String(url));
    return u.protocol === "https:" || u.protocol === "http:" ? u.href : null;
  } catch { return null; }
}

// An SVG as a data URL a Markdown image can hold (as the Doc pane makes them).
export function svgDataUrl(svg) {
  return "data:image/svg+xml;utf8," + encodeURIComponent(svg).replace(/[!'()*]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());
}

// Diagram colors from the theme (as the Doc pane picks them).
export function diagramColors(t) {
  const hex = /^#([0-9a-f]{6})/i.exec(t.surface ?? t.background ?? "");
  const lum = hex ? [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16)).reduce((a, c, i) => a + c * [0.299, 0.587, 0.114][i], 0) / 255 : 1;
  const c = { dark: lum < 0.5, fill: t.raised ?? t.surface, border: t.accent, line: t.dim, text: t.foreground, background: t.surface ?? t.background };
  for (const k of Object.keys(c)) if (c[k] == null) delete c[k];
  return c;
}

/**
 * A compare candidate's shape, for the chips over it: its headings (outside fences, inline marks
 * dropped, at most `max`, each cut to 40 characters) and its word count (fences counted too).
 */
export function outline(markdown, max = 6) {
  const lines = String(markdown ?? "").replace(/\r\n?/g, "\n").split("\n");
  const headings = [];
  let fence = null;
  for (const line of lines) {
    if (fence) { if (closes(line, fence)) fence = null; continue; }
    if ((fence = opener(line))) continue;
    const text = headingText(line);
    if (text !== null && headings.length < max) {
      const h = quotePreview(text.replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/(^|\W)[*_](\S(?:.*?\S)?)[*_](?=\W|$)/g, "$1$2"), 40);
      if (h) headings.push(h);
    }
  }
  const words = String(markdown ?? "").split(/\s+/).filter((w) => /[\p{L}\p{N}]/u.test(w)).length;
  return { headings, words };
}

/**
 * A compare candidate with its headings drawn as bold lines (outside fences), as the browser
 * dashboard draws them: Markdown headings are sized for a document, and in a candidate's narrow
 * column they crowd out the answer. The chips over the candidate still list them.
 */
export function headingsAsBold(markdown) {
  const out = [];
  let fence = null, after = false;
  for (const line of String(markdown ?? "").replace(/\r\n?/g, "\n").split("\n")) {
    // A blank line on each side keeps the bold line its own block, as the heading was.
    if (after && line.trim() !== "") out.push("");
    after = false;
    if (fence) { if (closes(line, fence)) fence = null; out.push(line); continue; }
    if ((fence = opener(line))) { out.push(line); continue; }
    const text = headingText(line);
    if (text === null) { out.push(line); continue; }
    if (out.length && out[out.length - 1].trim() !== "") out.push("");
    out.push(`**${text}**`);
    after = true;
  }
  return out.join("\n");
}
