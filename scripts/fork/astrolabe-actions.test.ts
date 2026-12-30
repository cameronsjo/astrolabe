// FORK(astrolabe-actions): the shared button behind everything a pane runs (actions.js): the clock,
// the lock, Stop, the limit, errors and Try again, on a hand-turned clock and stand-in commands.
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const mods = new URL("../../defaults/mods/", import.meta.url);
const T = { foreground: "#f", dim: "#d", muted: "#m", raised: "#r", accent: "#a", blocked: "#b", done: "#g", working: "#w", hover: "#h", background: "#0" };

// A stand-in element that keeps its text, ids and clicks.
function el(): any {
  const node: any = { id: null, click: null, kids: [] as any[] };
  const self: any = new Proxy(node, { get: (_t, name) => {
    if (name === "node") return node;
    return (...a: any[]) => {
      if (name === "when") { if (a[0]) a[1](self); }
      else if (name === "id") node.id = a[0];
      else if (name === "on_click") node.click = a[0];
      else if (name === "track_focus") node.handle = a[0];
      else if (name === "children") for (const x of a[0]) node.kids.push(x?.node ?? x);
      else if (name === "child" && a[0] == null) throw new TypeError("child(value) expects an element"); // as the app does
      else if (name === "child") node.kids.push(a[0]?.node ?? a[0]);
      return self;
    };
  } });
  return self;
}
const flat = (n: any): any[] => (n === null || n === undefined ? [] : typeof n === "string" ? [n] : [n, ...n.kids.flatMap(flat)]);
const words = (e: any) => flat(e?.node).filter((n) => typeof n === "string");
const ids = (e: any) => flat(e?.node).filter((n) => n?.click).map((n) => n.id);

// The file on a clock the test turns, with commands the test answers.
function world() {
  let now = 1_000_000;
  let timers: { at: number; fn: (cx: any) => void }[] = [];
  const calls: any[] = [];
  const copied: string[] = [];
  const settle = async () => { for (let i = 0; i < 20; i++) await Promise.resolve(); };
  // The keyboard: who has it is the handle that took it last.
  let keyboard: any = null;
  const focus_handle = () => { const h: any = { focus: () => { keyboard = h; }, is_focused: () => keyboard === h }; return h; };
  const blur = () => { keyboard = null; };
  const cx: any = { focus_handle, notify() {}, spawn: (f: any) => void f(cx), write_to_clipboard: (s: string) => copied.push(s), timer: { after: (ms: number, fn: any) => { timers.push({ at: now + ms, fn }); } } };
  const command = (stoppable: boolean) => (cmd: string, args: string[], opts: any) => {
    const call: any = { cmd, args, opts, stoppable, cancelled: false };
    const work: any = new Promise((ok, no) => { call.answer = ok; call.reject = no; });
    work.cancel = () => { call.cancelled = true; if (!call.stuck) call.answer(null); };
    calls.push(call);
    return work;
  };
  const clock = { now: () => now };
  const names = "action, load, actions, commands, failure, elapsed, span, plain, reach, CLOCK";
  // Two copies of the mod, as two of its panes are: each has its own commands.
  let copy = 0;
  const queues = [0, 1].map(() => {
    const waiting: string[] = [];
    let next: any = null;
    return {
      take: () => (waiting.length ? Promise.resolve(waiting.shift()) : new Promise((ok) => { expect(next).toBeNull(); next = ok; })), // one reader
      send: (text: string) => { const ok = next; next = null; if (ok) ok(text); else waiting.push(text); },
    };
  });
  const send = async (text: string) => { queues[copy].send(text); await settle(); };
  const inCopy = (n: number) => { copy = n; };
  const lib = new Function("div", "svg", "exec", "execStoppable", "settings", "Date", "nextCommand", "copyId", `${inlineTokens(`import { ${names} } from "./actions.js";\n`)}return { ${names} };`)(
    el, el, command(false), command(true), () => ({ font_family: "Mono" }), clock, () => queues[copy].take(), () => copy);
  const pass = async (ms: number) => {
    const until = now + ms;
    for (;;) {
      const next = timers.filter((t) => t.at <= until).sort((a, b) => a.at - b.at)[0];
      if (!next) break;
      timers = timers.filter((t) => t !== next);
      now = next.at;
      next.fn(cx);
      await settle();
    }
    now = until;
  };
  const press = async (e: any, id: string) => { flat(e.node).find((n) => n?.id === id && n.click).click({}, cx); await settle(); };
  return { ...lib, cx, calls, copied, pass, press, settle, send, inCopy, blur, now: () => now };
}
const SPEC = { id: "r", label: "Recap", doing: "Recapping", done: "Recapped", limit: 600_000, stopped: "Nothing was saved." };

