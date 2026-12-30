// FORK(astrolabe-queue): the Work queue under a theme with the look's colors (queuelook.js), on
// stand-ins that keep what is drawn. The tracker and hand-off rules are pinned in fork-mods.test.ts.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { inlineForkImports } from "./inline-fork-imports.ts";

const dir = new URL("../../defaults/mods/astrolabe-queue/", import.meta.url);
const queue = await import(new URL("queue.js", dir).href);
const THEME = { name: "t", background: "#111111", foreground: "#eeeeee", dim: "#888888", muted: "#999999", border: "#333333", hover: "#222222", raised: "#2a2a2a", accent: "#4488ff", blocked: "#ff8888", popover: "#222222", ansi1: "#cc6666", ansi2: "#66cc66", ansi3: "#cccc66", ansi4: "#6666cc", ansi5: "#cc66cc", ansi6: "#66cccc" };
const LOOK = { needs: "#ffd700", needs_fill: "#ffd700", needs_ink: "#111111", hue1: "#aa0000", hue2: "#00aa00", hue3: "#0000aa" };

const TASKS = [
  { id: "A-1", title: "Ready one", state: "ready", needsSpec: false, pr: null }, { id: "A-2", title: "Wants a spec", state: "ready", needsSpec: true, pr: null },
  { id: "A-3", title: "Stuck", state: "in_progress", needsSpec: false, pr: null }, { id: "A-4", title: "Nobody on it", state: "in_progress", needsSpec: false, pr: null },
  { id: "A-5", title: "Up for review", state: "in_review", needsSpec: false, pr: { number: 7, url: "https://github.com/o/r/pull/7" } },
];
const AGENTS = [{ tab_name: "A-3 stuck", status: "blocked", app: "claude-code", address: "t3" }, { tab_name: "A-5 done", status: "done", app: "codex", address: "t5" }];

// `answers`: what each program says, by its name; a function is called.
const answers: Record<string, any> = {};
const run = (ran: any[]) => {
  const exec = async (cmd: string, args: string[]) => { ran.push([cmd, ...args]); if (answers[cmd]?.throws) throw new Error(answers[cmd].throws); return { code: 0, stdout: "", stderr: "", ...answers[cmd] }; };
  return { exec, execStoppable: (cmd: string, args: string[]) => Object.assign(exec(cmd, args), { cancel() {} }) };
};

async function pane(theme: any) {
  const source = (await inlineForkImports(await readFile(new URL("main.js", dir), "utf8"), dir)).replace(/^import .*;.*$/gm, "").replace(/^import \{[^}]*\} from "[^"]+";/gm, "").replace("export default class", "class");
  const words: string[] = [], ids: string[] = [], clicks = new Map<string, any>(), ran: any[] = [];
  const el = (): any => {
    let id = "";
    const self: any = new Proxy(() => {}, { get: (_t, k) => {
      if (k === "then" || typeof k !== "string") return undefined;
      if (k === "when") return (c: unknown, f: (e: any) => any) => { if (c) f(self); return self; };
      if (k === "id") return (x: string) => { id = x; ids.push(x); return self; };
      if (k === "child") return (x: unknown) => { if (typeof x === "string") words.push(x); return self; };
      if (k === "on_click") return (f: any) => { clicks.set(id, f); return self; };
      return () => self;
    } });
    return self;
  };
  const cx: any = { notify() {}, spawn: (f: any) => f(cx), timer: { every() {}, after() {} }, focus_handle: () => ({}), write_to_clipboard: (s: string) => ran.push(["copied", s]) };
  const env: Record<string, unknown> = {
    ScrollHandle: { new: () => ({ scroll_to_item: (i: number) => ran.push(["scrolled", i]) }) }, rowSpot: el, View: class {}, div: el, svg: el, canvas: el, v_flex: el, h_flex: el, agents: () => AGENTS, appHome: () => "/h", checking: () => true, copyId: () => 1, nextCommand: () => new Promise(() => {}), ...run(ran), focused: () => ({ space: "s1" }),
    props: () => ({ folder: "/r/app" }), readTextFile: async () => answers.setup ?? null, run: (c: string, a: any) => { ran.push([c, a]); }, settings: () => ({ zoom: 1, font_family: "Mono" }), shared: () => null, theme: () => theme,
  };
  const Queue = new Function(...Object.keys(env), `${source}; return Queue;`)(...Object.values(env));
  const view = new Queue();
  view.init({}, cx);
  view.config = { tracker: "Tracker", list: ["q"], start: null, factory: null };
  view.tasks = TASKS;
  return { view, cx, words, ids, clicks, ran, draw: () => { words.length = 0; ids.length = 0; clicks.clear(); view.render(cx); } };
}

