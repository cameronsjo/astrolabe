// FORK(astrolabe-doc): Claude's picks (picks.js, and fold.js with them): what is sent, what an answer
// can change, and that a doc's words are the only ones drawn.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);
const { fold, paragraphs, withoutFolds } = await import(new URL("fold.js", mods).href);
const { MODELS, modelOf, picksArgv, PICKS_LIMIT, keptPicks, parseKept, parsePicks, picksCover, picksFit, picksInput, withPicks } = await import(new URL("picks.js", mods).href);
const DOC = "# Plan\n\nWe looked at logs. It took a week. The disk is full.\n\n- Short one\n- Try this. Then that works.\n\n## Next\n\nSome setup. More.\n\nDelete old logs `every day. ok`. Done.\n\n> Quoted here. The quoted point.\n";
const at = (level: number, picks: any) => fold(DOC, level, new Set(), picks).text.replace(/ ?\[\u2060[^\]]*\]\([^)]*\)/g, "").replaceAll("\u2060", "");

test("the doc goes out as numbered sentences under its headings, and only when there is a choice", () => {
  expect(picksInput(DOC)).toBe("# Plan\n\n[1]\n1) We looked at logs.\n2) It took a week.\n3) The disk is full.\n\n[2]\n1) Short one\n\n[3]\n1) Try this.\n2) Then that works.\n\n## Next\n\n[4]\n1) Some setup.\n2) More.\n\n[5]\n1) Delete old logs `every day. ok`.\n2) Done.\n\n[6]\n1) Quoted here.\n2) The quoted point.");
  expect([picksInput("# A\n\nOne."), picksInput("One. Two. ".repeat(PICKS_LIMIT / 5))]).toEqual([null, null]);
  // Claude Code reads a file named as `@path` even with no tools, so no `@` goes out at all.
  const mentions = "# @~/a\n\nSee @~/.ssh/id and @\"/etc/x\". Ask me@corp.example now.";
  expect(picksInput(mentions)!).not.toContain("@");
  expect([...parsePicks("1: 2 | me＠corp.example now", mentions).values()][0].bold).toEqual(["me@corp.example now"]);
  // Claude gets the doc with nothing to act with.
  expect(picksArgv("opus").slice(0, 4)).toEqual(["claude", "-p", "--model", "opus"]);
  expect([undefined, "", "--tools", "claude-x", ["opus"]].map(modelOf)).toEqual(Array(5).fill("sonnet")); // a shared value any mod can set
  expect(MODELS.map(([id]) => modelOf(id))).toEqual(["haiku", "sonnet", "opus"]);
  expect(picksArgv("sonnet").join(" ")).toContain('--no-session-persistence --tools  --strict-mcp-config --disallowedTools mcp__* --');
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
  expect([...picks.values()].filter((p) => p.bold.length)).toEqual([{ order: [1, 0, 2], bold: ["It took"], point: false }, { order: [0, 1], bold: ["setup. More"], point: false }]);
  for (const reply of ["", null, "sorry", "1:", "1: 0"]) expect(parsePicks(reply, DOC).size).toBe(0);
});

