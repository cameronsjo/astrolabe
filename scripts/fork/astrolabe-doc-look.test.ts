// FORK(astrolabe-doc): word-color toggle defaults and TextView argument mapping (look.js).
import { test, expect } from "bun:test";
import { activeWordColors, lookOf } from "../../defaults/mods/astrolabe-doc/look.js";

const DARK = { surface: "#141418", foreground: "#ececf1" };

test("lookOf defaults verb toggles off and preserves booleans", () => {
  expect(lookOf({})).toMatchObject({ contractions: false, weakVerbs: false });
  expect(lookOf({ contractions: true, weakVerbs: true })).toMatchObject({
    contractions: true,
    weakVerbs: true,
  });
  expect(lookOf({ contractions: "yes", weakVerbs: 1 })).toMatchObject({
    contractions: false,
    weakVerbs: false,
  });
});

test("activeWordColors emits weak_verb and contracted_verb only when verbs are active", () => {
  const base = lookOf({ words: true, kinds: ["noun", "verb"] });
  expect(activeWordColors(DARK, base)).toEqual([
    ["noun", "#ff8d76"],
    ["verb", "#00c8f9"],
  ]);

  expect(activeWordColors(DARK, { ...base, contractions: true })).toEqual([
    ["noun", "#ff8d76"],
    ["verb", "#00c8f9"],
    ["contracted_verb", "#00c8f9"],
  ]);

  expect(activeWordColors(DARK, { ...base, weakVerbs: true })).toEqual([
    ["noun", "#ff8d76"],
    ["verb", "#00c8f9"],
    ["weak_verb", "#00c8f973"],
  ]);

  expect(
    activeWordColors(DARK, { ...base, contractions: true, weakVerbs: true }),
  ).toEqual([
    ["noun", "#ff8d76"],
    ["verb", "#00c8f9"],
    ["weak_verb", "#00c8f973"],
    ["contracted_verb", "#00c8f9"],
  ]);

  expect(
    activeWordColors(DARK, lookOf({ words: true, kinds: ["noun"], contractions: true, weakVerbs: true })),
  ).toEqual([["noun", "#ff8d76"]]);

  expect(
    activeWordColors(DARK, lookOf({ words: false, contractions: true, weakVerbs: true })),
  ).toEqual([]);
});
