// FORK(astrolabe-doc): markdown to HTML for the Doc pane's Copy menu. Pure, no dependencies, so
// it is tested in bun. It covers what the docs here use (headings, paragraphs, lists and task
// lists, quotes, fenced code, tables, rules, emphasis, code, links, images, ==marks==, wikilinks)
// and escapes everything else: raw HTML in the doc comes out as text, never as markup. An image
// may be one of the pane's own drawings (a Mermaid diagram as an inline SVG); no other data image.

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;").replace(/'/g, "&#39;");
// Only web and mail addresses, and relative paths, become links; anything else stays text.
const safeUrl = (u) => (/^(https?:|mailto:|#|\/|\.{0,2}\/|[\w.-]+(\/|$|#))/i.test(u) && !/^javascript:/i.test(u) ? u : null);
const URL_PART = String.raw`((?:[^()\s]|\([^()\s]*\))+)(?:\s+"[^"]*")?`;

// Inline markup. Code spans, links, images and bare addresses are cut out first and put back
// last, so the emphasis passes never reach inside a tag or an address (`__init__.py`).
// Which data images are the pane's own drawings: set by `toHtml` for one conversion.
let drawing = () => false;
export function inline(text) {
  const held = [];
  const hold = (html) => `\u0000${held.push(html) - 1}\u0000`;
  let s = String(text).replace(/\u0000/g, "");
  s = s.replace(/`([^`\n]+)`/g, (_m, c) => hold(`<code>${esc(c)}</code>`));
  s = s.replace(new RegExp(String.raw`!\[([^\]\n]*)\]\(` + URL_PART + String.raw`\)`, "g"), (m, alt, url) => {
    const raw = url.replace(/^<|>$/g, "");
    // An image may also be a drawing the pane made (a Mermaid diagram, `drawing(url)` says): an
    // inline SVG, which an <img> shows without running anything in it. A data image the doc
    // wrote itself stays text.
    const u = /^data:/i.test(raw) ? (drawing(raw) ? raw : null) : safeUrl(raw);
    return u ? hold(`<img src="${esc(u)}" alt="${esc(alt)}">`) : m;
  });
  s = s.replace(new RegExp(String.raw`\[([^\]\n]+)\]\(` + URL_PART + String.raw`\)`, "g"), (_m, label, url) => {
    const u = safeUrl(url.replace(/^<|>$/g, ""));
    return u ? `${hold(`<a href="${esc(u)}">`)}${label}${hold("</a>")}` : label;
  });
  s = s.replace(/!?\[\[([^\]|\n]+)\|([^\]\n]+)\]\]/g, "$2").replace(/!?\[\[([^\]\n]+)\]\]/g, "$1");
  s = s.replace(/(^|[\s(])(https?:\/\/[^\s<>)"\u0000]+)/g, (_m, pre, url) => `${pre}${hold(`<a href="${esc(url)}">${esc(url)}</a>`)}`);
  s = esc(s);
  s = s.replace(/(\*\*|__)(?=\S)([^\n]*?\S)\1/g, "<strong>$2</strong>");
  s = s.replace(/(^|[^*\w])\*(?=\S)([^*\n]*?\S)\*(?!\*)/g, "$1<em>$2</em>").replace(/(^|[^_\w])_(?=\S)([^_\n]*?\S)_(?!\w)/g, "$1<em>$2</em>");
  s = s.replace(/~~(?=\S)([^\n]*?\S)~~/g, "<del>$1</del>");
  s = s.replace(/==(?=\S)([^=\n]*?\S)==/g, "<mark>$1</mark>");
  return s.replace(/\u0000(\d+)\u0000/g, (_m, i) => held[Number(i)]);
}

// A table row's cells: a `\|` or a pipe inside a code span stays in its cell.
function cells(row) {
  const out = [];
  let cell = "", code = false;
  const r = row.trim().replace(/^\|/, "");
  for (let i = 0; i < r.length; i++) {
    const c = r[i];
    if (c === "\\" && r[i + 1] === "|") { cell += "|"; i++; continue; }
    if (c === "`") code = !code;
    if (c === "|" && !code) { out.push(cell.trim()); cell = ""; continue; }
    cell += c;
  }
  if (cell.trim()) out.push(cell.trim());
  return out;
}
const isRule = (line) => /^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line);
const LIST = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/;