test("actions: shared actions.js has no per-mod duplicates, and the file reaches only the two ways to run a command", async () => {
  const canonical = await readFile(new URL("../shared/actions.js", mods), "utf8");
  for (const m of await readdir(mods)) {
    const copy = await readFile(new URL(`${m}/actions.js`, mods), "utf8").catch(() => null);
    expect(copy, `${m}/actions.js should use astrolabe/actions.js`).toBeNull();
  }
  expect(canonical.match(/^import [^\n]*$/gm)!.slice(0, 2)).toEqual(['import { div, svg } from "gpui-kit";', 'import { copyId, exec, execStoppable, nextCommand, settings } from "herdr";']);
});

test("actions: a pane that leaves out a required word doesn't load", () => {
  const w = world();
  for (const word of ["id", "label", "doing", "stopped", "limit", "run"]) {
    expect(() => w.action({ ...SPEC, run() {}, [word]: undefined }), word).toThrow(word);
  }
  expect(() => w.action({ ...SPEC, run() {}, limit: 600_001 })).toThrow("limit");
  expect(() => w.load({ id: "l", doing: "Reading", limit: 1000, run() {} })).toThrow("failed");
  expect(() => w.actions({ ...SPEC })).toThrow("run");
});

test("actions: the clock: pressed, then a spinner with Stop, then the time, then a tick", async () => {
  const w = world();
  const a = w.action({ ...SPEC, run: async (go: any) => (await go.exec("claude", ["-p"])).stdout });
  expect(words(a.view(T))).toEqual(["Recap"]);
  await w.press(a.view(T), "r");
  // Held down: no spinner yet, and nothing to press twice.
  expect([words(a.view(T)), ids(a.view(T))]).toEqual([["Recap"], []]);
  expect(a.start(w.cx)).toBe(false);
  expect(w.calls.length).toBe(1);
  await w.pass(300);
  expect(words(a.view(T))).toEqual(["Recapping", "Stop"]);
  await w.pass(4_700);
  expect(words(a.view(T))).toEqual(["Recapping", "0:05", "Stop"]);
  await w.pass(60_000);
  expect(words(a.view(T))).toEqual(["Recapping", "1:05", "Stop"]);
  w.calls[0].answer({ code: 0, stdout: "out", stderr: "" });
  await w.settle();
  expect([words(a.view(T)), a.value]).toEqual([["✓ Recapped"], "out"]);
  await w.pass(2_000);
  expect(words(a.view(T))).toEqual(["Recap"]);
});

test("actions: Stop ends the command, runs nothing after it, and says what is left", async () => {
  const w = world();
  let after = false;
  const a = w.action({ ...SPEC, run: async (go: any) => { try { await go.exec("claude"); } catch (e) { await go.exec("cleanup"); } after = true; } });
  a.start(w.cx);
  await w.pass(1_000);
  w.calls[0].stuck = true; // takes a moment to end
  await w.press(a.view(T), "r-stop");
  expect(w.calls[0].cancelled).toBe(true);
  expect([words(a.view(T)), ids(a.view(T))]).toEqual([["Stopping"], []]);
  w.calls[0].answer(null);
  await w.settle();
  expect(words(a.view(T))).toEqual(["Recap", "Stopped. Nothing was saved."]);
  expect([after, w.calls.length]).toEqual([false, 1]);
});

test("commands: ⌘. presses each Stop on screen, and nothing else", async () => {
  const w = world();
  const run = async (go: any) => (await go.exec("claude", [])).stdout;
  const [a, b] = ["a", "b"].map((id) => w.action({ ...SPEC, id, run }));
  const read = w.load({ id: "read", doing: "Reading", limit: 60_000, failed: "No answer.", run });
  // Pressed with nothing running and nothing listening: it waits for the first run, and isn't for it.
  await w.send(`stop:${w.now() - 1}`);
  for (const x of [a, b]) x.start(w.cx);
  read.tick(w.cx);
  await w.pass(1_000);
  for (const x of [a, b]) x.view(T);
  await w.settle();
  expect([a.state, b.state]).toEqual(["working", "working"]);
  // The pane now shows something else, so b is no longer drawn. The slow read now has its Stop.
  await w.pass(4_500);
  a.view(T);
  read.pane(T);
  await w.send(`stop:${w.now()}`);
  expect([a.state, b.state, read.state]).toEqual(["stopped", "working", "stopped"]);
  // The next read is routine, and draws no Stop of its own.
  read.at = w.now();
  read.tick(w.cx);
  await w.pass(400);
  expect(read.stale(T)).toBeNull();
  b.view(T);
  await w.send(`stop:${w.now()}`);
  expect([b.state, read.state]).toEqual(["stopped", "working"]);
});

