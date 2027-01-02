import { expect, test } from "bun:test";
import { createSaver, lineEnding, type SaveOutcome } from "../src/save.ts";

/** A document, and a server whose answers the test gives one by one. */
function setup(text: string) {
  const doc = { text };
  const disk = { content: "someone else's", sha256: "theirs", down: false };
  const sent: { content: string; expected: string }[] = [];
  const shown: string[] = [];
  const answers: { ok(outcome: SaveOutcome): void; fail(e: Error): void }[] = [];
  const saver = createSaver({
    content: () => doc.text,
    send: (content, expected) => {
      sent.push({ content, expected });
      return new Promise((ok, fail) => answers.push({ ok, fail }));
    },
    read: async () => {
      if (disk.down) throw new TypeError("fetch failed");
      return { content: disk.content, sha256: disk.sha256 };
    },
    status: (tone, label) => shown.push(`${tone} ${label}`),
  });
  saver.opened("v1");
  return { doc, disk, sent, shown, answers, saver };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

test("a save shows saved, and the next one names the new version", async () => {
  const { doc, sent, shown, answers, saver } = setup("one");
  const first = saver.save();
  expect(shown).toEqual(["warn saving"]);
  answers[0].ok({ sha256: "v2" });
  await first;
  expect(shown).toEqual(["warn saving", "ok saved"]);
  doc.text = "two";
  void saver.save();
  expect(sent[1]).toEqual({ content: "two", expected: "v2" });
});

test("text typed while a save is being written still reads as modified", async () => {
  const { doc, shown, answers, saver } = setup("one");
  const save = saver.save();
  doc.text = "one more";
  answers[0].ok({ sha256: "v2" });
  await save;
  expect(shown.at(-1)).toBe("warn modified");
});

test("a second save waits for the first, then writes what is there over the new version", async () => {
  const { doc, sent, shown, answers, saver } = setup("one");
  const save = saver.save();
  doc.text = "two";
  void saver.save();
  void saver.save();
  expect(sent.length).toBe(1);
  answers[0].ok({ sha256: "v2" });
  await settle();
  expect(sent).toEqual([{ content: "one", expected: "v1" }, { content: "two", expected: "v2" }]);
  answers[1].ok({ sha256: "v3" });
  await save;
  expect(sent.length).toBe(2);
  expect(shown.at(-1)).toBe("ok saved");
});

test("a save that can't reach the relay, or is refused, says so, and the next one goes out", async () => {
  const { sent, shown, answers, saver } = setup("one");
  const lost = saver.save();
  answers[0].fail(new TypeError("fetch failed"));
  await lost;
  expect(shown.at(-1)).toBe("err offline");
  const refused = saver.save();
  answers[1].ok({ error: "conflict" });
  await refused;
  expect(shown.at(-1)).toBe("err conflict");
  const last = saver.save();
  expect(sent[2].expected).toBe("v1");
  answers[2].ok({ sha256: "v2" });
  await last;
  expect(shown.at(-1)).toBe("ok saved");
});

test("a save that was written but never answered doesn't turn every later one into a conflict", async () => {
  const { doc, disk, sent, shown, answers, saver } = setup("one");
  const lost = saver.save();
  answers[0].fail(new DOMException("timed out", "TimeoutError"));
  await lost;
  Object.assign(disk, { content: "one", sha256: "v2" });
  doc.text = "two";
  const save = saver.save();
  // Typed after Save was pressed, so not part of this save.
  doc.text = "two and a half";
  answers[1].ok({ error: "conflict" });
  await settle();
  expect(sent[2]).toEqual({ content: "two", expected: "v2" });
  // Someone else's write in the meantime is still a conflict.
  answers[2].ok({ error: "conflict" });
  await save;
  expect(sent.length).toBe(3);
  expect(shown.at(-1)).toBe("err conflict");
});

test("a save refused because its own text is already on disk is saved", async () => {
  const { doc, disk, sent, shown, answers, saver } = setup("one");
  Object.assign(disk, { content: "one", sha256: "v2" });
  const save = saver.save();
  answers[0].ok({ error: "conflict" });
  await save;
  expect(shown.at(-1)).toBe("ok saved");
  doc.text = "two";
  void saver.save();
  expect(sent[1]).toEqual({ content: "two", expected: "v2" });
});

test("a refused save whose file can't be read back says conflict", async () => {
  const { disk, shown, answers, saver } = setup("one");
  disk.down = true;
  const save = saver.save();
  answers[0].ok({ error: "conflict" });
  await save;
  expect(shown.at(-1)).toBe("err conflict");
});

test("a save asked for while one gets no answer still goes out", async () => {
  const { doc, sent, shown, answers, saver } = setup("one");
  const save = saver.save();
  doc.text = "two";
  void saver.save();
  answers[0].fail(new DOMException("timed out", "TimeoutError"));
  await settle();
  expect(sent[1]).toEqual({ content: "two", expected: "v1" });
  answers[1].ok({ sha256: "v2" });
  await save;
  expect(shown.at(-1)).toBe("ok saved");
});

test("a file made on Windows keeps its line endings", () => {
  expect(lineEnding("a\r\nb\r\n")).toBe("\r\n");
  for (const text of ["", "a", "a\nb\n", "a\r\nb\n", "a\r\nb\rc"]) expect(lineEnding(text)).toBe("\n");
});