test("queue look: the count of what is ready, in words", () => {
  expect([0, 1, 3, 12, 13].map(queue.headline)).toEqual(["Nothing ready to start", "One ready to start", "Three ready to start", "Twelve ready to start", "13 ready to start"]);
  expect(queue.trackOf("in_progress").map((s: any) => s.state)).toEqual(["done", "now", "todo"]);
});

test("queue look: a divider dragged at a cut doesn't flip the rows", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  const at = (width: number) => { p.view.width = width; p.draw(); return p.view.fits.beside; };
  expect([600, 553, 551, 567, 568].map(at)).toEqual([true, true, false, false, true]);
});

test("queue look: each state's tasks, and the way on from each", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  p.view.width = 1180; p.draw();
  for (const w of ["Two ready to start", "5 open · app, from Tracker", "All 5", "Ready 2", "In progress 2", "In review 1", "Needs you", "No agent here", "Open PR 7", "Write the spec first"]) expect(p.words).toContain(w);
  // A finished agent on a task in review doesn't make the task read as done.
  expect(p.words).not.toContain("Done");
  p.clicks.get("queue-row-A-3-agent")({}, p.cx);
  p.clicks.get("queue-row-A-5-pr")({}, p.cx);
  p.clicks.get("queue-row-A-1-codex")({}, p.cx);
  expect(p.ran.map(([c]) => c)).toEqual(["pane.focus", "browser.open", "tab.new"]);
  expect(p.ran[0][1]).toEqual({ terminal: "t3" });
  // Its agent waiting while the task is in review: both ways on.
  AGENTS[1].status = "blocked"; p.draw(); AGENTS[1].status = "done";
  expect(p.ids).toEqual(expect.arrayContaining(["queue-row-A-5-agent", "queue-row-A-5-pr"]));
  // One state alone, and an empty one says so.
  p.clicks.get("queue-chip-in_review")({}, p.cx); p.draw();
  expect(p.ids.filter((i) => /^queue-row-A-\d$/.test(i))).toEqual(["queue-row-A-5"]);
  p.view.tasks = TASKS.slice(0, 1); p.draw();
  expect(p.words).toContain("Nothing in review.");
});

test("queue: Start next hands Claude the first ready task that has a spec, and goes away when there is none", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  const next = p.view.next();
  expect([next.state, Boolean(next.needsSpec)]).toEqual(["ready", false]);
  p.draw(); p.clicks.get("queue-next")({}, p.cx);
  expect(p.ran[0][0]).toBe("tab.new");
  // A double press starts one: the button rests, naming what it started.
  p.clicks.get("queue-next")({}, p.cx);
  const seen = p.ids.length; p.draw();
  expect([p.ran.filter(([c]) => c === "tab.new").length, p.ids.slice(seen).includes("queue-next"), p.words.includes(`Started ${next.id}`)]).toEqual([1, false, true]);
  // Never the same one twice, even when the tracker still calls it ready.
  p.view.pause = null; p.view.handed.clear();
  expect(p.view.next()?.id).not.toBe(next.id);
  p.view.tasks = TASKS.filter((t: any) => t.state !== "ready"); p.draw();
  expect(p.ids).not.toContain("queue-next");
});

test("queue look: status, a failed read and skipped tasks still show", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  p.view.status = { text: "Started.", level: "info" }; p.view.dropped = 2;
  p.view.reads.at = Date.now(); p.view.reads.report(Object.assign(new Error(""), { says: "The tracker didn't answer.", details: "no key" }));
  p.view.config.factory = ["f"]; p.draw();
  for (const w of ["Started.", "From a moment ago. Couldn't refresh.", "Try again", "Details", "2 tasks skipped: no id or a state this pane doesn't show.", "Factory"]) expect(p.words).toContain(w);
});

test("queue look: any other theme, and a pane with no tracker yet, draw as before", async () => {
  const p = await pane(THEME);
  p.draw();
  expect([p.words.includes("5 open · app, from Tracker") && p.ids.includes("queue-chip-ready"), p.words.includes("Two ready to start")]).toEqual([true, false]);
  const bare = await pane({ ...THEME, ...LOOK });
  bare.view.tasks = null; bare.view.config = null; bare.view.missing = true; bare.draw();
  expect(bare.words).toContain("No tracker on this Mac yet.");
});

const rest = async () => { for (let i = 0; i < 40; i++) await Promise.resolve(); };