test("commands: a run still going redraws every second, so its Stop counts as on screen", async () => {
  const w = world();
  let drawn = 0;
  const a = w.action({ ...SPEC, run: async (go: any) => { await go.exec("claude", []); } });
  w.cx.notify = () => { drawn += 1; a.view(T); };
  a.start(w.cx);
  await w.pass(3_900);
  expect(drawn).toBeGreaterThan(3);
  await w.send(`stop:${w.now()}`);
  expect(a.state).toBe("stopped");
});

test("commands: two panes of one mod: ⌘. in one leaves the other's work alone", async () => {
  const w = world();
  const run = async (go: any) => { await go.exec("claude", []); };
  const a = w.action({ ...SPEC, run }), b = w.action({ ...SPEC, run });
  a.start(w.cx);
  await w.settle();
  w.inCopy(1);
  b.start(w.cx);
  await w.pass(1_000);
  b.view(T);
  w.inCopy(0);
  a.view(T);
  w.inCopy(1);
  await w.send(`stop:${w.now()}`);
  expect([a.state, b.state]).toEqual(["working", "stopped"]);
  w.inCopy(0);
  await w.send(`stop:${w.now()}`);
  expect(a.state).toBe("stopped");
});

test("commands: a pane's own commands and Stop share one reader, and one failure doesn't end it", async () => {
  const w = world();
  const heard: string[] = [];
  const a = w.action({ ...SPEC, run: async (go: any) => { await go.exec("claude", []); } });
  w.commands(w.cx, (text: string) => { heard.push(text); if (text === "bad") throw new Error("no"); });
  a.start(w.cx); // `take` in world() fails a second reader
  expect(() => w.commands(w.cx, () => {})).toThrow("before the pane's first run");
  for (const text of ["bigger-text", "bad", "stop:x"]) await w.send(text);
  await w.pass(1_000);
  a.view(T);
  expect([heard, a.state]).toEqual([["bigger-text", "bad", "stop:x"], "working"]);
  await w.send(`stop:${w.now()}`);
  expect([heard.length, a.state]).toEqual([3, "stopped"]);
});

test("actions: work that won't end still reads as stopped, and its late answer changes nothing", async () => {
  const w = world();
  const a = w.action({ ...SPEC, run: (go: any) => go.exec("claude") });
  a.start(w.cx);
  w.calls[0].stuck = true;
  a.stop(w.cx);
  await w.pass(3_000);
  expect(a.state).toBe("stopped");
  a.start(w.cx);
  w.calls[0].answer({ code: 0, stdout: "old", stderr: "" });
  await w.settle();
  expect([a.state, a.value]).toEqual(["working", undefined]);
});

test("actions: at the limit it stops itself, says so, and Try again runs it with the same arguments", async () => {
  const w = world();
  const a = w.action({ ...SPEC, run: (go: any, session: string) => go.exec("claude", [session]) });
  a.start(w.cx, "s1");
  await w.pass(600_000);
  expect(w.calls[0].cancelled).toBe(true);
  expect(words(a.view(T))).toEqual(["Stopped after 10 minutes. Nothing was saved.", "Try again"]);
  await w.press(a.view(T), "r-again");
  expect(w.calls[1].args).toEqual(["s1"]);
});