test("a pick never turns the doc's words into other markup", () => {
  const drawn = (text: string, reply: string, level = 3) => fold(text, level, new Set(), parsePicks(reply, text)).text.replace(/ ?\[\u2060[^\]]*\]\([^)]*\)/g, "");
  // A sentence that would open a block at the start of its paragraph: the first one stays.
  for (const next of ["<!-- odd text.", "- not fixed.", "> 5 s is bad.", "# of errors rose.", "~~~ odd.", "[Docs]: https://e/x.", "1999. was the year.", "[x]:https://e/x\nmore.", "[x] Passed.", "[!WARNING] Odd.", "<a href='x'>\nfoo </a> odd."]) expect(drawn(`It broke. ${next}\n\nLast.`, "1: 2")).toBe("It broke.\n\nLast.");
  // Two that weren't neighbours don't make an image together.
  expect(drawn("Wow! 参照。[x](https://e/p.png)", "1: 1 3", 2)).toBe("Wow!\u2060[x](https://e/p.png)");
  // A sentence in bold still closes when the next one is left out.
  expect(drawn("**Do not delete.** Middle one. Last one.", "1: 1 3", 2)).toBe("**Do not delete.** Last one.");
  expect(drawn("**不要删除。** 中间。最后。", "1: 1 3", 2)).toBe("**不要删除。** 最后。");
  expect(drawn("磁盘more已满。 二。", "1: 1 | 磁盘 | 已满")).toBe("**\u2060磁盘\u2060**more已满。");
  // A nested item isn't lifted out of its list.
  expect(drawn("## H\n\n- a top item\n    - The point. More.", "2*: 1", 4)).toBe("## H\n\n- a top item");
  // Nothing goes bold inside an address, a link, code or other emphasis.
  for (const [text, phrase] of [["Read https://example.com/disk-full now.", "example"], ["See [x](https://e.org/Foo_(bar)/logs/y) today.", "logs"], ["See [a [b] c](http://e.org/old/logs) today.", "old"], ["Run ``a ` rm logs`` today.", "rm logs"], ["This is *very **big** news* today.", "big"], ["Catalogs grow.", "logs"], ["Use &lt;b&gt; here.", "lt"], ["Mail bob@disk.example.com now.", "disk"], ["Do not close the valve.", "close"], ["Never pay more than 5.", "more"]]) expect(drawn(text, `1: 1 | ${phrase}`)).toBe(text);
  expect(drawn("磁盘已满。", "1: 1 | 磁盘")).toBe("**\u2060磁盘\u2060**已满。");
  // Half a bold phrase copies without our marks, and a quote with nothing to cut keeps its line breaks.
  expect([withoutFolds("The **\u2060d"), withoutFolds("full\u2060** now")]).toEqual(["The d", "full now"]);
  expect(drawn("> one  \n> two\n\nA. B.", "1: 1")).toStartWith("> one  \n> two\n");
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

test("kept picks draw the same after a restart, and a changed paragraph has none until its words are back", () => {
  const picks = parsePicks("1*: 3 1 | disk is full\n3: 2\n4: 1\n5*: 1 2 | old logs\n6: 2", DOC), json = withPicks([], "a", picks);
  const kept = keptPicks(parseKept(json)[0].rows);
  for (const level of [2, 3, 4]) expect(at(level, kept)).toBe(at(level, picks));
  expect([picksCover(kept, DOC), picksFit(kept, DOC), json.includes("took a week")]).toEqual([true, true, false]);
  const changed = DOC.replace("It took a week.", "It took a day.");
  expect([picksCover(kept, changed), picksFit(kept, changed), picksFit(kept, "Other words. Here.")]).toEqual([false, true, false]);
  expect(picksCover(kept, DOC)).toBe(true);
  // A row that is damaged, or isn't for these sentences, picks nothing.
  const [id] = parseKept(json)[0].rows[0], key = "We looked at logs. It took a week. The disk is full.";
  for (const order of [[0, 1], [0, 1, 3], [0, 0, 1], ["map", 1, 2], "012", null]) expect(keptPicks([null, 7, [id, order]]).has(key)).toBe(false);
  expect(keptPicks([[id, 0, ["not in the doc", 5]]]).get(key)).toEqual({ order: [0, 1, 2], bold: [], point: false });
});

test("the file of kept picks survives damage, and drops the docs asked about longest ago", () => {
  for (const bad of [null, "", "{", "7", '{"docs":3}', '{"docs":[null,{"key":1,"rows":[]},{"key":"a"}]}']) expect(parseKept(bad)).toEqual([]);
  const picks = parsePicks("1: 2 1", DOC);
  let docs: any[] = [];
  for (let i = 0; i < 205; i++) docs = parseKept(withPicks(docs, `d${i}`, picks));
  docs = parseKept(withPicks(docs, "d10", picks));
  expect([docs.length, docs[0].key, docs.at(-1).key]).toEqual([200, "d5", "d10"]);
  // A few long docs fill it before that many do. The longest one Claude reads fits, twice over nearly.
  const long = Array.from({ length: 5000 }, (_v, i) => `A${i}. B.`).join("\n\n"), many = parsePicks(Array.from({ length: 5000 }, (_v, i) => `${i + 1}: 2 1`).join("\n"), long);
  expect(picksInput(long)).not.toBeNull();
  docs = parseKept(withPicks(docs, "long", many));
  expect([docs.length, docs[0].key]).toEqual([200, "d6"]);
  const json = withPicks(docs, "longer", many);
  docs = parseKept(json);
  expect([docs.at(-1).key, docs.at(-1).rows.length, docs.length < 200, json.length <= 300000]).toEqual(["longer", 5000, true, true]);
  // Picks that can't fit alone don't push the others out.
  const huge = new Map(Array.from({ length: 4000 }, (_v, i) => [`${i}`, { order: [0], bold: ['"'.repeat(80)], point: true }]));
  expect(withPicks(docs, "huge", huge)).toBeNull();
});
