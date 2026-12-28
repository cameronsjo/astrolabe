// FORK(custom-look): what a color picked in Settings changes in a theme's file. Nothing here draws or reads.

/** The colors Settings offers. `key` is the one shown; `also` are those that follow it where the theme
 *  has them the same color. */
export const SWATCHES = [
  { title: "Panes", key: "background", also: ["surface"] },
  { title: "Sidebar", key: "chrome", also: ["canvas"] },
  { title: "Cards", key: "raised", also: ["popover"] },
  { title: "Text", key: "foreground", also: ["terminal_foreground", "cursor", "solid"] },
  { title: "Quiet text", key: "dim", also: ["idle", "unknown"] },
  { title: "Needs you", key: "needs_fill", also: ["needs", "accent"] },
  { title: "Accent", key: "accent", also: [], shows: (c) => !c.needs_fill },
  { title: "Project 1", key: "hue1", also: [] },
  { title: "Project 2", key: "hue2", also: [] },
  { title: "Project 3", key: "hue3", also: [] },
].map((swatch) => ({ shows: (c) => Boolean(c[swatch.key]), ...swatch }));

// These stand at the top of a theme's file, under these names; every other color is in its `colors`.
const TOP = { background: "background", terminal_foreground: "foreground", cursor: "cursor", selection: "selection" };

const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const toHex = (parts) => `#${parts.map((n) => Math.round(Math.max(0, Math.min(255, n))).toString(16).padStart(2, "0")).join("")}`;
const brightness = (hex) => { const [r, g, b] = rgb(hex); return (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255; };

export const isHex = (text) => /^#[0-9a-f]{6}$/i.test(text.trim());
/** As the app tells a light theme from a dark one, by its background (`is_light` in src/settings.rs). */
export const isLight = (hex) => brightness(hex) > 0.5;

/** The theme a copy was made from, by its name. */
export const shippedName = (name) => name.replace(/-custom(-\d+)?$/, "");

/** A theme's file from its colors as the app gives them, for a built-in one that has none. */
export function themeText(c) {
  return { background: c.background, foreground: c.terminal_foreground, selection: c.selection, cursor: c.cursor,
    ansi: Array.from({ length: 16 }, (_, i) => c[`ansi${i}`]),
    // Its status colors are its own, not worked out from the sixteen.
    colors: { working: c.working, blocked: c.blocked, done: c.done } };
}

/** `file` with one color changed. baseFile, colors: the theme it is a copy of, as a file and as the app
 *  resolves it. hex: the new color, or null for the theme's own. */
export function recolor(file, baseFile, colors, { key, also }, hex) {
  const next = { ...file, colors: { ...file.colors } };
  const put = (name, value) => {
    const top = Object.hasOwn(TOP, name);
    const from = top ? baseFile[TOP[name]] : baseFile.colors?.[name];
    const map = top ? next : next.colors;
    const to = value ?? from;
    if (to === undefined) delete map[top ? TOP[name] : name];
    else map[top ? TOP[name] : name] = to;
  };
  put(key, hex);
  for (const name of also) if (colors[name] === colors[key]) put(name, hex);
  if (key === "needs_fill") {
    // The mark is a darker shade of the button on paper, and stays one. The button's words stay readable.
    if (colors.needs && colors.needs !== colors.needs_fill)
      put("needs", hex && toHex(rgb(hex).map((n) => n * (brightness(colors.needs) / brightness(colors.needs_fill)))));
    const ink = (on) => (brightness(on) > 0.45 ? "#241c08" : "#ffffff");
    put("needs_ink", hex && ink(hex));
    if (colors.accent === colors.needs_fill) put("accent_foreground", hex && ink(hex));
  }
  // A theme without `colors` gets none, so its copy is the same as it again after a reset.
  if (!baseFile.colors && !Object.keys(next.colors).length) delete next.colors;
  return next;
}

/** Hue 0..360, saturation and value 0..1. */
export function toHsv(hex) {
  const [r, g, b] = rgb(hex).map((n) => n / 255), max = Math.max(r, g, b), d = max - Math.min(r, g, b);
  const h = !d ? 0 : max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [h * 60, max ? d / max : 0, max];
}

export function fromHsv([h, s, v]) {
  const at = (n) => { const k = (n + h / 60) % 6; return 255 * (v - v * s * Math.max(0, Math.min(k, 4 - k, 1))); };
  return toHex([at(5), at(3), at(1)]);
}