test("queue: a task handed off keeps its buttons away until the tracker has caught up, and Try again never starts a second agent", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  p.view.width = 1180;
  answers.setup = JSON.stringify({ tracker: "Tracker", list: ["list-it", "{project}"], start: ["start-it", "{id}"] });
  answers["list-it"] = { stdout: JSON.stringify(TASKS.map(({ needsSpec: _, ...t }) => t)) };
  answers["start-it"] = { code: 1, stderr: "no key" };
  p.view.refresh(p.cx); await rest();
  expect(p.view.reads.at).not.toBeNull();
  p.draw();
  p.clicks.get("queue-row-A-1-claude")({}, p.cx);
  await rest(); p.draw();
  expect(p.words).toEqual(expect.arrayContaining(["Started, but the tracker wasn't updated.", "Try again"]));
  expect(p.ids).not.toContain("queue-row-A-1-claude");
  answers["start-it"] = {};
  p.clicks.get("queue-start-A-1-again")({}, p.cx);
  await rest(); p.draw();
  const count = (name: string) => p.ran.filter(([c]) => c === name).length;
  expect([count("tab.new"), count("start-it"), count("list-it")]).toEqual([1, 2, 2]);
  for (const k of Object.keys(answers)) delete answers[k];
});

test("queue: a tracker that doesn't answer keeps the old rows, and a setup that can't work has no Try again", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  answers.setup = JSON.stringify({ tracker: "Tracker", list: ["list-it"] });
  answers["list-it"] = { stdout: JSON.stringify([TASKS[2]]) };
  p.view.refresh(p.cx); await rest();
  answers["list-it"] = { code: 2, stderr: "\u001b[31mboom" };
  p.view.refresh(p.cx); await rest(); p.draw();
  expect([p.view.tasks.length, p.view.reads.error]).toEqual([1, { says: "The tracker didn't answer.", details: "boom" }]);
  expect(p.words).toContain("From a moment ago. Couldn't refresh.");
  answers.setup = "{";
  p.view.refresh(p.cx); await rest(); p.draw();
  expect(p.words).toContain("The queue isn't set up");
  expect(p.words).not.toContain("Try again");
  for (const k of Object.keys(answers)) delete answers[k];
});

test("queue: one task, one worker, however the reads fall", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  p.view.width = 1180;
  const count = (name: string) => p.ran.filter(([c]) => c === name).length;
  answers.setup = JSON.stringify({ tracker: "Tracker", list: ["list-it"], start: ["start-it", "{id}"], factory: ["make-it", "{id}"] });
  answers["list-it"] = { stdout: JSON.stringify(TASKS.map(({ needsSpec: _, ...t }) => t)) };
  answers["start-it"] = { code: 1, stderr: "no key" };
  p.view.refresh(p.cx); await rest(); p.draw();
  const claude = p.clicks.get("queue-row-A-1-claude");
  claude({}, p.cx); await rest();
  // The next read still says Ready: the buttons come back beside the failure.
  p.view.refresh(p.cx); await rest(); p.draw();
  expect(p.ids).toEqual(expect.arrayContaining(["queue-row-A-1-claude", "queue-start-A-1-again"]));
  // Try again, and before its answer: no buttons, and a press that was on its way does nothing.
  answers["start-it"] = {};
  p.clicks.get("queue-start-A-1-again")({}, p.cx); p.draw();
  expect(p.ids).not.toContain("queue-row-A-1-claude");
  claude({}, p.cx); await rest();
  expect([count("tab.new"), count("start-it")]).toEqual([1, 2]);
  // Factory says when it took one. One it refused, then handed to an agent, is not offered to it again.
  p.view.refresh(p.cx); await rest(); p.draw();
  p.view.went.clear();
  p.clicks.get("queue-row-A-1-factory")({}, p.cx); await rest(); p.draw();
  expect(p.words).toContain("Sent A-1 to Factory.");
  p.view.refresh(p.cx); await rest(); p.draw();
  expect(p.view.next()?.id).not.toBe("A-1");
  answers["make-it"] = { code: 1 };
  p.view.refresh(p.cx); await rest(); p.draw();
  p.clicks.get("queue-row-A-1-factory")({}, p.cx); await rest(); p.draw();
  expect(p.words).toContain("Factory didn't take it.");
  p.clicks.get("queue-row-A-1-claude")({}, p.cx); await rest();
  p.view.refresh(p.cx); await rest(); p.draw();
  expect(p.words).not.toContain("Factory didn't take it.");
  // No answer: Factory may have it, so no agent is offered until the tracker is read again.
  answers["make-it"] = { throws: "make-it took longer than 30s" };
  p.view.went.clear();
  const late = p.clicks.get("queue-row-A-1-factory");
  late({}, p.cx); await rest(); p.draw();
  expect(p.words).toContain("Couldn't tell if Factory took it. Look there before you send it again.");
  expect(p.ids).not.toContain("queue-row-A-1-claude");
  const again = p.clicks.get("queue-factory-A-1-again");
  p.view.refresh(p.cx); await rest(); p.draw();
  expect(p.ids).toContain("queue-row-A-1-claude");
  expect(p.view.next()?.id).not.toBe("A-1"); // Start next leaves one that may be taken to its row
  p.clicks.get("queue-row-A-1-claude")({}, p.cx); again({}, p.cx); await rest(); p.draw();
  expect(count("make-it")).toBe(3);
  expect(p.view.sends.of("A-1").state).toBe("ready");
  answers["make-it"] = { throws: "cannot run make-it: not found" };
  p.view.refresh(p.cx); await rest(); p.draw();
  p.clicks.get("queue-row-A-1-factory")({}, p.cx); await rest(); p.draw();
  expect(p.words).toContain("Factory didn't take it.");
  for (const k of Object.keys(answers)) delete answers[k];
});

