// FORK(astrolabe-doc): marks.js for the Doc pane's tests, with `env` in place of the app's modules.
// Only what the file imports is in scope, as in the app: a missing import fails here too.
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const mods = new URL("../../defaults/mods/astrolabe-doc/", import.meta.url);

export async function loadMarks(env: Record<string, unknown>) {
  const raw = await readFile(new URL("marks.js", mods), "utf8");
  const files = await Promise.all(["fold.js", "plan.js", "versions.js", "changed.js"].map((f) => import(new URL(f, mods).href)));
  const all: Record<string, unknown> = Object.assign({}, ...files, env);
  const imported = [...raw.matchAll(/^import \{([^}]*)\} from "(?!(?:\.\/|astrolabe\/)(?:tokens|parts)\.js)[^"]+"/gm)].flatMap((m) => m[1].split(",").map((n) => n.trim()));
  const source = inlineTokens(raw).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  return new Function(...imported, `${source}; return { Marks, OtherTabs, changeRows };`)(...imported.map((name) => all[name])) as { Marks: any; OtherTabs: any; changeRows: any };
}
