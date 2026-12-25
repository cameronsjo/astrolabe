// FORK(astrolabe-studio): the parts an installed Cadence Studio plugin adds to the ones that ship. Its
// `icons.json` names each part with its family and picture; this pane keeps the pictures as files in the
// app's own folder, the only place a mod can draw from. Pure, tested with board.js.

import { FAMILIES, PARTS, tidy } from "./board.js";

const PLUGIN = /^cadence-studio@/;
const KIND = /^[a-z][a-z0-9-]{0,40}$/;
const FAMILY = { "needs-you": "needs" };
const MOST = 60;
const SHAPE = "g|path|polygon|polyline|line|rect|circle|ellipse";
const ATTRIBUTE = "class|d|points|x|y|x1|y1|x2|y2|cx|cy|r|rx|ry|width|height|transform|opacity|fill|fill-rule|fill-opacity|stroke|stroke-width|stroke-linecap|stroke-linejoin|stroke-dasharray|stroke-opacity|stroke-miterlimit";
const DRAWN = new RegExp(`^(?:</?(?:${SHAPE})(?: (?:${ATTRIBUTE})='[^'<>&:]*')*/?>)+$`);

// Where the plugin's icons are, from Claude Code's installed_plugins.json text; null without it.
export function iconsPath(text) {
  let raw;
  try { raw = JSON.parse(text); } catch { return null; }
  const entry = Object.entries(raw?.plugins ?? {}).find(([name]) => PLUGIN.test(name))?.[1];
  const root = (Array.isArray(entry) ? entry : [entry]).map((e) => e?.installPath).findLast((p) => typeof p === "string" && /^(?:\/|[A-Za-z]:[\\/])/.test(p));
  return root ? `${root}/skills/studio/assets/icons.json` : null;
}

// The parts icons.json has that don't ship, each with its picture as an SVG in one color.
//   → [{ id, label, family, icon, svg }], `icon` where the app draws it from, under `folder`.
export function pluginParts(text, folder) {
  let raw;
  try { raw = JSON.parse(text); } catch { return []; }
  return Object.entries(raw && typeof raw === "object" ? raw : {}).flatMap(([id, v]) => {
    const family = FAMILY[v?.family] ?? v?.family, label = tidy(v?.label, 40);
    if (!KIND.test(id) || !label || !FAMILIES.some((f) => f[0] === family) || PARTS.some((p) => p.id === id) || typeof v.svg !== "string") return [];
    const body = v.svg.replace(/<desc>[^<]*<\/desc>/g, "");
    if (!DRAWN.test(body)) return [];
    const ink = body.replace(/ class='[^']*'/g, "").replace(/var\(--studio-[a-z]+-tile\)/g, "none").replace(/var\(--studio-[a-z]+-fg\)/g, "#000");
    return ink.includes("var(") ? [] : [{ id, label, family, icon: `${folder}/part-${id}.svg`, svg: `<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 96 96'>${ink}</svg>\n` }];
  }).slice(0, MOST);
}