test("actions: a failure is one sentence, with the raw output behind Details and Copy", async () => {
  const w = world();
  const a = w.action({ ...SPEC, run: (go: any) => go.must("gh", ["pr"], {}, "GitHub didn't answer.") });
  a.start(w.cx);
  await w.settle();
  w.calls[0].answer({ code: 1, stdout: "", stderr: `\x1b[31mno\u202e route\n${"😀".repeat(5_000)}` });
  await w.settle();
  expect(words(a.view(T))).toEqual(["GitHub didn't answer.", "Try again", "Details"]);
  await w.press(a.view(T), "r-details");
  await w.press(a.view(T), "r-copy");
  expect(w.copied[0].startsWith("no route\n😀")).toBe(true); // no colour codes, nothing that turns the text around
  expect(Array.from(w.copied[0]).length).toBe(4_000);
  expect(words(a.view(T))).toContain("Copied");
  // An error with no sentence of its own gets one, never the raw text.
  const b = w.action({ ...SPEC, run: async () => { throw new Error("ENOENT"); } });
  b.start(w.cx);
  await w.settle();
  expect(words(b.view(T))).toEqual(["Recap didn't work.", "Try again", "Details"]);
});

test("actions: once it saves, or runs on another machine, there is no Stop and closing the pane doesn't end it", async () => {
  const w = world();
  const a = w.action({ ...SPEC, run: async (go: any) => { await go.exec("claude"); go.commit(); await go.exec("mv"); } });
  a.start(w.cx);
  await w.settle();
  w.calls[0].answer({ code: 0, stdout: "", stderr: "" });
  await w.pass(1_000);
  expect([w.calls[0].stoppable, w.calls[1].stoppable]).toEqual([true, false]);
  expect(words(a.view(T))).toEqual(["Recapping"]);
  expect(w.calls[1].opts.timeout).toBe(600_000); // not exec's own 30 s
  await w.pass(600_000); // the limit doesn't cut a save in half
  expect(a.state).toBe("saving");
  const b = w.action({ ...SPEC, run: (go: any) => go.exec("git", ["push"], { on: "studio" }) });
  b.start(w.cx);
  await w.pass(1_000);
  expect([w.calls[2].stoppable, w.calls[2].opts.on, ids(b.view(T))]).toEqual([false, "studio", []]);
  await w.pass(603_000);
  expect(words(b.view(T))[0]).toBe("No answer in 10 minutes. It may still be running on the other machine.");
});

test("actions: each key locks only itself, and a button that can't be pressed says why", () => {
  const w = world();
  const by = w.actions({ ...SPEC, run: (go: any) => go.exec("claude") });
  by.of("s1").start(w.cx);
  expect([by.of("s1").busy(), by.of("s2").busy(), by.of("s1") === by.of("s1")]).toEqual([true, false, true]);
  const off = by.of("s2").view(T, { why: "Checks are still running" });
  expect([words(off), ids(off)]).toEqual([["Recap", "Checks are still running"], []]);
});

test("load: the first answer fills the pane, and a failed refresh keeps the old rows", async () => {
  const w = world();
  const l = w.load({ id: "q", doing: "Reading the tracker", limit: 60_000, failed: "The tracker didn't answer.", run: async (go: any) => (await go.must("linear", [], {}, "The tracker didn't answer.")).stdout });
  l.start(w.cx);
  expect(words(l.pane(T))).toEqual([]);
  await w.pass(300);
  expect(words(l.pane(T))).toEqual(["Reading the tracker"]);
  await w.pass(12_000);
  expect(words(l.pane(T))).toEqual(["Still reading the tracker", "0:12", "Stop"]);
  await w.press(l.pane(T), "q-stop");
  expect(words(l.pane(T))).toEqual(["Stopped. Nothing was loaded.", "Try again"]);
  await w.press(l.pane(T), "q-again");
  w.calls[1].answer({ code: 0, stdout: "rows", stderr: "" });
  await w.settle();
  expect([l.pane(T), l.stale(T), l.value]).toEqual([null, null, "rows"]);
  await w.pass(120_000);
  l.start(w.cx);
  await w.settle();
  w.calls[2].reject(new Error("offline"));
  await w.settle();
  expect([l.pane(T), l.value]).toEqual([null, "rows"]);
  expect(words(l.stale(T))).toEqual(["From 2m ago. Couldn't refresh.", "Try again", "Details"]);
  // Try again shows that it runs, and can be stopped.
  await w.press(l.stale(T), "q-again");
  expect(words(l.stale(T))).toEqual(["From 2m ago."]);
  await w.pass(300);
  expect(words(l.stale(T))).toEqual(["Refreshing", "Stop"]);
  await w.press(l.stale(T), "q-stop");
  expect(words(l.stale(T))).toEqual(["From 2m ago. Stopped refreshing.", "Try again"]);
});

