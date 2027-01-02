// FORK(mods): settings() gives a mod the app's Settings struct as it is. A name the struct doesn't have
// reads as undefined, so a mod that asks for one shows its fallback for ever and nothing fails: the
// script view and the Decisions blocks asked for `font` and never followed the terminal's font.
import { test, expect } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "../..");

test("mods: every setting a shipped mod reads is one the app has", () => {
  const rust = readFileSync(join(root, "src/settings.rs"), "utf8");
  const start = rust.indexOf("pub struct Settings {");
  const fields = new Set([...rust.slice(start, rust.indexOf("\n}", start)).matchAll(/^ {4}pub (\w+):/gm)].map((m) => m[1]));
  expect([...fields]).toEqual(expect.arrayContaining(["font_family", "zoom", "theme"]));
  const files = readdirSync(join(root, "defaults"), { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".js"));
  const reads = files.flatMap((f) => [...readFileSync(join(root, "defaults", f), "utf8").matchAll(/\bsettings\(\)\??\.(\w+)/g)].map((m) => [f.replaceAll("\\", "/"), m[1]]));
  expect(reads.length).toBeGreaterThan(20);
  expect(reads.filter(([, key]) => !fields.has(key))).toEqual([]);
});
