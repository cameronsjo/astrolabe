// FORK(astrolabe-doc): Claude's picks (picks.js, and fold.js with them): what is sent, what an answer
// can change, and that a doc's words are the only ones drawn.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const { fold, paragraphs, withoutFolds } = await import(new URL("fold.js", mods).href);
const { PICKS_ARGV, PICKS_LIMIT, parsePicks, picksCover, picksInput } = await import(new URL("picks.js", mods).href);
const DOC = "# Plan\n\nWe looked at logs. It took a week. The disk is full.\n\n- Short one\n- Try this. Then that works.\n\n## Next\n\nSome setup. More.\n\nDelete old logs `every day. ok`. Done.\n\n> Quoted here. The quoted point.\n";
const at = (level: number, picks: any) => fold(DOC, level, new Set(), picks).text.replace(/ ?\[\u2060[^\]]*\]\([^)]*\)/g, "").replaceAll("\u2060", "");

test("the doc goes out as numbered sentences under its headings, and only when there is a choice", () => {
  expect(picksInput(DOC)).toBe("# Plan\n\n[1]\n1) We looked at logs.\n2) It took a week.\n3) The disk is full.\n\n[2]\n1) Short one\n\n[3]\n1) Try this.\n2) Then that works.\n\n## Next\n\n[4]\n1) Some setup.\n2) More.\n\n[5]\n1) Delete old logs `every day. ok`.\n2) Done.\n\n[6]\n1) Quoted here.\n2) The quoted point.");
  expect([picksInput("# A\n\nOne."), picksInput("One. Two. ".repeat(PICKS_LIMIT / 5))]).toEqual([null, null]);
  // Claude gets the doc with nothing to act with.
  expect(PICKS_ARGV.join(" ")).toContain('--no-session-persistence --tools  --strict-mcp-config --disallowedTools mcp__* --');
});

test("picks choose the sentences, in the doc's order, and bold the doc's phrases", () => {
  const picks = parsePicks("1*: 3 1 | disk is full\n3: 2\n4: 1\n5*: 1 2 | old logs | every day\n6: 2", DOC);
  expect(at(3, picks)).toBe("# Plan\n\nThe **disk is full**.\n\n- Short one\n- Then that works.\n\n## Next\n\nSome setup.\n\nDelete **old logs** `every day. ok`.\n\n> The quoted point.");
  expect(at(2, picks)).toContain("We looked at logs. The **disk is full**.");
  // Outline keeps the starred paragraph of each section.
  expect(at(4, picks)).toBe("# Plan\n\nThe **disk is full**.\n\n## Next\n\nDelete **old logs** `every day. ok`.");
  expect(withoutFolds(fold(DOC, 3, new Set(), picks).text)).toContain("The disk is full.");
  // A paragraph that changed keeps its first sentence again, and the doc says it isn't covered.
  expect(fold("New text. Two.", 3, new Set(), picks).text).toStartWith("New text.");
  expect([picksCover(picks, DOC), picksCover(picks, `${DOC}\n\nNew text. Two.`)]).toEqual([true, false]);
});

test("an answer can only name what the doc has", () => {
  const picks = parsePicks("Here you go!\n99: 1\n1: 9 7\n1: 2 2 9 | rm -rf / | <img src=x> | It took\n3: x\n4: 1 | setup. More", DOC);
  expect([...picks.values()]).toEqual([{ order: [1, 0, 2], bold: ["It took"], point: false }, { order: [0, 1], bold: ["setup. More"], point: false }]);
  for (const reply of ["", null, "sorry", "1:", "1: 0"]) expect(parsePicks(reply, DOC).size).toBe(0);
});

test("with any picks no level writes or loses a word", async () => {
  const words = (s: string) => s.match(/[\p{L}\p{N}]+/gu) ?? [];
  for (const file of ["docs/fork/capabilities.md", "docs/fork/attention.md", "README.md"]) {
    const text = await readFile(new URL(`../../${file}`, import.meta.url), "utf8"), list = paragraphs(text).filter((p: any) => p.sentences);
    const reply = list.map((p: any, i: number) => `${i + 1}${i % 3 ? "" : "*"}: ${p.sentences.length} | ${words(p.sentences.at(-1)).slice(0, 1)} | ${p.sentences.at(-1).trim().split(" ").slice(1, 4).join(" ")}`).join("\n");
    const picks = parsePicks(reply, text), all = words(text);
    for (const level of [2, 3, 4]) {
      const folded = fold(text, level, new Set(), picks), kept = words(withoutFolds(folded.text));
      let i = 0; for (const w of all) if (w === kept[i]) i++;
      expect([file, level, i]).toEqual([file, level, kept.length]);
      expect(folded.text).toContain("**\u2060");
    }
  }
});