test("load: a failure stays through the pane's own next read, and Try again meanwhile shows that one", async () => {
  const w = world();
  const l = w.load({ id: "q", doing: "Reading", limit: 60_000, failed: "No answer.", run: (go: any) => go.must("x", [], {}, "No answer.") });
  l.tick(w.cx);
  w.calls[0].answer({ code: 1, stdout: "", stderr: "boom" });
  await w.settle();
  await w.press(l.pane(T), "q-details");
  l.tick(w.cx);
  await w.pass(1_000);
  expect(words(l.pane(T))).toEqual(["No answer.", "Try again", "Hide details", "Copy", "boom"]);
  await w.press(l.pane(T), "q-again");
  expect(words(l.pane(T))).toEqual(["Reading"]);
  w.calls[1].answer({ code: 0, stdout: "", stderr: "" });
  await w.settle();
  expect([w.calls.length, l.state, l.error, l.pane(T)]).toEqual([2, "ready", null, null]);
});

test("actions: what a stop left behind goes after a while, and a pane that never loaded keeps saying it", async () => {
  const w = world();
  const a = w.action({ ...SPEC, run: (go: any) => go.exec("x") }), l = w.load({ id: "q", doing: "Reading", limit: 60_000, failed: "No answer.", run: (go: any) => go.exec("x") });
  a.start(w.cx); l.start(w.cx); a.stop(w.cx); l.stop(w.cx);
  await w.pass(4_000);
  expect([a.state, l.state]).toEqual(["stopped", "stopped"]);
  await w.pass(9_000);
  expect([a.state, l.state]).toEqual(["ready", "stopped"]);
});

test("load: a routine refresh says nothing until it is slow", async () => {
  const w = world();
  const l = w.load({ id: "q", doing: "Reading", limit: 60_000, failed: "No answer.", run: (go: any) => go.exec("x") });
  l.start(w.cx);
  w.calls[0].answer({ code: 0, stdout: "", stderr: "" });
  await w.settle();
  l.start(w.cx);
  await w.pass(1_000);
  expect(l.stale(T)).toBeNull();
  await w.pass(4_000);
  expect(words(l.stale(T))).toEqual(["Refreshing", "0:05", "Stop"]);
});

test("actions: a failure ends what else was running, and Try again waits for its reason", async () => {
  const w = world();
  const a = w.action({ ...SPEC, run: (go: any) => Promise.all([go.must("a", [], {}, "A failed."), go.exec("b")]) });
  a.start(w.cx);
  w.calls[0].answer({ code: 1, stdout: "", stderr: "" });
  await w.settle();
  expect([a.state, w.calls[1].cancelled]).toEqual(["failed", true]);
  const off = a.view(T, { why: "Checks are still running" });
  expect(words(off)).toEqual(["A failed.", "Try again", "Checks are still running", "Details"]);
  expect(ids(off)).toEqual(["r-details"]);
});

test("astrolabe-timeline: Tab reaches the tab that isn't shown, and only that one", async () => {
  const w = world(), picked: string[] = [];
  const source = await readFile(new URL("astrolabe-timeline/recaplook.js", mods), "utf8");
  const body = /export (function tabBar[^]*?\n})\n/.exec(source)![1];
  const tabBar = new Function("h_flex", "svg", "reach", "headRow", "topTab", "STAR", "LIST", `${body}\nreturn tabBar;`)(el, el, w.reach, (_t: any, id: string) => el().id(id), (_t: any, id: string) => el().id(id), "", "");
  const draw = async (tab: string) => { const e = tabBar(T, { tab, state: "", pick: (id: string) => picked.push(id) }); await w.settle(); return flat(e.node); };
  w.commands(w.cx);
  await draw("timeline");
  await w.send(`tab:${w.now()}`);
  await draw("timeline");
  await w.pass(50);
  const ringed = (await draw("timeline")).filter((n) => n?.handle);
  expect(ringed.map((n) => n.id)).toEqual(["timeline-tab-recap"]);
  ringed[0].click({}, w.cx);
  expect(picked).toEqual(["recap"]);
  expect(ids({ node: (await draw("recap")).at(0) })).toEqual(["timeline-tab-timeline"]);
});

