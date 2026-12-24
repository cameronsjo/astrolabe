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
  const cx: any = { notify() {}, spawn: (f: any) => f(cx), timer: { every() {} } };
  const env: Record<string, unknown> = {
    View: class {}, div: el, svg: el, canvas: el, v_flex: el, h_flex: el, agents: () => AGENTS, appHome: () => "/h", checking: () => true, exec: async () => ({ code: 0, stdout: "", stderr: "" }), focused: () => ({ space: "s1" }),
    props: () => ({ folder: "/r/app" }), readTextFile: async () => "", run: (c: string, a: any) => ran.push([c, a]), settings: () => ({ zoom: 1, font_family: "Mono" }), shared: () => null, theme: () => theme,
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

test("queue look: each state's tasks, and the way on from each", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  p.view.width = 1180; p.draw();
  for (const w of ["Two ready to start", "app, from Tracker", "All 5", "Ready 2", "In progress 2", "In review 1", "Needs you", "No agent here", "Open PR 7", "Write the spec first"]) expect(p.words).toContain(w);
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

test("queue look: status, a failed read and skipped tasks still show", async () => {
  const p = await pane({ ...THEME, ...LOOK });
  p.view.status = { text: "Started.", level: "info" }; p.view.error = "The tracker command failed: no key"; p.view.dropped = 2;
  p.view.config.factory = ["f"]; p.draw();
  for (const w of ["Started.", "The tracker command failed: no key", "2 tasks skipped: no id or a state this pane doesn't show.", "Factory"]) expect(p.words).toContain(w);
});

test("queue look: any other theme, and a pane with no tracker yet, draw as before", async () => {
  const p = await pane(THEME);
  p.draw();
  expect([p.words.includes("Work queue"), p.words.includes("Two ready to start")]).toEqual([true, false]);
  const bare = await pane({ ...THEME, ...LOOK });
  bare.view.tasks = null; bare.view.config = null; bare.draw();
  expect(bare.words).toContain("No tracker on this Mac yet.");
});
