// FORK(astrolabe-doc): the Doc pane's zoom levels (fold.js): what each keeps, and that no level
// writes, reorders or loses a word.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const { fold, foldTarget, readingTime, samePlace, sentenceEnds, withoutFolds } = await import(new URL("fold.js", mods).href);
const { outline } = await import(new URL("doc.js", mods).href);
const plain = (s: string) => s.replaceAll("\u2060", "").replace(/\]\(<astrolabe-fold:\d+>\)/g, "]");
const at = (text: string, level: number) => plain(fold(text, level).text);
const split = (text: string) => { let from = 0; return sentenceEnds(text).map((to: number) => { const s = text.slice(from, to).trim(); from = to; return s; }); };

test("sentences end where a reader would say, and never inside markup", () => {
  expect(split("One. Two! Three?")).toEqual(["One.", "Two!", "Three?"]);
  expect(split("See e.g. this, v1.2 and a.b. Then core's own.")).toEqual(["See e.g. this, v1.2 and a.b.", "Then core's own."]);
  expect(split("Wait... then go. Done.")).toEqual(["Wait... then go.", "Done."]);
  expect(split('He said "stop." Then (it stopped.) Good.')).toEqual(['He said "stop."', "Then (it stopped.)", "Good."]);
  expect(split("**Bold. Still bold.** After. *One. Two.* End.")).toEqual(["**Bold. Still bold.**", "After.", "*One. Two.*", "End."]);
  expect(split("Run `a. b` now. See [x. y](z.md). Ok.")).toEqual(["Run `a. b` now.", "See [x. y](z.md).", "Ok."]);
  expect(split("<mark>Hot. Very.</mark> Cold.")).toEqual(["<mark>Hot. Very.</mark>", "Cold."]);
  expect(split("一つ。二つ。")).toEqual(["一つ。", "二つ。"]);
  expect(split("_One. Two._ __Three. Four.__ ~~Five. Six.~~ End.")).toEqual(["_One. Two._", "__Three. Four.__", "~~Five. Six.~~", "End."]);
  expect(split("Let $f(x) = 1. 2$ and $$a. b$$ hold. It costs $5. Then $6. <!-- a. b --> Done.")).toEqual(["Let $f(x) = 1. 2$ and $$a. b$$ hold.", "It costs $5.", "Then $6.", "<!-- a. b --> Done."]);
  // Markup left open: no cut after it.
  expect(split("One. **Two. Three. Four.")).toEqual(["One.", "**Two. Three. Four."]);
});

const DOC = `# Title

Intro one. Intro two. Intro three.

## List

- Item one. More one. Yet more.
  - Nested. More nested.
- [ ] Short
1. Num one. Num two.

## Code

\`\`\`sh
# not a heading. Really.
\`\`\`

After code. More after.

## Table

| A | B | C |
|---|---|---|
| one | Two. Three. | four |

Last one. Last two.
`;

test("each level keeps a doc's own first sentences and says how many it left out", () => {
  expect(at(DOC, 2)).toContain("Intro one. Intro two. [+1]");
  const points = at(DOC, 3);
  for (const want of ["Intro one. [+2]", "- Item one. [+4]\n- [ ] Short\n1. Num one. [+1]", "# not a heading. Really.", "| one | Two. | four |\n\n[whole table]\n\nLast one. [+1]"]) expect(points).toContain(want);
  expect(at(DOC, 4)).toBe("# Title\n\nIntro one. [+4 words]\n\n## List\n\n- Item one. [+13 words]\n\n## Code\n\nAfter code. [+7 words]\n\n## Table\n\n| A | B |\n| --- | --- |\n| one | Two. |\n\n[+7 words]");
  // With no headings there is nothing to outline: it reads as Points.
  expect(at("One. Two.\n\nThree. Four.", 4)).toBe("One. [+1]\n\nThree. [+1]");
});