test("astrolabe-timeline: Recap's row offers the full recap once there is one, and only while none is running", async () => {
  const source = await readFile(new URL("astrolabe-timeline/recaplook.js", mods), "utf8");
  const body = /export (function recapBar[^]*?\n})\n/.exec(source)![1];
  const built: string[] = [];
  const w = world(), row = (_t: any, id: string) => el().id(id);
  const recapBar = new Function("div", "reach", "toolRow", "toolButton", `${body}\nreturn recapBar;`)(el, (e: any, t: any, id: string, ...rest: any[]) => { built.push(id); return w.reach(e, t, id, ...rest); }, row, row);
  let opened = 0;
  const full = recapBar(T, { since: "3 more asked since", button: () => { built.push("Update"); return el().child("Update"); }, openFull: () => opened++ });
  expect(words(full)).toEqual(["3 more asked since", "Full recap", "Update"]);
  expect(built).toEqual(["timeline-recap-open", "Update"]); // the order Tab goes in
  flat(full.node).find((n) => n?.id === "timeline-recap-open").click({}, w.cx);
  expect(opened).toBe(1);
  expect(words(recapBar(T, { since: "5 asked so far", button: () => null, openFull: null }))).toEqual(["5 asked so far"]);
  const main = await readFile(new URL("astrolabe-timeline/main.js", mods), "utf8");
  expect(main).toContain("openFull: this.record && !recap.busy() ?");
});

test("actions: Tab moves one ring over the buttons of the pane it was pressed in", async () => {
  const w = world();
  const draw = async () => { const e = el(); for (const id of ["a", "b", "c"]) e.child(w.plain(T, id, id, () => {})); await w.settle(); return flat(e.node).filter((n) => n?.handle).map((n) => n.id); };
  const tab = async (key = "tab", at = w.now()) => { await w.send(`${key}:${at}`); await draw(); await w.pass(50); return draw(); };
  w.commands(w.cx);
  // Until Tab, no button can take the keyboard.
  expect(await draw()).toEqual([]);
  expect([await tab(), await tab(), await tab(), await tab(), await tab("back")]).toEqual([["a"], ["b"], ["c"], ["a"], ["c"]]);
  // One pressed long ago moves nothing, and after a click elsewhere it starts over.
  expect(await tab("tab", w.now() - 5_000)).toEqual(["c"]);
  w.blur();
  expect(await tab()).toEqual(["a"]);
  // Another pane of the mod has its own.
  w.inCopy(1);
  w.commands(w.cx);
  expect(await draw()).toEqual([]);
  expect(await tab("back")).toEqual(["c"]);
  w.inCopy(0);
  expect(await draw()).toEqual(["a"]);
});

test("actions: a button says the same with the ring on it, and one that can't be pressed never gets it", async () => {
  const w = world();
  const a = w.action({ ...SPEC, run: () => 1 });
  w.commands(w.cx);
  for (const options of [{}, { primary: true }, { primary: true, small: true }]) {
    a.button(T, options);
    await w.send(`tab:${w.now()}`);
    const e = a.button(T, options);
    expect([words(e), flat(e.node).filter((n) => n?.handle).map((n) => n.id)]).toEqual([["Recap"], ["r"]]);
    await w.pass(50);
  }
  const off = a.button(T, { why: "No session" });
  expect([words(off), flat(off.node).some((n) => n?.handle)]).toEqual([["Recap", "No session"], false]);
});

test("guide: every state is drawn, from the parts themselves", async () => {
  const w = world();
  const src = inlineTokens(await readFile(new URL("astrolabe-guide/main.js", mods), "utf8")).replace(/^import .*;$/gm, "").replace("export default class", "class");
  const Guide = new Function("View", "div", "svg", "v_flex", "h_flex", "theme", "exec", "execStoppable", "settings", `${src}\nreturn Guide;`)(class {}, el, el, el, el, () => T, null, null, () => ({ font_family: "Mono" }));
  const g = new Guide();
  g.init({}, w.cx);
  // Try again in a cell runs, and the cell is back in its state on the next draw.
  for (const id of ["guide-failed-again", "guide-load-failed-again", "guide-stale-again"]) await w.press(g.render(w.cx), id);
  const seen = words(g.render(w.cx));
  for (const name of ["Ready", "Pressed", "Working", "Working for a while", "Stopping", "Stopped", "Done", "Failed", "Not available", "Loading", "Slow", "Empty", "Nothing matches", "Out of date", "0:42", "✓ Recapped", "Still reading the tracker", "Can't be put back", "Keep it"]) expect(seen).toContain(name);
});
