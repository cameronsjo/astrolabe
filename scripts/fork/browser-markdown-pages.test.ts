// FORK(browser): browser.markdown's "main" scope on whole pages
// (cameronsjo/herdr-app#453). Each browser-markdown-pages/<name>.html is run
// through the script that ships and compared with <name>.md, the accepted
// answer, so a Defuddle refresh or a change to the fork's own pass shows its
// effect as a diff. How to add a page or accept a change:
// browser-markdown-pages/README.md.
import { afterEach, describe, expect, test } from "bun:test";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type Answer, calls, clip, closeWindows } from "./browser-markdown-clip";

const DIR = join(import.meta.dir, "browser-markdown-pages");
const BLESS = process.env.BLESS_PAGES === "1";
const pages: Record<string, { url: string; shape: string }> = JSON.parse(readFileSync(join(DIR, "pages.json"), "utf8"));

afterEach(closeWindows);

/** The answer as its .md file holds it: which converter answered and the title, then the markdown. */
function accepted(a: Answer): string {
  const head = [`via: ${a.via}`, ...(a.why ? [`why: ${a.why}`] : []), `title: ${a.title}`, ...(a.truncated ? ["truncated: true"] : [])];
  return `---\n${head.join("\n")}\n---\n\n${a.markdown}\n`;
}

describe("browser.markdown main scope: saved pages", () => {
  test("every page has its address, and no file is left over", () => {
    const names = (ext: string) => readdirSync(DIR).filter((f) => f.endsWith(ext) && f !== "README.md").map((f) => f.slice(0, -ext.length)).sort();
    expect(names(".html")).toEqual(Object.keys(pages).sort());
    if (!BLESS) expect(names(".md")).toEqual(Object.keys(pages).sort());
  });

  test("answers are never accepted in CI", () => {
    expect(BLESS && !!process.env.CI).toBe(false);
  });

  for (const [name, { url }] of Object.entries(pages)) {
    test(name, () => {
      const a = clip(readFileSync(join(DIR, `${name}.html`), "utf8"), { url });
      expect(a.error).toBeUndefined();
      expect(calls).toEqual([]);
      const file = join(DIR, `${name}.md`);
      const got = accepted(a);
      if (BLESS && !process.env.CI) writeFileSync(file, got);
      if (!existsSync(file)) throw new Error(`no accepted answer for ${name}; see browser-markdown-pages/README.md`);
      expect(got).toBe(readFileSync(file, "utf8"));
    });
  }
});
