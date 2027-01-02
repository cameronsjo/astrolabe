// The names of panes are plain words (docs/fork/interactions.md, "Names"). The first names of some stay in
// folders, command ids, option keys, comments and the words the palette finds a pane by. No screen shows them.
import { expect, test } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const root = new URL("../../defaults/", import.meta.url);
const read = (file: string) => readFile(new URL(file, root), "utf8");
// Case tells a name from an id: "Studio" is a word on screen, "studio" is a key. A scene is one in any case.
const OLD = /\b(Studio|Folio|Study|Guard Range|X-ray|Asks panel)\b|\b[Ss]cenes?\b/;
// What Talk hears, not what it says.
const HEARD = ["… scene", "scene …"];

// The text a file can put on screen: strings with a capital or a space in them, without comments. A value
// filled in is "…".
export function shown(source: string): string[] {
  const code = source.replace(/^\s*\/\/.*$/gm, "").replace(/\/\*[\s\S]*?\*\//g, "").replace(/([;,{}()\]])\s+\/\/ .*$/gm, "$1");
  return [...code.matchAll(/"((?:[^"\\\n]|\\.)*)"|`((?:[^`\\]|\\.)*)`/g)].map((m) => (m[1] ?? m[2]!).replace(/\$\{[^{}]*\}/g, "…")).filter((s) => /[A-Z ]/.test(s));
}

test("no pane, button or message shows an old name", async () => {
  const files = (await readdir(root, { recursive: true })).map((f) => String(f).replaceAll("\\", "/")).filter((f) => /^(mods|frame|shared)\/.*\.js$/.test(f));
  expect(files.length).toBeGreaterThan(100);
  const bad: string[] = [];
  for (const f of files) for (const s of shown(await read(f))) {
    // `words` in tidy.js: the third of a NAMES row, there so the old word still finds it.
    const words = f === "frame/palette/tidy.js" && /^(new|keep|back) scene arrangement$/.test(s);
    if (OLD.test(s) && !HEARD.includes(s) && !words) bad.push(`${f}: ${s}`);
  }
  expect(bad).toEqual([]);
  expect(shown('a("Open Studio"); // "Folio"\n// "Study"\nb(`the ${x} scene`);')).toEqual(["Open Studio", "the … scene"]);
});

test("mod.json titles and the layout's options are plain, and the old words still find their pane", async () => {
  const titles: string[] = [], words = new Map<string, string>();
  for (const mod of await readdir(new URL("mods/", root))) {
    const json = await read(`mods/${mod}/mod.json`).then(JSON.parse, () => null);
    if (!json) continue;
    if (typeof json.title === "string") titles.push(json.title);
    for (const row of [...(json.palette ?? []), ...(json.commands ?? [])]) {
      titles.push(row.title, ...(row.args?.name ? [row.args.name] : []));
      words.set(mod, `${words.get(mod) ?? ""} ${row.words ?? ""}`);
    }
  }
  const walk = (o: any): void => {
    if (!o || typeof o !== "object") return;
    for (const key of ["label", "description"]) if (typeof o[key] === "string") titles.push(o[key]);
    Object.values(o).forEach(walk);
  };
  walk(JSON.parse(await read("layouts/astrolabe.json")));
  expect(titles.filter((s) => OLD.test(s))).toEqual([]);
  for (const [mod, old] of [["astrolabe-folio", "folio"], ["astrolabe-folio", "study"], ["astrolabe-range", "range"], ["astrolabe-xray", "x-ray"], ["astrolabe-scenes", "scene"]] as const) expect(words.get(mod)!.split(" "), mod).toContain(old);
});

test("the tab row, the pane header and Settings use one name for a pane", async () => {
  const { TOGGLES } = await import("../../defaults/mods/astrolabe-tabs/toggles.js");
  const options = JSON.stringify(JSON.parse(await read("layouts/astrolabe.json")));
  for (const t of TOGGLES as any[]) expect(options, t.key).toContain(`"label":"${t.label} chip"`);
  const own = (mod: string) => read(`mods/${mod}/mod.json`).then((s) => JSON.parse(s).title);
  const chip = (key: string) => (TOGGLES as any[]).find((t) => t.key === key).label;
  expect([chip("studio"), chip("folio")]).toEqual([await own("astrolabe-studio"), await own("astrolabe-folio")]);
  expect(await read("mods/sheet-pane/fork.js")).toContain(`"astrolabe-studio": "${chip("studio")}"`);
  // The shortcuts list makes its rows from command ids.
  const help = await read("mods/help/main.js"), label = new Function(`${help.match(/^function label\([\s\S]*?^}/m)![0]}; return label;`)();
  expect([label("scene.show:1"), label("tab.close")]).toEqual(["pane setup show 1", "tab close"]);
  // A pane setup saved with no name is called after its panes (src/fork/scenes.rs, mod_word).
  const rust = await readFile(new URL("../src/fork/scenes.rs", root), "utf8");
  for (const mod of ["astrolabe-studio", "astrolabe-folio", "astrolabe-range", "astrolabe-xray"]) expect(rust).toContain(`"${mod}" => return "${await own(mod)}".into()`);
});