test("what can't be cut with certainty stays whole", () => {
  for (const text of ["Name: a. b  \nOwner: c. d", "<div>\nOne. Two.\n</div>", "$$\na. b\n$$", "Title. Two\n===", "    code. more\n    lines. here", `Long. ${"word ".repeat(5000)}`]) expect(fold(`x\n\n${text}`, 3).text).toBe(`x\n\n${text}`);
  // Long code folds at Points only, to its length.
  const code = "```js\n" + "a();\n".repeat(12) + "```";
  expect([at(code, 2), at(code, 3)]).toEqual([code, "[+12 lines of code]"]);
});

test("blocks that run over blank lines, or open on a list item, keep their end", () => {
  const next = "\n\n## H\n\nOne. Two.", drawn = "\n\n## H\n\nOne. [+1]";
  for (const text of ["<!-- draft:\n\nSecret. More.\n-->", "<pre>\na. b.\n\nc. d.\n</pre>", "$$\na. b.\n\nc. d.\n$$", "- ```sh\n  cd a. ls. pwd.\n  ```", "``` x ``` is code."]) expect(at(text + next, 3)).toBe(text + drawn);
  // The same right under a line of text.
  for (const text of ["<!-- old: a. b.\n\nc. d. -->", "<pre>\na. b.\n\nc. d.</pre>", "$$\na. b.\n$$", "<pre>a</pre>"]) expect(at(`Some. Text.\n${text}${next}`, 3)).toBe(`Some. [+1]\n${text}${drawn}`);
  // Code ends with its list item or quote, and deep backticks are only code themselves.
  expect(at("- ```\n  a\n\nOne. Two.", 3)).toBe("- ```\n  a\n\nOne. [+1]");
  expect(at("> ```\n> a. b.\nOne. Two.", 3)).toBe("> ```\n> a. b.\nOne. [+1]");
  expect(at("Hi.\n\n    ```\n\nOne. Two.", 3)).toBe("Hi.\n\n    ```\n\nOne. [+1]");
  expect(at("- ```\n\ta. b.\n\t```\nOne. Two.", 3)).toBe("- ```\n\ta. b.\n\t```\nOne. [+1]");
  for (const text of ["- item\n## Run\n\n    make. Then b.", "Config:\n\n    - name: a. Then b.", "```\nx\n```\n    One. Two."]) expect(at(text, 3)).toBe(text);
  // A heading may be underlined, with its text right below; under a list item the dashes are a rule.
  expect(at("Use. It\n---\nOne. Two.\n\nNext\n===", 4)).toBe("Use. It\n---\n\nOne. [+1 word]\n\nNext\n===");
  expect(at("- item\n---\nOne. Two.", 3)).toBe("- item\n---\nOne. [+1]");
  // Headings inside a comment aren't headings.
  expect(at("# A\n\nIntro.\n\n<!--\n\n# Hidden\n\n-->", 4)).toBe("# A\n\nIntro. [+1 word]");
  // A quote's lazy line is the quote's; a table in an item keeps its place in it.
  expect(at("> First. Second\nruns on. Third.", 3)).toBe("> First. [+2]");
  expect(at("- item\n\n  | a |b|\n  |---|---|\n  | One. Two. | x |", 3)).toBe("- item\n\n  | a | b |\n  | --- | --- |\n  | One. | x |\n\n  [whole table]");
});

test("Outline opens a whole section from its link, and keeps link definitions", () => {
  const text = "## H\n\nSee [the doc][d]:\n\n- One. Two.\n- Three.\n\n[d]: http://e.com\n\n## I", folded = fold(text, 4);
  expect(plain(folded.text)).toBe("## H\n\nSee [the doc][d]: [+3 words]\n\n[d]: http://e.com\n\n## I");
  // A cut with no words in it still says so.
  expect(at("## H\n\nIntro.\n\n![](a.png)", 4)).toBe("## H\n\nIntro. [more]");
  expect(at("## H\n\n![](a.png)", 4)).toBe("## H\n\n[more]");
  // A link the doc wrote in our form is only text to us.
  for (const level of [2, 3, 4]) expect(fold("# H\n> > [a](<astrolabe-fold:1>) One. Two. Three.", level).text).toContain("[a](<astrolabe-fold:1>)");
  // A joiner that keeps an image from loading stays, whatever label the doc wrote around it.
  for (const level of [2, 3, 4]) expect(fold("# H\n\n> !\u2060+1\u2060[x](http://e/a.png) one. Two. Three.", level).text).not.toContain("![");
  expect(plain(fold(text, 4, new Set(folded.keys)).text)).toContain("- One. Two.\n\n- Three.\n\n[close]");
});

