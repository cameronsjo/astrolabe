// FORK(decisions): how a card's text is drawn. A card's `context` (and the slate's `intro`) is
// Markdown: bold, bullets, code, links, ```mermaid diagrams. The first paragraph of a context
// with more than one is the card's lead, drawn with an accent edge. A `>` quote folds into one
// row the person can open. No `herdr` import, so scripts/fork/decisions.test.ts runs it under Bun.

export const DIAGRAM_ALT = "Mermaid diagram";
export const MAX_DIAGRAMS = 8;
const FENCE = /^\s{0,3}(`{3,}|~{3,})\s*([^\s`]*)/;
const QUOTE = /^\s{0,3}>/;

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
    const f = FENCE.exec(line);
    if (fence) {
      buf.push(line);
      if (f && f[1][0] === fence) fence = null;
      continue;
    }
    const quoted = QUOTE.test(line);
    if (quoted !== (kind === "quote")) { flush(); kind = quoted ? "quote" : "md"; }
    if (quoted) { buf.push(line.replace(/^\s{0,3}>\s?/, "")); continue; }
    if (f) fence = f[1][0];
    buf.push(line);
  }
  flush();
  // The lead: a plain first paragraph (not a list, heading, fence, table or quote), and only
  // when something follows it, so a one-paragraph card reads as before.
  if (lead && parts[0]?.kind === "md") {
    const [first, ...rest] = parts[0].text.split(/\n\s*\n/);
    const plain = !/^\s{0,3}([-*+]\s|\d+[.)]\s|#|`{3}|~{3}|\|)/.test(first);
    if (plain && (rest.length > 0 || parts.length > 1)) {
      parts.splice(0, 1, { kind: "lead", text: first.trim() }, ...(rest.length ? [{ kind: "md", text: rest.join("\n\n") }] : []));
    }
  }
  return parts;
}

/** A quote's fold row: its first words on one line. */
export function quotePreview(text, max = 90) {
  const one = String(text ?? "").replace(/[*_`#>]+/g, "").replace(/\s+/g, " ").trim();
  const points = [...one];
  return points.length > max ? `${points.slice(0, max - 1).join("")}…` : one;
}

// Calls `each(start, end, source)` for every ```mermaid fence, by line index (end = closing fence).
function mermaidFences(lines, each) {
  let open = null;
  lines.forEach((line, i) => {
    const f = FENCE.exec(line);
    if (!open) { if (f) open = { char: f[1][0], start: i, mermaid: f[2].toLowerCase() === "mermaid" }; return; }
    if (f && f[1][0] === open.char) {
      if (open.mermaid) each(open.start, i, lines.slice(open.start + 1, i).join("\n"));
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
 * HTML shows as text): an image the author wrote is shown as its words, so a card never loads a
 * picture from the web. Code (fences, indented blocks, `spans`) keeps its text. Then each mermaid fence that `drawn`
 * has a picture for becomes that picture; one that failed keeps its text and says why.
 * `drawn(source)` gives `{url}`, `{error}` or nothing (not drawn yet: shown as code).
 */
export function forView(markdown, drawn = () => null) {
  const lines = String(markdown ?? "").split("\n");
  let fence = null;
  const safe = lines.map((line) => {
    const f = FENCE.exec(line);
    if (fence) { if (f && f[1][0] === fence) fence = null; return line; }
    if (f) { fence = f[1][0]; return line; }
    if (/^( {4}|\t)/.test(line) && !/^\s*([-*+]|\d+[.)])\s/.test(line)) return line;
    return line.split(/(`[^`]*`)/).map((part, i) => (i % 2 ? part : part.replace(/!\[/g, "\\!["))).join("");
  });
  const swaps = [];
  mermaidFences(safe, (start, end, source) => {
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
