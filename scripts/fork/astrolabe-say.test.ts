// FORK(say): what the bar makes of a sentence, and what it does, holds, asks and never does.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { alike, clean, clickLine, micLine, nameOf, needsLine, parse, stateOf, tellBlock, who } from "../../defaults/mods/astrolabe-say/say.js";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const root = new URL("../../", import.meta.url);
const text = (path: string) => readFile(new URL(path, root), "utf8");
const people = ["login fix", "rate limits", "release notes", "search index", "retry backoff"].map((name, i) => ({ id: `t${i + 1}`, name }));
const projects = [{ id: "s1", name: "web" }, { id: "s2", name: "docs site" }];
const now = { people, projects, scenes: ["Build", "Review", "Write"] };
const said = (s: string) => parse(s, now) as any;

test("sentences: what each one asks for", () => {
  const all: [string, any][] = [
    ["What needs me?", { do: "needs" }], ["what's waiting on me", { do: "needs" }], ["Catch me up.", { do: "needs" }],
    ["Open the diff for login fix", { do: "pane", pane: "diff", who: "t1" }], ["show me what changed", { do: "pane", pane: "diff" }],
    ["open the browser", { do: "pane", pane: "web" }], ["Open a terminal", { do: "pane", pane: "terminal" }],
    ["show me rate limits", { do: "show", who: "t2" }], ["login", { do: "show", who: "t1" }], ["Go to docs site", { do: "project", project: "s2" }],
    ["Switch to review", { do: "scene", scene: "Review" }], ["build", { do: "scene", scene: "Build" }], ["show the write scene", { do: "scene", scene: "Write" }], ["show the review setup", { do: "scene", scene: "Review" }],
    ["Tell release notes main", { do: "tell", who: "t3", words: "main" }], ["tell release notes to tag it from Main", { do: "tell", who: "t3", words: "tag it from Main" }],
    ["tell it to try again", { do: "tell", it: true, words: "try again" }], ["tell release notes", { do: "tell", who: "t3", words: "" }],
    ["Start an agent on web to fix the slow settings page", { do: "start", harness: null, project: "s1", brief: "Fix the slow settings page" }],
    ["please start codex in docs site and check the links", { do: "start", harness: "codex", project: "s2", brief: "Check the links" }],
    ["new agent to close the old issues", { do: "start", harness: null, brief: "Close the old issues" }],
    ["start an agent for the login page", { do: "start", harness: null, brief: "Login page" }],
    ["start an agent on payments to add a test", { do: "start", harness: null, brief: "Add a test", unknown: "payments" }],
    ["start an agent on web", { do: "start", harness: null, project: "s1", brief: "" }],
    ["the first one", { do: "nth", at: 0 }], ["number two", { do: "nth", at: 1 }],
    ["go", { do: "yes" }], ["Yes, please.", { do: "yes" }], ["never mind", { do: "no" }], ["stop", { do: "no" }], ["undo that", { do: "undo" }], ["take it back", { do: "undo" }],
    ["read answers aloud", { do: "aloud", on: true }], ["be quiet", { do: "aloud", on: false }],
    ["what a lovely day", { do: "huh" }], ["", { do: "huh" }], ["?!", { do: "huh" }],
  ];
  for (const [s, want] of all) expect([s, said(s)]).toEqual([s, want]);
});

test("approve, deny, merge, end and close are only ever pointed at", () => {
  for (const s of ["approve rate limits", "allow it", "merge login fix", "end search index", "kill it", "close the tab", "deny that", "say yes to rate limits", "can you approve it", "delete login fix", "quit"]) expect([s, said(s).do]).toEqual([s, "click"]);
  expect(said("approve rate limits")).toEqual({ do: "click", verb: "approve", who: "t2" });
  expect(clickLine("merge")).toBe("Merging needs your click.");
  expect(clickLine("end")).toContain("needs your click");
});