test("words are counted in text written without spaces", () => {
  expect(fold("先运行。然后删除。", 3)).toMatchObject({ shown: 3, total: 7 });
});

test("a quote folds inside its marks and opens as one", () => {
  const text = "> **Note**\n>\n> One. Two.\n> - Item. More.\n\nNext.", folded = fold(text, 3);
  expect(plain(folded.text)).toBe("> **Note**\n>\n> One. [+1]\n> - Item. [+1]\n\nNext.");
  expect(plain(fold(text, 3, new Set([folded.keys[0]])).text)).toBe("> **Note**\n>\n> One. Two.\n> - Item. More.\n>\n> [close]\n\nNext.");
});

test("no level writes, reorders or loses a word, and every heading stays", async () => {
  const squash = (s: string) => s.replace(/[\s|>-]+/g, "");
  for (const file of ["docs/fork/capabilities.md", "docs/fork/attention.md", "docs/fork/CHANGES.md", "README.md", "defaults/AGENTS.md"]) {
    const text = await readFile(new URL(`../../${file}`, import.meta.url), "utf8"), whole = squash(text);
    for (const level of [2, 3, 4]) {
      const folded = fold(text, level), kept = squash(withoutFolds(folded.text));
      let i = 0; for (const c of whole) if (c === kept[i]) i++;
      expect([file, level, i]).toEqual([file, level, kept.length]);
      expect(outline(folded.text).map((h: any) => h.text)).toEqual(outline(text).map((h: any) => h.text));
      expect(folded.shown).toBeLessThan(folded.total);
      // Every cut opened: the whole doc again.
      expect(squash(withoutFolds(fold(text, level, new Set(folded.keys)).text)) === whole).toBe(true);
    }
  }
});

test("Points keeps a list to its own items, and one link opens what is nested in it", () => {
  const text = "- One. Two.\n  - In. Side.\n    - Deep.\n\n  More text.\n- Next.\n  ```sh\n  run\n  ```\n  - After code.\n\n[a]: http://x", folded = fold(text, 3);
  expect(plain(folded.text)).toBe("- One. [+5]\n- Next.\n  ```sh\n  run\n  ```\n  - After code.\n\n[a]: http://x");
  expect(plain(fold(text, 3, new Set(folded.keys)).text)).toBe("- One. Two.\n  - In. Side.\n    - Deep.\n\n  More text.\n\n  [close]\n\n- Next.\n  ```sh\n  run\n  ```\n  - After code.\n\n[a]: http://x");
  expect(at(text, 2)).toContain("  - In. Side.\n    - Deep.");
});

