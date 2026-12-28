// FORK(sidebar-strip): the collapsed sidebar's words, its shared card, and the one command that folds it.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const mods = new URL("../../defaults/mods/", import.meta.url);
const read = (f: string) => readFile(new URL(f, mods), "utf8");

async function strip() {
  const source = inlineTokens(await read("astrolabe-agents/strip.js")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  return new Function(`${source}; return { STRIP_W, marked, doing, summary, listed };`)() as any;
}

test("the three copies of card.js are one file", async () => {
  const own = await read("astrolabe-agents/card.js");
  for (const m of ["astrolabe-asks", "sheet-side"]) expect(`${m}: ${(await read(`${m}/card.js`)) === own}`).toBe(`${m}: true`);
});

test("an idle agent has no mark of its own, unless it is the one shown or a helper of it waits", async () => {
  const { marked } = await strip();
  for (const status of ["blocked", "working", "done", "crashed"]) expect(marked({ status }, status)).toBe(true);
  expect(marked({ status: "idle" }, "idle")).toBe(false);
  expect(marked({ status: "idle", focused: true }, "idle")).toBe(true);
  expect(marked({ status: "idle" }, "blocked")).toBe(true);
});

test("a card says what its agent is doing", async () => {
  const { doing } = await strip();
  const say = (status: string, more = {}, a = {}) => doing({ status, ...a }, status, more);
  expect(say("blocked", { why: "Approval", time: "3m" })).toBe("Waits for your approval, 3m");
  expect(say("blocked", { why: "Question", time: "" })).toBe("Asks you a question");
  expect(say("blocked", { why: "Pick a color", time: "3m" })).toBe("Pick a color, 3m"); // the agent's own line
  expect(say("blocked")).toBe("Needs you");
  expect(say("working", { time: "8m" })).toBe("Working, 8m");
  const step = (state: string) => ({ name: "x", state });
  expect(say("working", { time: "8m", steps: [step("done"), step("now"), step("todo")] })).toBe("Working, step 2 of 3");
  expect(say("working", { steps: [step("done"), step("done")] })).toBe("Working, step 2 of 2");
  expect(say("working", { time: "8m" }, { stalled: true })).toBe("Stalled, 8m");
  expect(say("done", { time: "1h" })).toBe("Finished, 1h");
  expect(say("crashed")).toBe("Stopped unexpectedly");
  expect(say("idle")).toBe("Idle");
  // Its mark is a helper's: the agent itself is done.
  expect(doing({ status: "done" }, "blocked", { why: null })).toBe("A helper needs you");
});

test("a project and an idle count read as one line", async () => {
  const { summary, listed } = await strip();
  expect(summary(["blocked", "working", "working", "done", "idle"])).toBe("1 needs you, 2 working, 1 finished");
  expect(summary(["blocked", "blocked", "crashed"])).toBe("2 need you, 1 stopped");
  expect(summary(["idle"])).toBe("Nothing running");
  expect(listed(["a", "b"])).toBe("a, b");
  expect(listed(["a", "b", "c", "d", "e", "f", "g", "h"])).toBe("a, b, c, d, e, f and 2 more");
});

// ⌘B (src/window/fork_sidebar.rs), sheet-side's button and the strip's own all end in one function.
test("everything that folds the Astrolabe sidebar runs one command, and other layouts keep upstream's button", async () => {
  const main = await read("astrolabe-agents/main.js");
  expect(main).toContain('else if (text === "fold") toggleSidebar();');
  expect(main).toContain("STRIP_W });");
  expect(JSON.parse(await read("astrolabe-agents/mod.json")).commands.map((c: any) => c.command)).toContain("astrolabe-agents.fold");
  expect(await readFile(new URL("../../src/window/fork_sidebar.rs", import.meta.url), "utf8")).toContain('then_some("astrolabe-agents.fold")');
  const source = (await read("sheet-side/strip-fork.js")).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  const ran: string[] = [];
  let layout: any = { terminal_menu: "astrolabe-menu" };
  const { foldFor, stripFoot } = new Function("layout", "run", "hasStrip", `${source}; return { foldFor, stripFoot };`)(
    () => layout, (c: string) => ran.push(c), (l: any) => l?.terminal_menu === "astrolabe-menu") as any;
  const press = foldFor(() => ran.push("upstream"));
  press();
  layout = { terminal_menu: "sheet-menu" };
  press();
  expect(ran).toEqual(["astrolabe-agents.fold", "upstream"]);
  expect(stripFoot({})).toBeNull();
});