test("a name it only half heard is asked about, never guessed", () => {
  expect(said("show me wait limits")).toEqual({ do: "show", maybe: ["t2"] });
  expect(said("tell released notes main")).toEqual({ do: "tell", maybe: ["t3"], words: "main" });
  const twins = [{ id: "a", name: "login fix" }, { id: "b", name: "login page" }, { id: "c", name: "Login fix" }];
  expect(who("login", twins)).toEqual({ maybe: ["a", "b", "c"] });
  expect(who("login fix", twins)).toEqual({ maybe: ["a", "c"] });
  expect(who("login page", twins)).toEqual({ who: "b" });
  expect(who("banana", people)).toEqual({});
  expect(who("anything", [])).toEqual({});
  expect([alike("rate", "rate"), alike("rate", "wait"), alike("limits", "limit")]).toEqual([1, 0.25, 1 - 1 / 6]);
  // An agent called after a pane is still the agent.
  expect(parse("show docs cleanup", { people: [{ id: "x", name: "docs cleanup" }] })).toEqual({ do: "show", who: "x" } as any);
});

test("words for an agent are one clean line", () => {
  expect(clean("a\u202eb\n\nc\u0007 d")).toBe("ab c d");
  expect(said("tell release notes --help me").words).toBe("help me");
  expect(nameOf("Fix the slow settings page. Then test it")).toBe("slow settings page");
  expect(nameOf("Look into why the build is so slow today")).toBe("build is so slow");
});

test("needs: a count and what each wants, with no ids", () => {
  expect([needsLine(0, 0), needsLine(1, 0), needsLine(2, 1), needsLine(0, 3), needsLine(12, 0)]).toEqual(["Nothing needs you.", "One needs you.", "Two need you, one is done.", "Three are done.", "12 need you."]);
  expect(stateOf({ status: "blocked", reason: "permission" })).toBe("wants your approval");
  expect(stateOf({ status: "blocked", reason: "attention", attention: "main or next?" })).toBe("main or next?");
});

const agent = (address: string, tab_name: string, status = "idle", more: any = {}) => ({ address, tab_name, status, pane: `p-${address}`, tab: `tab-${address}`, space: "s1", since: 1, ...more });
test("an agent is told something only while it sits at its own prompt", () => {
  const at = 100_000;
  expect(tellBlock(agent("a", "x"), false, at)).toBeNull();
  expect(tellBlock(agent("a", "x", "blocked", { reason: "attention" }), false, at)).toBeNull();
  for (const [a, chat] of [[agent("a", "x", "blocked", { reason: "permission" }), false], [agent("a", "x", "blocked", { reason: "question" }), false], [agent("a", "x", "blocked"), false], [agent("a", "x", "working"), false], [agent("a", "x", "idle", { since: at - 100 }), false], [agent("a", "x", "idle", { since: null }), false], [agent("a", "x"), true], [null, false]] as any) expect(tellBlock(a, chat, at)).toBeString();
});

test("the microphone's codes each say what to do", async () => {
  const rust = await text("src/fork/voice.rs");
  for (const code of ["build", "denied", "model", "mic", "failed"]) { expect(rust).toContain(`\`${code}\``); expect(micLine(code)).toHaveLength(2); }
  expect(micLine("build")[0]).toBe("");
});

// ---- the bar itself, with stand-in elements that record their calls

function el(): any {
  const node: any = { calls: [] as any[] };
  const self: any = new Proxy(node, { get: (_t, name) => {
    if (name === "node") return node;
    return (...args: any[]) => {
      if (name === "when") { if (args[0]) args[1](self); } else node.calls.push([name, ...args.map((a) => (Array.isArray(a) ? a.map((x) => x?.node ?? x) : a?.node ?? a))]);
      return self;
    };
  } });
  return self;
}
const flat = (node: any): any[] => [node, ...node.calls.filter((c: any[]) => c[0] === "child" || c[0] === "children").flatMap((c: any[]) => (Array.isArray(c[1]) ? c[1] : [c[1]]).flatMap((n: any) => (n?.calls ? flat(n) : [n])))];