test("Points folds under a task's box too, and leaves an item alone where folding would change what the doc says", () => {
  expect(plain(fold("- [ ] One. Two.\n  - in\n- [x] next", 3).text)).toBe("- [ ] One. [+2]\n- [x] next");
  expect(plain(fold("1. [ ] One.\n   - in", 3).text)).toBe("1. [ ] One. [+1]");
  expect(plain(fold("-\tOne.\n\t- in", 3).text)).toBe("-\tOne. [+1]");
  expect(plain(fold("1. One.\n   1. a\n   2. b\n2. Two.\n   - `x` y", 3).text)).toBe("1. One. [+2]\n2. Two. [+1]");
  expect(plain(fold("1. a\n   - b\n2. c\n   - d", 3).text)).toBe("1. a [+1]\n2. c [+1]");
  expect(fold("- [x] One.\n  ---\n      - ![x](http://a.b/p.png)", 3).keys).toEqual([]);
  const task = fold("- [ ] A\n\n      deep", 3), opened = fold("- [ ] A\n\n      deep", 3, new Set(task.keys)).text;
  expect(plain(opened)).not.toMatch(/ {6,}\[close\]/); // six in, the link would be code
  for (const text of [
    "- A\n    - b\n\n      ```sh\n      run\n      ```", "- A\n    - b\n      | a | b |\n      |---|---|\n      | c | d |", // code and a table under a nested item
    "- A\n  - b\n  ---\n\nend", "- A\n  - b\n    - c\n      <!--\n      ![x](http://a.b/p.png)\n\n      -->", // a rule, a comment
    "- [a]:\n  - b\n\nsee [a]", "- [a]: http://a.b\n  - b\n\nsee [a]", "- A\n  - [a]: http://a.b\n\nsee [a]", // a link's address
    "- [x]\n  - b", "- A <!X y\n  - b", "- | a | b |\n  |---|---|\n  | c | d |\n  - in", "- A\n  ===\n  - b",
    "- [ ] Run this:\n\n      make test", // code under a task
    "- Run `![x](http://a.b/p.png)\n  2. done`", "  1. A\n     - b `x\n    - ![x](http://a.b/p.png)`", // text that only looks like the next item
    "- A\n  - - [a]: http://a.b\n\nsee [a]", "- A\n  - > [a]: http://a.b\n\nsee [a]", "- A\n  - [a\\]]: http://a.b",
    "- A\n<b>\n  - b\n- ![x](http://a.b/p.png)", "- A\n  - > ```\n1. b", "-     code\n  - b", "-     [ ] code\n  - b", "- > $$\n  - b", "a\n2. y\n   + b\n2) 4\n=", "1.   s\n     - a\n\t# t\n     ===", "1. One\n   2. a\n      - b\n   2) c\n   ===", "Steps:\n2. a\n3. b\n    - c\n4. d", "- [ ] a\n\n      - echo", "- A\n  - [my\n    label]: http://a.b", "- > q\n      - b\n        - c",
  ]) expect(fold(text, 3).text).toBe(text);
});

test("a place in the doc is found again at another level", () => {
  const points = fold(DOC, 3), top = fold(DOC, 4);
  const here = (r: any, o: number) => r.text.slice(o).split("\n")[0];
  expect(here(points, samePlace(null, points, DOC.indexOf("After code")))).toStartWith("After code.");
  // Outline leaves the code out: the heading above it stands in.
  expect(here(top, samePlace(points, top, points.text.indexOf("```sh")))).toBe("## Code");
  expect(DOC.slice(samePlace(top, null, top.text.indexOf("## Table")))).toStartWith("## Table");
  expect(samePlace(null, points, 0)).toBe(0);
});

test("a cut's link names its block; times read as a person says them", () => {
  expect(["astrolabe-fold:12", "astrolabe-fold:x", "astrolabe-fold:", "https://a.b", null].map(foldTarget)).toEqual([12, null, null, null, null]);
  expect([0, 114, 260, 650].map(readingTime)).toEqual(["5 s", "30 s", "1 min", "3 min"]);
});

test("odd text doesn't stall the pane", () => {
  const started = performance.now();
  for (const text of ["` `` ``` ".repeat(2200), "[".repeat(20000), "](a(".repeat(5000), "![a](".repeat(4000), "a. ".repeat(6000), "- ".repeat(9000), "a" + " ".repeat(60000) + "b", ">".repeat(20000) + " a", "a.\n\n" + "#".repeat(80000), "a|b\n" + " ".repeat(80000) + "x|", "<!--\n\n".repeat(20000), "](a".repeat(60000), Array.from({ length: 300 }, (_, k) => "\t".repeat(k) + "- a\n").join("") + ("\t".repeat(300) + "- b\n").repeat(1000) + "\t".repeat(300) + "```", "|".repeat(20000) + "\n|-|-|\n" + "a|".repeat(9000)]) for (const level of [2, 3, 4]) fold(text, level);
  expect(performance.now() - started).toBeLessThan(3000);
});
