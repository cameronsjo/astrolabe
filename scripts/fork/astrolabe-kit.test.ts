// FORK(mod-kit): `import { … } from "astrolabe"`: the kit hands on every shared part, its types name
// what it exports, and the starter is made of nothing else. The copies themselves are held equal by each
// part's own test; src/mods/render_tests/fork_kit.rs draws the starter in the app's own runtime.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const mods = new URL("../../defaults/mods/", import.meta.url);
const read = (file: string) => readFile(new URL(file, mods), "utf8");
const exported = (source: string) => [...source.matchAll(/^export (?:async )?(?:const|function|class) (\w+)/gm)].map((m) => m[1]);

test("kit: it hands on every file beside it, and no two export the same name", async () => {
  const files = (await readdir(new URL("astrolabe-kit/", mods))).filter((f) => f !== "kit.js").sort();
  const kit = await read("astrolabe-kit/kit.js");
  expect([...kit.matchAll(/^export \* from "\.\/([^"]+)";/gm)].map((m) => m[1]).sort()).toEqual(files);
  // With `export *` a name in two files is in neither.
  const names = (await Promise.all(files.map(async (f) => exported(await read(`astrolabe-kit/${f}`))))).flat();
  expect(names.filter((n, i) => names.indexOf(n) !== i)).toEqual([]);
});

test("kit: each file is the one the panes carry", async () => {
  const from: Record<string, string> = { "tokens.js": "astrolabe-asks", "parts.js": "astrolabe-agents", "actions.js": "astrolabe-guide", "toolbar.js": "astrolabe-doc", "rowkeys.js": "astrolabe-guide", "rowfilter.js": "files", "find.js": "astrolabe-doc", "times.js": "astrolabe-asks" };
  for (const f of (await readdir(new URL("astrolabe-kit/", mods))).filter((f) => f !== "kit.js")) expect(await read(`astrolabe-kit/${f}`), f).toBe(await read(`${from[f]}/${f}`));
});

test("kit: astrolabe.d.ts names what it exports, no more and no less", async () => {
  const types = await readFile(new URL("../astrolabe.d.ts", mods), "utf8");
  const files = (await readdir(new URL("astrolabe-kit/", mods))).filter((f) => f !== "kit.js");
  const names = (await Promise.all(files.map(async (f) => exported(await read(`astrolabe-kit/${f}`))))).flat();
  expect(exported(types).sort()).toEqual(names.sort());
});

test("kit: the app knows the names that need its side", async () => {
  const rust = await readFile(new URL("../../src/fork/kit.rs", mods), "utf8");
  const parts = [...rust.matchAll(/\("(\w+\.js)", &\[([^\]]+)\]\)/g)];
  expect(parts.length).toBe(5);
  for (const [, file, names] of parts) {
    const has = exported(await read(`astrolabe-kit/${file}`));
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