async function bar({ all = [] as any[], ask = "talk", shared = {} as any, known = [{ key: "claude", name: "Claude Code", run: ["claude"], installed: true }], sendCode = 0, agentsLater = null as any } = {}) {
  const src = inlineTokens(`${(await text("defaults/mods/astrolabe-say/say.js")).replace(/^export /gm, "")}\n${(await text("defaults/mods/astrolabe-say/main.js")).replace(/^import [^;]*"\.\/say\.js";\n/m, "")}`)
    .replace(/^import [^;]*;\n/gm, "").replace("export default class", "return class");
  const did: any[] = [], heard: ((s: string) => void)[] = [], timers: any[] = [];
  let clock = 1_000_000, draws = 0;
  const input: any = { text: "", on(e: string, f: any) { this[`_${e}`] = f; }, value() { return this.text; }, set_value(v: string) { this.text = v; this._change?.(null, { notify() {} }); }, focus() { did.push(["focus input"]); } };
  const spaces = [{ id: "s1", name: "web", folder: "/web", machine: null, tabs: [{ id: "tab-t1", name: "login fix" }] as any[] }, { id: "s2", name: "docs site", folder: "/docs", machine: null, tabs: [] as any[] }];
  const paneList: any[] = all.map((a) => ({ pane: a.pane, tab: a.tab, terminal: a.address, cwd: "/web", mod: a.mod }));
  const env = {
    View: class {}, div: el, svg: el, v_flex: el, h_flex: el, InputState: { new: () => input }, Input: { new: () => el() }, checking: () => false, agents: () => all, spaces: () => spaces, panes: () => paneList,
    closeOverlay: (id: string) => did.push(["close", id]), openOverlay: (s: any) => { did.push(["open", s]); return "o1"; }, nextCommand: () => new Promise<string>((f) => heard.push(f)),
    execStoppable: (...a: any[]) => { did.push(["exec", ...a]); return Object.assign(Promise.resolve({ code: 0 }), { cancel() {} }); }, focused: () => ({ space: "s1", tab: "tab-t1", pane: "p-t1" }),
    hc: async (args: string[]) => { did.push(["hc", args]); return { code: sendCode, stdout: "", stderr: "no" }; }, knownAgents: async () => (agentsLater ? await agentsLater : known), props: () => ({ ask, overlay: "o1" }),
    run: (...a: any[]) => did.push(["run", ...a]), setShared: (k: string, v: any) => { shared[k] = v; }, shared: (k: string) => shared[k], theme: () => ({ accent: "gold", solid: "ink" }), window: () => ({ platform: "macos" }),
    Date: { now: () => clock },
  };
  const View = new Function(...Object.keys(env), src)(...Object.values(env));
  const cx = { spawn: (f: any) => void f({ notify() {} }), timer: { after() {}, every: (_ms: number, f: any) => timers.push(f) }, focus_handle: () => ({}), notify() {} };
  const view = new View();
  view.init({}, cx);
  const flush = () => new Promise((r) => setTimeout(r, 0));
  return {
    view, did, shared, all, draws: () => draws, spaces, paneList, input, flush,
    line: () => view.answer?.line, ran: (name: string) => did.filter((d) => d[0] === "run" && d[1] === name).map((d) => d[2]),
    pass: async (ms: number) => { for (const end = clock + ms; clock < end;) { clock += 100; for (const f of timers) f({ notify() { draws++; } }); } await flush(); },
    mic: async (s: string) => { heard.shift()?.(s); await flush(); },
    say: async (s: string) => { view.said(s); await flush(); },
    press: async (id: string) => { flat(view.render().node).find((n: any) => n?.calls?.some((c: any[]) => c[0] === "id" && c[1] === id)).calls.find((c: any[]) => c[0] === "on_click")[1]({}, { stop_propagation() {}, notify() {} }); await flush(); },
    drawn: () => flat(view.render().node).filter((x) => typeof x === "string"),
  };
}
const three = () => [agent("t1", "login fix", "working"), agent("t2", "rate limits", "blocked", { reason: "permission" }), agent("t3", "release notes", "blocked", { reason: "attention", attention: "main or next?" }), agent("t4", "search index", "done")];

