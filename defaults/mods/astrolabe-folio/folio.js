// FORK(astrolabe-folio): pure helpers for the Study Folio shelf mod.
// No `herdr` import so bun tests import and verify this directly.

export const FOLIO_KINDS = Object.freeze(["all", "brief", "walkthrough", "table", "diagram", "proposal", "note"]);
export const VALID_ID = /^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$/;
export const VALID_NODE_ID = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const VALID_KINDS = new Set(FOLIO_KINDS.slice(1));

export function isValidFolioId(id) {
  return typeof id === "string" && VALID_ID.test(id);
}

export function cleanText(raw, max = 200) {
  if (typeof raw !== "string") return "";
  const stripped = raw.replace(/[\p{Cc}\p{Cf}\u2028\u2029]+/gu, " ").replace(/\s+/g, " ").trim();
  return Array.from(stripped).slice(0, max).join("");
}

export function normalizeItem(raw) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  if (!isValidFolioId(raw.id)) return null;
  const kind = typeof raw.kind === "string" && VALID_KINDS.has(raw.kind) ? raw.kind : "note";
  const title = cleanText(raw.title, 200);
  if (!title) return null;
  const version = Number.isInteger(raw.version) && raw.version > 0 ? raw.version : 1;
  const updatedAtMs = Number.isFinite(raw.updatedAtMs) && raw.updatedAtMs >= 0 ? raw.updatedAtMs : 0;
  const nodeId = typeof raw.nodeId === "string" && VALID_NODE_ID.test(raw.nodeId) ? raw.nodeId : "local";
  return {
    id: raw.id,
    kind,
    title,
    summary: cleanText(raw.summary, 500),
    room: cleanText(raw.room, 128),
    version,
    updatedAtMs,
    nodeId,
    bodyFile: `${raw.id}.md`,
  };
}

export function parseIndex(rawText) {
  if (typeof rawText !== "string" || !rawText.trim()) return [];
  let parsed;
  try {
    parsed = JSON.parse(rawText);
  } catch {
    return [];
  }
  const list = Array.isArray(parsed?.items) ? parsed.items : [];
  const seen = new Set();
  const out = [];
  for (const raw of list.slice(0, 200)) {
    const item = normalizeItem(raw);
    if (!item || seen.has(item.id)) continue;
    seen.add(item.id);
    out.push(item);
  }
  out.sort((a, b) => b.updatedAtMs - a.updatedAtMs || a.id.localeCompare(b.id));
  return out;
}

export function filterItems(items, kind = "all", query = "") {
  const q = String(query ?? "").trim().toLowerCase();
  return (Array.isArray(items) ? items : []).filter((it) => {
    if (kind && kind !== "all" && it.kind !== kind) return false;
    if (!q) return true;
    return [it.title, it.summary, it.room, it.id, it.nodeId, it.kind].some((f) => String(f ?? "").toLowerCase().includes(q));
  });
}

// Neutralize all markdown image markers (inline, reference, escaped, file://, angle-bracket)
// by inserting a word joiner between `!` and `[` (mirroring `astrolabe-doc`).
// Pair with `.raw_html(false)` on `TextView.markdown` so raw HTML never renders.
export function sanitizePreviewMarkdown(md) {
  if (typeof md !== "string") return "";
  return md.replace(/!(?=\[)/g, "!\u2060");
}

export function openInDocArgs(folioDir, id, direction = "right") {
  if (!isValidFolioId(id)) return null;
  const dir = direction === "down" ? "down" : "right";
  const base = String(folioDir ?? "").replace(/\/+$/, "");
  if (!base.startsWith("/")) return null;
  return {
    direction: dir,
    mod: "astrolabe-doc",
    props: {
      file: `${base}/${id}.md`,
      untrusted: true,
    },
  };
}

export function parseOpenRequest(rawText, lastSeq = 0) {
  if (typeof rawText !== "string" || !rawText.trim()) return null;
  let parsed;
  try {
    parsed = JSON.parse(rawText);
  } catch {
    return null;
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
  if (!isValidFolioId(parsed.id)) return null;
  if (!Number.isSafeInteger(parsed.seq) || parsed.seq <= 0) return null;
  const seen = Number.isSafeInteger(lastSeq) && lastSeq > 0 ? lastSeq : 0;
  if (parsed.seq <= seen) return null;
  return { id: parsed.id, seq: parsed.seq };
}
