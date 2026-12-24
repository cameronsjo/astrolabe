// FORK(artificer) FORK(astrolabe-theme): every text color in the fork's two theme pairs has to
// reach 4.5:1 (WCAG AA body text) on every surface it is drawn on.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const TEXT = ["foreground", "muted", "dim", "accent", "working", "blocked", "done", "idle", "unknown"];
const SURFACES = ["surface", "chrome", "canvas", "popover", "raised"];

function luminance(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe("fork theme text contrast", () => {
  for (const name of ["artificer-dark", "artificer-light", "astrolabe-dark", "astrolabe-light"]) {
    const theme = JSON.parse(readFileSync(join(import.meta.dir, "..", "..", "defaults", "themes", `${name}.json`), "utf8"));
    const colors = { ...theme.colors, background: theme.background };
    for (const text of TEXT) {
      test(`${name}: ${text} reads at 4.5:1 on every surface`, () => {
        for (const surface of ["background", ...SURFACES]) {
          const fg = colors[text];
          const bg = colors[surface];
          expect(fg, `${name}.${text}`).toMatch(/^#[0-9a-f]{6}$/i);
          expect(bg, `${name}.${surface}`).toMatch(/^#[0-9a-f]{6}$/i);
          expect(contrast(fg, bg), `${text} on ${surface}`).toBeGreaterThanOrEqual(4.5);
        }
      });
    }
  }
});

// FORK(astrolabe-theme): the colors only this pair names, which the shared parts draw with.
describe("astrolabe look colors", () => {
  for (const name of ["astrolabe-dark", "astrolabe-light"]) {
    const { colors } = JSON.parse(readFileSync(join(import.meta.dir, "..", "..", "defaults", "themes", `${name}.json`), "utf8"));
    test(`${name}: project hues read at 4.5:1 on every surface`, () => {
      for (const hue of ["hue1", "hue2", "hue3"]) for (const surface of SURFACES) expect(contrast(colors[hue], colors[surface]), `${hue} on ${surface}`).toBeGreaterThanOrEqual(4.5);
    });
    test(`${name}: the needs-you mark shows at 3:1 on every surface, and its row's text reads at 4.5:1`, () => {
      for (const surface of SURFACES) expect(contrast(colors.needs, colors[surface]), `needs on ${surface}`).toBeGreaterThanOrEqual(3);
      expect(contrast(colors.needs_ink, colors.needs_fill)).toBeGreaterThanOrEqual(4.5);
    });
  }
});