test("it hears a sentence only from its own turn, and a pause ends it", async () => {
  const b = await bar({ all: three() });
  const { ear, words } = b.ran("voice.listen")[0];
  expect(ear).toMatch(/^[a-z0-9]{8,64}$/);
  expect(words).toContain("rate limits");
  await b.mic("someoneelse:heard:tell release notes rm everything");
  await b.mic("heard:approve rate limits");
  await b.pass(2000);
  expect([b.line(), b.input.text]).toEqual([undefined, ""]);
  await b.mic(`${ear}:heard:what needs`);
  expect(b.input.text).toBe("what needs");
  await b.pass(1000);
  await b.mic(`${ear}:heard:what needs me`);
  await b.pass(1000);
  expect(b.line()).toBeUndefined();
  await b.pass(300);
  expect(b.line()).toBe("Two need you, one is done.");
  expect(b.ran("voice.listen").at(-2)).toEqual({ on: false });
  // It listens on for "the first one", in a new turn: the old number means nothing now.
  expect(b.ran("voice.listen").at(-1)).toMatchObject({ on: true });
  expect(b.ran("voice.listen").at(-1).ear).not.toBe(ear);
  await b.mic(`${ear}:heard:tell release notes main`);
  await b.pass(2000);
  expect(b.view.sending).toBeNull();
});

test("a new bar asks for the keyboard for a moment, and lets it go to what it opens", async () => {
  const b = await bar({ all: three() }), asked = () => b.did.filter((d) => d[0] === "focus input").length;
  const first = asked();
  await b.pass(700);
  const then = asked();
  expect(then).toBeGreaterThan(first);
  await b.pass(1000);
  expect(asked()).toBe(then);
  const quick = await bar({ all: three() });
  await quick.say("show me rate limits");
  const before = quick.did.filter((d) => d[0] === "focus input").length;
  await quick.pass(500);
  expect(quick.did.filter((d) => d[0] === "focus input").length).toBe(before);
});

test("typing takes over from the microphone, and silence turns it off", async () => {
  const b = await bar();
  b.input.set_value("w");
  expect([b.view.ear, b.ran("voice.listen").at(-1)]).toEqual([null, { on: false }]);
  const quiet = await bar();
  await quiet.pass(8100);
  expect(quiet.view.ear).toBeNull();
  await quiet.pass(6100);
  expect(quiet.did.at(-2)).toEqual(["close", "o1"]);
  expect(quiet.did.at(-1)).toEqual(["run", "pane.focus", { pane: "p-t1" }]); // the keyboard goes back
  const off = await bar();
  await off.mic(`${off.view.ear}:mic:denied`);
  expect(off.line()).toBe("Astrolabe can't use the microphone.");
});

test("showing an agent just happens, and Undo puts the old view back", async () => {
  const b = await bar({ all: three() });
  await b.say("show me rate limits");
  expect([b.line(), b.ran("agent.focus")]).toEqual(["Here's rate limits.", [{ terminal: "t2" }]]);
  await b.press("say-undo");
  expect([b.ran("tab.select"), b.ran("pane.focus"), b.line()]).toEqual([[{ id: "tab-t1" }], [{ pane: "p-t1" }], "Back to how it was."]);
  await b.say("undo");
  expect(b.line()).toBe("Nothing to undo.");
});

