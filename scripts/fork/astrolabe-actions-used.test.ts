// FORK(astrolabe-actions): an Astrolabe pane runs commands through actions.js, so it can't leave out
// busy, Stop, errors or Try again (docs/fork/interactions.md). A command run any other way fails here,
// unless its line ends with `// raw-exec: why`.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";

const mods = new URL("../../defaults/mods/", import.meta.url);

// The direct commands from before actions.js, per file. Numbers only go down.
const LEFT: Record<string, number> = {
  "astrolabe-asks/main.js": 5,
  "astrolabe-diff/main.js": 1,
  "astrolabe-doc/main.js": 9,
  "astrolabe-projects/main.js": 6,
  "astrolabe-studio/main.js": 2,
};

// These read commands in their background copy, which starts no action.
const OWN_READER = ["astrolabe-cost/main.js", "astrolabe-needs-you/main.js", "astrolabe-trouble/main.js"];

// The lines (from 1) that run a command directly and give no reason. `go.exec(` is actions.js's own.
function direct(source: string): number[] {
  return source.split("\n").flatMap((line, i) => {
    if (/\/\/ raw-exec: \S/.test(line)) return [];
    const code = line.replace(/^\s*(\/\/|\/?\*).*/, "").replace(/\s\/\/ .*/, "");
    return Array(code.match(/(?<![.\w])(?:exec|execStoppable)\s*(?:\?\.)?\(/g)?.length ?? 0).fill(i + 1);
  });
}

test("actions: a direct command is found, and a reason or actions.js excuses it", () => {
  expect(direct('const r = await exec("gh", a);\n// exec("x")\nx = execStoppable(a); // exec( again\nexec("a"), exec("b");')).toEqual([1, 3, 4, 4]);
  expect(direct('await go.exec("gh");\nawait exec("test"); // raw-exec: answers at once\nhc.exec("x")\nreexec("x")')).toEqual([]);
  expect(direct('await exec("test"); // raw-exec:')).toEqual([1]); // a reason, not only the words
});

test("actions: every Astrolabe pane runs its commands through actions.js", async () => {
  const bad: string[] = [], seen = new Set<string>();
  for (const m of (await readdir(mods)).filter((m) => m.startsWith("astrolabe-"))) {
    for (const f of (await readdir(new URL(`${m}/`, mods), { recursive: true })).map(String).filter((f) => f.endsWith(".js") && f !== "actions.js")) {
      const name = `${m}/${f.replaceAll("\\", "/")}`;
      const source = await readFile(new URL(name, mods), "utf8");
      // Under another name a command would slip past the search.
      if (/import \{[^}]*\bexec(Stoppable)? as\b[^}]*\} from "herdr"|import \* as \w+ from "herdr"/.test(source)) bad.push(`${name} imports exec under another name`);
      const lines = direct(source), left = LEFT[name] ?? 0;
      seen.add(name);
      if (lines.length > left) bad.push(`${name}:${lines.join(",")} runs ${lines.length} commands outside action(), and ${left} are allowed. Use action() from actions.js (docs/fork/interactions.md), or end the line with \`// raw-exec: why\`.`);
      if (lines.length < left) bad.push(`${name} is down to ${lines.length}. Lower its number in LEFT (scripts/fork/astrolabe-actions-used.test.ts), or take it out at 0.`);
    }
  }
  for (const name of Object.keys(LEFT)) if (!seen.has(name)) bad.push(`${name} is gone. Take it out of LEFT.`);
  expect(bad).toEqual([]);
});

// A copy has one queue of commands. A second reader beside actions.js's would take every other one,
// so ⌘. would work only sometimes.
test("actions: a pane that uses actions.js reads its commands through commands()", async () => {
  const bad: string[] = [];
  for (const m of await readdir(mods)) {
    if (m === "astrolabe-kit") continue;
    const files = (await readdir(new URL(`${m}/`, mods))).filter((f) => f.endsWith(".js"));
    const texts = await Promise.all(files.map(async (f) => [f, await readFile(new URL(`${m}/${f}`, mods), "utf8")] as const));
    if (!texts.some(([, s]) => /from "astrolabe(?:\/actions(?:\.js)?)?"/.test(s))) continue;
    for (const [f, src] of texts) {
      if (OWN_READER.includes(`${m}/${f}`)) continue;
      if (/^(?!\s*\/\/).*\bnextCommand\s*\(/m.test(src)) bad.push(`${m}/${f} calls nextCommand(). Use commands(cx, handler) from actions.js.`);
    }
  }
  expect(bad).toEqual([]);
});

// The tests cut methods out of a mod's main.js and hand them what they call, so a name left out of
// an import passes them and fails in the app. Here: whatever a file calls that a file beside it
// exports, it imports or declares.
test("mods: a file imports what it calls from the files beside it", async () => {
  const missing: string[] = [];
  let checked = 0;
  for (const mod of (await readdir(mods)).filter((m) => m.startsWith("astrolabe-") || m === "files").sort()) {
    const files = (await readdir(new URL(`${mod}/`, mods))).filter((f) => f.endsWith(".js"));
    const text = new Map(await Promise.all(files.map(async (f) => [f, await readFile(new URL(`${mod}/${f}`, mods), "utf8")] as const)));
    const exported = new Set([...text.values()].flatMap((s) => [...s.matchAll(/^export (?:async )?(?:function|const|class)\*? (\w+)/gm)].map((m) => m[1])));
    for (const [f, src] of text) {
      const code = src.replace(/^\s*\/\/.*$/gm, "").replace(/\s\/\/ .*$/gm, "");
      for (const name of exported) {
        if (!new RegExp(`(?<![\\w$.#"'\`])${name}\\(`).test(code.replace(new RegExp(`^\\s+(?:async )?${name}\\([^)]*\\) \\{`, "gm"), ""))) continue;
        checked++;
        if (f === "epub.js" && name === "print") continue; // the Python script it holds
        const known = new RegExp(`(?:import\\s*\\{[^}]*\\b${name}\\b[^}]*\\}|(?:function\\*?|const|let|class) ${name}\\b|(?:const|let) [\\[{][^=]*\\b${name}\\b[^=]*[\\]}] =|[(,{] ?${name}\\b(?: = [^,)]*)?(?:, [^()]*)?\\) (?:=>|\\{))`).test(code);
        if (!known) missing.push(`${mod}/${f}: ${name}`);
      }
    }
  }
  expect(checked).toBeGreaterThan(300);
  expect(missing).toEqual([]);
});

test("actions: every pane that uses it reads its keys from init on, or Tab and Stop would do nothing until a run", async () => {
  const deaf: string[] = [];
  for (const m of await readdir(mods)) {
    if (m === "astrolabe-kit") continue;
    const source = await readFile(new URL(`${m}/main.js`, mods), "utf8").catch(() => "");
    const files = (await readdir(new URL(`${m}/`, mods)).catch(() => [])).filter((f) => f.endsWith(".js"));
    const usesActions = (await Promise.all(files.map((f) => readFile(new URL(`${m}/${f}`, mods), "utf8")))).some((s) => /from "astrolabe(?:\/actions(?:\.js)?)?"/.test(s));
    if (usesActions && !/^ {4}(if \([^\n]*\) )?commands\(cx[,)]/m.test(source)) deaf.push(m);
  }
  expect(deaf).toEqual([]);
});