test("queue: after a setup that couldn't work, the first good setup reads like a first read", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  p.view.tasks = null;
  p.view.refresh(p.cx); await rest(); p.draw();
  expect(p.words).toContain("No tracker on this Mac yet.");
  answers.setup = JSON.stringify({ tracker: "Tracker", list: ["list-it"] });
  answers["list-it"] = { code: 2 };
  p.view.refresh(p.cx); await rest(); p.draw();
  expect(p.words).toEqual(expect.arrayContaining(["The tracker didn't answer.", "Try again"]));
  p.view.reads.retry(p.cx); p.view.reads.now.at -= 1000; p.draw();
  expect(p.words).toContain("Reading the tracker");
  await rest();
  for (const k of Object.keys(answers)) delete answers[k];
});

test("queue rows: the menu and the keys do what the row does, and Return never starts an agent", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  p.view.tasks = TASKS.map((t) => (t.id === "A-1" ? { ...t, url: "https://linear.app/x/issue/A-1" } : t));
  p.view.width = 1180; p.draw();
  const names = (id: string) => {
    p.ran.length = 0; p.view.list.at = id; p.view.list.show(false);
    return p.ran.length ? p.ran[0][1].items.map((x: any) => (x === null ? "-" : x.key ? `${x.label} [${x.key}]` : x.label)) : [];
  };
  expect(names("A-1")).toEqual(["Start with Claude", "Start with Codex", "Open in Tracker [open]", "-", "Copy link [copy]", "Copy issue number [long]"]);
  expect(names("A-2")).toEqual(["Write the spec first", "-", "Copy issue number [copy]"]);
  expect(names("A-3")).toEqual(["Go to agent [open]", "-", "Copy issue number [copy]"]);
  expect(names("A-4")).toEqual(["Copy issue number [copy]"]);
  expect(names("A-5")).toEqual(["Go to agent", "Open PR 7 [open]", "-", "Copy link [copy]", "Copy issue number [long]"]);
  p.ran.length = 0; p.view.list.at = null;
  const press = (key: string) => { p.view.list.hear(`row-${key}:${Date.now()}`, p.cx); p.draw(); };
  press("down"); press("down"); press("open"); expect(p.ran).toEqual([["scrolled", 1], ["scrolled", 2]]); // A-2 has no page
  press("down"); press("down"); press("down"); press("open"); press("copy");
  expect(p.ran.slice(2)).toEqual([["scrolled", 4], ["scrolled", 5], ["scrolled", 7], ["browser.open", { url: "https://github.com/o/r/pull/7", place: "right" }], ["copied", "https://github.com/o/r/pull/7"]]);
  // Sent off: it can't be sent twice.
  p.view.handed.set("A-1", Date.now()); names("A-1");
  expect(p.ran[0][1].items.slice(0, 2).map((x: any) => x.off)).toEqual([true, true]);
  // An issue's page is a plain https link, or it isn't one.
  const url = (u: unknown) => queue.parseTasks(JSON.stringify({ tasks: [{ id: "A-1", title: "x", state: "ready", url: u }] })).tasks[0].url;
  expect([url("https://linear.app/a/issue/A-1"), url("http://x.y/a"), url("https://a@b.c/"), url("file:///etc"), url("https://x.y/\u202e"), url(7)]).toEqual(["https://linear.app/a/issue/A-1", null, null, null, null, null]);
});