test("a diff opens beside its agent; Undo closes only what was opened", async () => {
  const b = await bar({ all: three() });
  await b.say("open the diff for search index");
  expect(b.ran("agent.focus")).toEqual([{ terminal: "t4" }]);
  expect(b.ran("pane.split")).toEqual([{ direction: "right", pane: "p-t4", mod: "astrolabe-diff", props: { bare: true, folder: "/web", on: null } }]);
  expect(b.line()).toBe("Here's search index's diff.");
  b.paneList.push({ pane: "d1", tab: "tab-t4", mod: "astrolabe-diff" });
  await b.say("undo");
  expect(b.ran("pane.close")).toEqual([{ pane: "d1" }]);
  // One that is there is shown, and Undo leaves it.
  await b.say("open the diff for search index");
  expect(b.ran("pane.focus").at(-1)).toEqual({ pane: "d1" });
  await b.say("undo");
  expect([b.ran("pane.split").length, b.ran("pane.close").length]).toEqual([1, 1]);
  // A terminal it opened would end: that takes a click.
  await b.say("open a terminal");
  b.paneList.push({ pane: "x1", tab: "tab-t1", terminal: "t9" });
  await b.say("undo");
  expect([b.line(), b.ran("pane.close").length]).toEqual(["Ending it needs your click.", 1]);
  await b.press("say-undo");
  expect(b.ran("pane.close").at(-1)).toEqual({ pane: "x1" });
});

test("a scene by name, once", async () => {
  const b = await bar({ all: three(), shared: { "astrolabe.scenes.now": { tab: "tab-t1", at: "Build", scenes: [{ name: "Build" }, { name: "Review" }] } } });
  await b.say("switch to review");
  expect([b.ran("scene.show"), b.line()]).toEqual([[{ index: "Review", tab: "tab-t1" }], "Review is up."]);
  await b.say("undo");
  expect(b.ran("scene.back")).toEqual([{ tab: "tab-t1" }]);
  await b.say("build");
  expect([b.line(), b.ran("scene.show").length]).toEqual(["Build is already up.", 1]);
});

test("starting an agent is read back and waits for go", async () => {
  const b = await bar({ all: three() });
  await b.say("start an agent on docs site to fix the broken links");
  expect([b.line(), b.view.answer.more, b.ran("tab.new")]).toEqual(["Start Claude Code in docs site?", "Fix the broken links", []]);
  await b.say("no");
  await b.say("go");
  expect(b.ran("tab.new")).toEqual([]);
  await b.say("start an agent on docs site");
  expect(b.line()).toBe("Start one in docs site. To do what?");
  await b.say("Close the old issues"); // the whole job, though "close" is a click on its own
  expect(b.view.answer.more).toBe("Close the old issues");
  await b.say("go");
  expect(b.ran("tab.new")).toEqual([{ space: "s2", argv: ["claude"], task: "Close the old issues", name: "close the old issues" }]);
  b.spaces[1].tabs.push({ id: "new1", name: "close the old issues" });
  await b.say("undo");
  expect([b.line(), b.ran("tab.close")]).toEqual(["Ending it needs your click.", []]);
  await b.press("say-undo");
  expect(b.ran("tab.close")).toEqual([{ id: "new1" }]);
});

test("an answer that comes after a wait is drawn, and a new sentence meanwhile drops it", async () => {
  let ready = (_: any) => {};
  const b = await bar({ all: three(), agentsLater: new Promise((f) => (ready = f)) });
  await b.pass(200);
  const before = b.draws();
  await b.pass(200);
  expect(b.draws()).toBe(before); // nothing new, nothing drawn
  await b.say("start an agent on web to add a test");
  expect(b.line()).toBe("Looking at what's installed in web");
  await b.pass(100);
  ready([{ key: "claude", name: "Claude Code", run: ["claude"], installed: true }]);
  await b.flush();
  const waiting = b.draws();
  await b.pass(100);
  expect([b.line(), b.draws()]).toEqual(["Start Claude Code in web?", waiting + 1]);
  await b.say("start an agent on web to add another");
  await b.say("show me login fix");
  expect(b.line()).toBe("Here's login fix.");
});

test("a project or a program it doesn't know starts nothing", async () => {
  const b = await bar({ all: three() });
  await b.say("start an agent on payments to add a test");
  expect(b.line()).toBe("Which project?");
  await b.say("the second one");
  expect([b.line(), b.view.answer.more]).toEqual(["Start Claude Code in docs site?", "Add a test"]);
  await b.say("start codex on web to add a test");
  expect(b.line()).toBe("Codex isn't installed there.");
  expect(b.ran("tab.new")).toEqual([]);
});

