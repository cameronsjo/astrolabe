// FORK(mod-kit): `import { … } from "astrolabe"`: the kit hands on every shared part, its types name
// what it exports, and the starter is made of nothing else. The copies themselves are held equal by each
// part's own test; src/mods/render_tests/fork_kit.rs draws the starter in the app's own runtime.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const mods = new URL("../../defaults/mods/", import.meta.url);
const shared = new URL("../../defaults/shared/", import.meta.url);
const read = (file: string) => readFile(new URL(file, mods), "utf8");
const readShared = (file: string) => readFile(new URL(file, shared), "utf8");
const exported = (source: string) => [...source.matchAll(/^export (?:async )?(?:const|function|class) (\w+)/gm)].map((m) => m[1]);
const KIT_PARTS = ["actions.js", "find.js", "parts.js", "rowfilter.js", "rowkeys.js", "times.js", "tokens.js", "toolbar.js"];

test("kit: it hands on every public shared part, carries no duplicate files, and no two export the same name", async () => {
  expect(await readdir(new URL("astrolabe-kit/", mods))).toEqual(["kit.js"]);
  const kit = await read("astrolabe-kit/kit.js");
  expect([...kit.matchAll(/^export \* from "astrolabe\/([^"]+)";/gm)].map((m) => m[1]).sort()).toEqual(KIT_PARTS);
  // With `export *` a name in two files is in neither.
  const names = (await Promise.all(KIT_PARTS.map(async (f) => exported(await readShared(f))))).flat();
  expect(names.filter((n, i) => names.indexOf(n) !== i)).toEqual([]);
});

test("kit: each re-exported part lives in defaults/shared with no per-mod duplicate", async () => {
  for (const f of KIT_PARTS) {
    expect((await readShared(f)).length, f).toBeGreaterThan(0);
  }
});

test("kit: astrolabe.d.ts names what it exports, no more and no less", async () => {
  const types = await readFile(new URL("../astrolabe.d.ts", mods), "utf8");
  const names = (await Promise.all(KIT_PARTS.map(async (f) => exported(await readShared(f))))).flat();
  expect(exported(types).sort()).toEqual(names.sort());
});

test("kit: the app knows the names that need its side", async () => {
  const rust = await readFile(new URL("../../src/fork/kit.rs", mods), "utf8");
  const parts = [...rust.matchAll(/\("(\w+\.js)", &\[([^\]]+)\]\)/g)];
  expect(parts.length).toBe(5);
  for (const [, file, names] of parts) {
    const has = exported(await readShared(file));
    for (const name of names.matchAll(/"(\w+)"/g)) expect(has, file).toContain(name[1]);
  }
});

test("starter: one file, made of the app's modules and the kit", async () => {
  expect((await readdir(new URL("astrolabe-starter/", mods))).sort()).toEqual(["main.js", "mod.json"]);
  const source = await read("astrolabe-starter/main.js");
  expect([...source.matchAll(/^import [^;]* from "([^"]+)";$/gm)].map((m) => m[1])).toEqual(["gpui-kit", "gpui-base", "herdr", "astrolabe"]);
  // What the filter's and the rows' own tests ask of a pane that carries the files.
  for (const call of ["commands(cx", "filter.hear(", "filter.keep(", "filter.settle(", "filter.bar(", "filter.area(", "filter.none(", "list.hear(", "list.start(", "list.area(", "list.row("]) expect(source, call).toContain(call);
});
