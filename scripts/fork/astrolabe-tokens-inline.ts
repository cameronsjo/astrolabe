// FORK(astrolabe-tokens): tests evaluate a mod's main.js after stripping its imports, which
// would leave the design tokens (Linear CAM-2798) and their motion helpers unbound. This puts
// tokens.js itself in place of the tokens import line, so a stripped source still draws with the
// real tokens and moves with the real helpers.
import { readFileSync } from "node:fs";

const TOKENS = readFileSync(new URL("../../defaults/shared/tokens.js", import.meta.url), "utf8");
const EXPORTED = [...TOKENS.matchAll(/^export (?:const|function) (\w+)/gm)].map((m) => m[1]);
// tokens.js reads one shared value from "herdr"; a stripped source gets `shared` from the test's
// own stand-ins, or none (calm() then reads false).
const BODY = TOKENS.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
// parts.js (the shared marks) goes in place of its own import line the same way; it draws with the
// source's own `div` and `svg`.
const PARTS = readFileSync(new URL("../../defaults/shared/parts.js", import.meta.url), "utf8");
const PARTS_EXPORTED = [...PARTS.matchAll(/^export (?:const|function) (\w+)/gm)].map((m) => m[1]);
// actions.js (busy, Stop, errors and Try again) goes in the same way; its `exec` and `execStoppable`
// are the test's own.
const ACTIONS = readFileSync(new URL("../../defaults/shared/actions.js", import.meta.url), "utf8")
  // A test that hands in no commands has no reader, so waiting for everything the pane spawned ends.
  .replace("    for (;;) {\n      const text", `    while (typeof nextCommand === "function") {\n      const text`)
  .replace("= copyId();", `= typeof copyId === "function" ? copyId() : 0;`);
const ACTIONS_EXPORTED = [...ACTIONS.matchAll(/^export (?:const|function) (\w+)/gm)].map((m) => m[1]);
const ACTIONS_IMPORT = /^import \{ ([\w, ]+) \} from "(?:\.\/|astrolabe\/)actions(?:\.js)?";[^\n]*\n/m;
// toolbar.js (the two rows at a pane's top), the same way; it draws with actions.js's `reach`.
const TOOLBAR = readFileSync(new URL("../../defaults/shared/toolbar.js", import.meta.url), "utf8");
const TOOLBAR_EXPORTED = [...TOOLBAR.matchAll(/^export (?:const|function) (\w+)/gm)].map((m) => m[1]);
const TOOLBAR_IMPORT = /^import \{ ([\w, ]+) \} from "(?:\.\/|astrolabe\/)toolbar(?:\.js)?";[^\n]*\n/m;
// times.js (ages and days) draws nothing and imports nothing.
const TIMES = readFileSync(new URL("../../defaults/shared/times.js", import.meta.url), "utf8").replace(/^export /gm, "");
const TIMES_IMPORT = /^import \{ ([\w, ]+) \} from "(?:\.\/|astrolabe\/)times(?:\.js)?";[^\n]*\n/m;
const CARD = readFileSync(new URL("../../defaults/shared/card.js", import.meta.url), "utf8");
const CARD_EXPORTED = [...CARD.matchAll(/^export (?:const|function) (\w+)/gm)].map((m) => m[1]);
const CARD_IMPORT = /^import \{ ([\w, ]+) \} from "(?:\.\/|astrolabe\/)card(?:\.js)?";[^\n]*\n/m;
const PARTS_IMPORT = /^import \{ ([\w, ]+) \} from "(?:\.\/|astrolabe\/)parts(?:\.js)?";[^\n]*\n/m;
const IMPORT = /^import \{ ([\w, ]+) \} from "(?:\.\/|astrolabe\/)tokens(?:\.js)?";[^\n]*\n/m;

export function inlineTokens(source: string): string {
  source = source.replace(TIMES_IMPORT, (_line, names: string) => bind("times.js", names, ["age", "ago"], TIMES));
  source = source.replace(CARD_IMPORT, (_line, names: string) => bind("card.js", names, CARD_EXPORTED, drawing(CARD)));
  return inlineParts(source.replace(TOOLBAR_IMPORT, (_line, names: string) => bind("toolbar.js", names, TOOLBAR_EXPORTED, drawing(TOOLBAR))).replace(ACTIONS_IMPORT, (_line, names: string) => bind("actions.js", names, ACTIONS_EXPORTED, drawing(ACTIONS)))).replace(IMPORT, (_line, names: string) => bind("tokens.js", names, EXPORTED, BODY));
}

function inlineParts(source: string): string {
  return source.replace(PARTS_IMPORT, (_line, names: string) => bind("parts.js", names, PARTS_EXPORTED, drawing(PARTS)));
}

// A shared drawing file's body: its tokens bound, its package imports and exports stripped.
function drawing(source: string): string {
  return source.replace(ACTIONS_IMPORT, (_l, names: string) => bind("actions.js", names, ACTIONS_EXPORTED, drawing(ACTIONS)))
    .replace(IMPORT, (_l, tokens: string) => bind("tokens.js", tokens, EXPORTED, BODY))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
}

function bind(file: string, names: string, exported: string[], body: string): string {
  // Only the names the mod imports are bound, so a token it doesn't use can't shadow its own.
  const unknown = names.split(",").map((n) => n.trim()).filter((n) => n && !exported.includes(n));
  if (unknown.length) throw new Error(`${file} exports no ${unknown.join(", ")}`);
  return `const { ${names} } = (() => {\n${body}\nreturn { ${exported.join(", ")} };\n})();\n`;
}