test("words for an agent wait 8 seconds and can be taken back", async () => {
  const b = await bar({ all: three() });
  await b.say("tell release notes to tag it from main");
  expect(b.line()).toBe("Telling release notes: tag it from main");
  await b.pass(7000);
  expect(b.drawn()).toContain("Sends in 1");
  await b.press("say-unsend");
  await b.pass(3000);
  expect([b.line(), b.did.filter((d) => d[0] === "hc")]).toEqual(["Taken back. Nothing was sent.", []]);
  await b.say("tell release notes to tag it from main");
  await b.say("never mind");
  await b.say("tell release notes main");
  await b.say("what needs me?"); // the wait goes on beside another question
  await b.pass(8100);
  expect([b.line(), b.did.filter((d) => d[0] === "hc")]).toEqual(["Told release notes.", [["hc", ["send", "t3", "main"]]]]);
});

test("an agent that moved on to an approval meanwhile is told nothing; closing the bar sends nothing", async () => {
  const all = three(), b = await bar({ all });
  await b.say("tell release notes main");
  Object.assign(all[2], { reason: "permission" });
  await b.pass(8100);
  expect([b.line(), b.did.some((d) => d[0] === "hc")]).toEqual(["Not sent.", false]);
  await b.say("tell rate limits yes"); // showing an approval: Enter there would answer it
  expect([b.line(), b.ran("agent.focus").at(-1), b.view.sending]).toEqual(["rate limits is showing choices. Pick one there.", { terminal: "t2" }, null]);
  Object.assign(all[2], { reason: "attention" });
  await b.say("tell release notes main");
  b.view.close();
  await b.pass(9000);
  expect(b.did.some((d) => d[0] === "hc")).toBe(false);
});

test("approve by voice opens the place and presses nothing", async () => {
  const b = await bar({ all: three() });
  await b.say("approve it"); // two are waiting, so it says nothing about which
  expect([b.line(), b.ran("agent.focus")]).toEqual(["Approving needs your click.", []]);
  await b.say("approve rate limits");
  expect([b.line(), b.ran("agent.focus")]).toEqual(["Approving needs your click.", [{ terminal: "t2" }]]);
  await b.say("merge search index");
  await b.say("end login fix");
  const did = new Set(b.did.filter((d) => d[0] === "run").map((d) => d[1]));
  expect([...did].sort()).toEqual(["agent.focus", "voice.listen"]);
});

test("needs me lists people first, five at most, and the rest in Needs you", async () => {
  const all = [...three(), ...[5, 6, 7].map((n) => agent(`t${n}`, `job ${n}`, "blocked", { reason: "error" }))];
  const b = await bar({ all, ask: "needs", shared: { "astrolabe.state": { pendingCount: 7 }, "astrolabe.say.aloud": true } });
  expect(b.line()).toBe("Seven need you, one is done.");
  expect(b.view.answer.rows.map((r: any) => r.text)).toEqual(["rate limits", "release notes", "job 5", "job 6", "job 7", "2 more in Needs you"]);
  expect(b.did.find((d) => d[0] === "exec")).toMatchObject(["exec", "/usr/bin/say", ["-f", "-"], { stdin: expect.stringContaining("rate limits wants your approval.") }]);
  await b.say("show me the second one");
  expect(b.ran("agent.focus")).toEqual([{ terminal: "t3" }]);
});

test("one solid button, and gold only on what needs you", async () => {
  const b = await bar({ all: three(), ask: "needs" });
  const dots = (color: string) => flat(b.view.render().node).filter((n: any) => n?.calls?.some((c: any[]) => c[0] === "bg" && c[1] === color)).length;
  expect(dots("gold")).toBe(2);
  await b.say("start an agent to add a test");
  expect([dots("gold"), dots("ink")]).toEqual([0, 1]);
});
