// FORK(sidebar-strip): the collapsed sidebar's words, its shared card, and the one command that folds it.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const mods = new URL("../../defaults/mods/", import.meta.url);
const read = (f: string) => readFile(new URL(f, mods), "utf8");

async function strip() {
  const source = inlineTokens(await read("astrolabe-agents/strip.js")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  return new Function(`${source}; return { STRIP_W, marked, doing, summary, listed, brief };`)() as any;
}

test("astrolabe-agents, astrolabe-asks and sheet-side share defaults/shared/card.js", async () => {
  expect((await read("../shared/card.js")).length).toBeGreaterThan(0);
  for (const [m, f] of [["astrolabe-agents", "strip.js"], ["astrolabe-asks", "main.js"], ["sheet-side", "strip-fork.js"]] as const) {
    expect(await read(`${m}/card.js`).catch(() => null)).toBeNull();
    expect(await read(`${m}/${f}`)).toContain('from "astrolabe/card.js"');
  }
});

test("an idle agent has no mark of its own, unless it is the one shown", async () => {
  const { marked } = await strip();
  for (const status of ["blocked", "working", "done", "crashed"]) expect(marked(status, false)).toBe(true);
  expect(marked("idle", false)).toBe(false);
  expect(marked("idle", true)).toBe(true);
});

test("a card says what its agent is doing", async () => {
  const { doing } = await strip();
  const say = (status: string, more = {}, a = {}) => doing({ status, ...a }, status, more);
  expect(say("blocked", { why: "Approval", time: "3m" }, { reason: "permission" })).toBe("Waits for your approval, 3m");
  expect(say("blocked", { why: "Question", time: "" }, { reason: "question" })).toBe("Asks you a question");
  expect(say("blocked", { why: "Pick a color", time: "3m" })).toBe("Pick a color, 3m"); // the agent's own line
  for (const why of ["Approval", "constructor"]) expect(say("blocked", { why }, { reason: "attention" })).toBe(why); // never the app's words for it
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
  expect(doing({ status: "idle" }, "working", { time: "2h" })).toBe("A helper is working");
});

test("a project and an idle count read as one line", async () => {
  const { summary, listed, brief } = await strip();
  expect(summary(["blocked", "working", "working", "done", "idle"])).toBe("1 needs you, 2 working, 1 finished");
  expect(summary(["blocked", "blocked", "crashed"])).toBe("2 need you, 1 stopped");
  expect(summary(["idle"])).toBe("Nothing running");
  expect(listed(["a", "b"])).toBe("a, b");
  expect(brief("Fix\u202e the\n login")).toBe("Fix the login");
  expect(brief("x".repeat(500))).toBe(`${"x".repeat(47)}…`);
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
  const hasStrip = new Function(`${(await read("../shared/card.js")).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "")}; return hasStrip;`)() as any;
  const agents = { type: "block", content: { mod: "astrolabe-agents" } };
  let layout: any = { terminal_menu: "astrolabe-menu", children: [{ id: "sidebar", children: [agents] }] };
  const { foldFor, stripFoot } = new Function("layout", "run", "hasStrip", `${source}; return { foldFor, stripFoot };`)(
    () => layout, (c: string) => ran.push(c), hasStrip) as any;
  const press = foldFor(() => ran.push("upstream"));
  press();
  // A sidebar made of something else has no strip, whatever menus its layout has.
  layout = { terminal_menu: "astrolabe-menu", children: [{ id: "sidebar", children: [{ content: { mod: "my-agents" } }] }] };
  press();
  // Hidden, or outside the sidebar, it is no strip either.
  layout = { children: [{ id: "sidebar", children: [{ ...agents, hidden: true }] }, agents] };
  press();
  expect(ran).toEqual(["astrolabe-agents.fold", "upstream", "upstream"]);
  expect(stripFoot({})).toBeNull();
});
