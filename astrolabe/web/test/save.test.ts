import { expect, test } from "bun:test";
import { createSaver, lineEnding, type SaveOutcome } from "../src/save.ts";

/** A document, and a server whose answers the test gives one by one. */
function setup(text: string) {
  const doc = { text };
  const sent: { content: string; expected: string }[] = [];
  const shown: string[] = [];
  const answers: { ok(outcome: SaveOutcome): void; fail(e: Error): void }[] = [];
  const saver = createSaver({
    content: () => doc.text,
    send: (content, expected) => {
      sent.push({ content, expected });
      return new Promise((ok, fail) => answers.push({ ok, fail }));
    },
    status: (tone, label) => shown.push(`${tone} ${label}`),
  });
  saver.opened("v1");
  return { doc, sent, shown, answers, saver };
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

test("a file made on Windows keeps its line endings", () => {
  expect(lineEnding("a\r\nb\r\n")).toBe("\r\n");
  for (const text of ["", "a", "a\nb\n", "a\r\nb\n", "a\r\nb\rc"]) expect(lineEnding(text)).toBe("\n");
});