// A whole doc (or a part of one) as an HTML fragment. Front matter is left out.
// `isDrawing(url)` names the data images to keep (the pane's diagrams); every other one is text.
export function toHtml(markdown, isDrawing = () => false) {
  let lines = String(markdown ?? "").replace(/\r\n?/g, "\n").split("\n");
  if (lines[0] === "---") { const end = lines.indexOf("---", 1); if (end > 0) lines = lines.slice(end + 1); }
  drawing = isDrawing;
  try { return blocks(lines).join("\n"); } finally { drawing = () => false; }
}

function blocks(lines) {
  const out = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) { i++; continue; }
    const fence = /^\s{0,3}(`{3,}|~{3,})\s*([\w+-]*)/.exec(line);
    if (fence) {
      const body = [];
      for (i++; i < lines.length && !lines[i].trimStart().startsWith(fence[1]); i++) body.push(lines[i]);
      i++;
      out.push(`<pre><code${fence[2] ? ` class="language-${esc(fence[2])}"` : ""}>${esc(body.join("\n"))}</code></pre>`);
      continue;
    }
    const h = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line);
    if (h) { out.push(`<h${h[1].length}>${inline(h[2])}</h${h[1].length}>`); i++; continue; }
    if (isRule(line)) { out.push("<hr>"); i++; continue; }
    if (/^\s{0,3}>/.test(line)) {
      const inner = [];
      for (; i < lines.length && /^\s{0,3}>/.test(lines[i]); i++) inner.push(lines[i].replace(/^\s{0,3}>\s?/, ""));
      const c = /^\[!([A-Za-z-]+)\][+-]?\s*(.*)$/.exec(inner[0] ?? "");
      if (c) inner[0] = `**${c[2].trim() || c[1][0].toUpperCase() + c[1].slice(1).toLowerCase()}**\n`;
      out.push(`<blockquote>${blocks(inner.join("\n").split("\n")).join("\n")}</blockquote>`);
      continue;
    }
    if (line.includes("|") && i + 1 < lines.length && /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(lines[i + 1])) {
      const head = cells(line);
      const rows = [];
      for (i += 2; i < lines.length && lines[i].includes("|") && lines[i].trim(); i++) rows.push(cells(lines[i]));
      out.push(`<table><thead><tr>${head.map((c) => `<th>${inline(c)}</th>`).join("")}</tr></thead><tbody>${
        rows.map((r) => `<tr>${head.map((_h, j) => `<td>${inline(r[j] ?? "")}</td>`).join("")}</tr>`).join("")}</tbody></table>`);
      continue;
    }
    if (LIST.test(line)) { i = list(lines, i, out); continue; }
    const para = [];
    for (; i < lines.length && lines[i].trim() && !LIST.test(lines[i]) && !/^\s{0,3}(#{1,6}\s|>|`{3,}|~{3,})/.test(lines[i]) && !isRule(lines[i]); i++) para.push(lines[i].trim());
    out.push(`<p>${para.map(inline).join("<br>\n")}</p>`);
  }
  return out;
}

// One list, and the lists nested in it by indent. Returns the line after it.
function list(lines, i, out) {
  const first = LIST.exec(lines[i]);
  const indent = first[1].length;
  const ordered = /\d/.test(first[2]);
  const items = [];
  while (i < lines.length) {
    const m = LIST.exec(lines[i]);
    if (!m || m[1].length < indent) break;
    if (m[1].length > indent) { const nested = []; i = list(lines, i, nested); items[items.length - 1] += nested.join(""); continue; }
    if (/\d/.test(m[2]) !== ordered) break;
    const task = /^\[([ xX])\]\s+(.*)$/.exec(m[3]);
    items.push(task ? `<input type="checkbox" disabled${task[1] === " " ? "" : " checked"}> ${inline(task[2])}` : inline(m[3]));
    for (i++; i < lines.length && lines[i].trim() && !LIST.test(lines[i]) && /^\s+/.test(lines[i]); i++) items[items.length - 1] += " " + inline(lines[i].trim());
    if (i < lines.length && !lines[i].trim() && i + 1 < lines.length && LIST.exec(lines[i + 1])?.[1].length >= indent) i++;
  }
  const tag = ordered ? "ol" : "ul";
  out.push(`<${tag}>${items.map((x) => `<li>${x}</li>`).join("")}</${tag}>`);
  return i;
}
