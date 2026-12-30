// FORK(astrolabe-phone): the code the Add your phone window draws, and what the window says when there is none.
import { test, expect } from "bun:test";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { qr } from "../../defaults/mods/astrolabe-phone/qr.js";

const main = await readFile(new URL("../../defaults/mods/astrolabe-phone/main.js", import.meta.url), "utf8");
const { BLOCKED, answer, left, runs } = new Function(
  `${main.slice(main.indexOf("// What stands in the way"), main.indexOf("export default class")).replace(/^export /gm, "")}; return { BLOCKED, answer, left, runs };`,
)();

// The one astrolabe-ctl's own test pins, with made-up keys.
const CODE = "astrolabe:1/you@studio.example.ts.net/-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_v7-_s/AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";
const drawn = (rows: boolean[][]) => createHash("sha256").update(rows.map((r) => r.map((on) => (on ? "1" : "0")).join("")).join("\n")).digest("hex");

// Each hash is of the same text drawn by another encoder (Python's qrcode 8): one block, two, and the size
// where the length takes two bytes and the blocks differ.
test("phone: a code is the one another encoder draws, square for square", () => {
  expect(drawn(qr("hello", 0))).toBe("d9425dfc02fbbe47f123cf0ca192905819d46b3bfcfe88341ea76c41267db2f3");
  expect(drawn(qr(CODE, 3))).toBe("e965b3df10d624297021dabd08259ea3745ab419e80b2873aee12485c9ef0fc0");
  expect(drawn(qr("x".repeat(240), 6))).toBe("5f6fce25098c3d26e930b2fb285c56ab8db5efbca56312775a08d801f3c8a38f");
});

test("phone: it picks one of the eight patterns itself, and refuses what it can't hold", () => {
  const own = drawn(qr(CODE));
  expect([0, 1, 2, 3, 4, 5, 6, 7].some((mask) => drawn(qr(CODE, mask)) === own)).toBe(true);
  expect(qr(CODE).length).toBe(41);
  expect(() => qr("x".repeat(272))).toThrow("too long");
  expect(() => qr("naïve")).toThrow("plain text");
});

test("phone: a row is drawn as its runs", () => {
  expect(runs([true, true, false, true])).toEqual([[0, 2], [3, 1]]);
  expect(runs([false, false])).toEqual([]);
  for (const row of qr(CODE)) expect(runs(row).reduce((n: number, [, length]: number[]) => n + length, 0)).toBe(row.filter(Boolean).length);
});

test("phone: it reads the last line, and an older helper's usage is no answer", () => {
  expect(answer({ stdout: 'note\n{"ok":true}\n' })).toEqual({ ok: true });
  expect(answer({ stdout: "usage: astrolabe-ctl <status|ps>" })).toBeNull();
  expect(answer(null)).toBeNull();
  expect([left(287), left(5)]).toEqual(["4:47", "0:05"]);
});

test("phone: every name astrolabe-ctl gives a missing setting has words here", async () => {
  const rust = await readFile(new URL("../../astrolabe/crates/astrolabe-ctl/src/phone.rs", import.meta.url), "utf8");
  const names = [...rust.matchAll(/Why::\w+(?:\(_\))? => "(\w+)"/g)].map((m) => m[1]).filter((n) => n !== "failed");
  expect(names.length).toBe(3);
  expect(Object.keys(BLOCKED).sort()).toEqual(names.sort());
});

test("phone: the code is a key, so the window never logs, copies or shows it", () => {
  expect(main).not.toMatch(/console\.|write_to_clipboard|selectable/);
  expect(main.match(/said\.code/g)?.length).toBe(1);
});
