// Regression tests for #339: mod watch filtering, poll short-circuiting, and O(N) indexing.
import { expect, test } from "bun:test";
import { readFileSync } from "fs";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const modDir = (name: string) => new URL(`../../defaults/mods/${name}/`, import.meta.url);

async function loadMod(name: string, exportsList: string[], env: Record<string, unknown> = {}) {
  const src = inlineTokens(readFileSync(new URL("main.js", modDir(name)), "utf8"))
    .replace(/^\s*import\s+[\s\S]*?from\s+["'][^"']+["'];?\s*$/gm, "")
    .replace(/export\s+default\s+class\s+/g, "class ")
    .replace(/export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\b)/g, "");
  const defaults: Record<string, unknown> = {
    View: class {},
    div: () => chain(),
    svg: () => chain(),
    v_flex: () => chain(),
    h_flex: () => chain(),
    InputState: { new: () => ({ on() {}, value: () => "", set_value() {} }) },
    Input: () => chain(),
    EditorState: { new: () => ({ on() {}, value: () => "", set_value() {}, release() {} }) },
    Editor: () => chain(),
    Scrollbar: () => chain(),
    v_virtual_list: () => chain(),
    localStorage: { getItem: () => null, setItem() {} },
    theme: () => ({}),
    settings: () => ({}),
    window: () => ({ visible: true, active: true, platform: "macos" }),
    props: () => ({}),
    home: () => "/h",
    checking: () => false,
    agents: () => [],
    terminals: () => [],
    panes: () => [],
    spaces: () => [],
    machines: () => [],
    focused: () => null,
    layout: () => null,
    shared: () => undefined,
    setShared() {},
    setBadge() {},
    setAgentOrder() {},
    notify() {},
    run() {},
    exec: async () => ({ code: 1, stdout: "", stderr: "" }),
    hc: async () => ({ code: 1, stdout: "", stderr: "" }),
    readTextFile: async () => null,
    writeTextFile: async () => null,
    watchFolder: () => new Promise(() => {}),
    nextCommand: () => new Promise(() => {}),
    openOverlay() {},
    ...env,
  };
  const keys = Object.keys(defaults);
  const fn = new Function(...keys, `${src}\nreturn { ${exportsList.join(", ")} };`);
  return fn(...keys.map((k) => defaults[k]));
}

function chain(): unknown {
  const proxy: unknown = new Proxy(() => proxy, { get: () => proxy });
  return proxy;
}

test("astrolabe-needs-you: watchFolder skips events.jsonl writes and reloads on state.json or folder overflow", async () => {
  let reads = 0;
  const batches: Array<(paths: string[]) => void> = [];
  const { NeedsYou } = await loadMod("astrolabe-needs-you", ["NeedsYou"], {
    props: () => ({ view: "pane" }),
    readTextFile: async () => { reads += 1; return JSON.stringify({ needsYou: [], forms: [] }); },
    watchFolder: () => new Promise<string[]>((resolve) => { batches.push(resolve); }),
  });
  const cx = {
    notify() {},
    spawn(f: (cx: unknown) => unknown) { f(cx); },
    timer: { after(_ms: number, done: () => void) { done(); }, every() {} },
  };
  new NeedsYou().init(null, cx);
  for (let i = 0; i < 10 && batches.length < 1; i++) await new Promise((r) => setTimeout(r, 0));
  expect(reads).toBe(1);

  // Sibling token-stream writes must not re-read state.json.
  batches[0](["/h/.local/state/astrolabe/events.jsonl"]);
  for (let i = 0; i < 10 && batches.length < 2; i++) await new Promise((r) => setTimeout(r, 0));
  expect(reads).toBe(1);

  // state.json write triggers a reload.
  batches[1](["/h/.local/state/astrolabe/state.json"]);
  for (let i = 0; i < 10 && batches.length < 3; i++) await new Promise((r) => setTimeout(r, 0));
  expect(reads).toBe(2);

  // Directory-level overflow event triggers a reload.
  batches[2](["/h/.local/state/astrolabe"]);
  for (let i = 0; i < 10 && batches.length < 4; i++) await new Promise((r) => setTimeout(r, 0));
  expect(reads).toBe(3);
});

test("astrolabe-agents: spacelessProjects preserves folder and first-pane-cwd matching in O(S+P)", async () => {
  const { spacelessProjects } = await import(new URL("tree.js", modDir("astrolabe-agents")).href);
  const shown = {
    projects: [
      { name: "by-folder", openable: true, folder: "~/proj/a", machine: null },
      { name: "by-cwd", openable: true, folder: "/h/proj/b", machine: null },
      { name: "fallback-when-folder-differs", openable: true, folder: "/h/proj/c", machine: null },
      { name: "unopened", openable: true, folder: "/h/proj/d", machine: null },
      { name: "remote-open", openable: true, folder: "/srv/r", machine: "m5" },
      { name: "remote-closed", openable: true, folder: "/srv/x", machine: "m5" },
    ],
  };
  const spaces = [
    { id: "s1", machine: null, folder: "/h/proj/a/", tabs: [{ id: "t1" }] },
    { id: "s2", machine: null, folder: null, tabs: [{ id: "t2" }] },
    { id: "s3", machine: null, folder: "/h/other", tabs: [{ id: "t3" }] },
    { id: "s4", machine: "m5", folder: "/srv/r", tabs: [] },
  ];
  const panes = [
    { tab: "t2", cwd: "/h/proj/b" },
    { tab: "t3", cwd: "/h/proj/c" },
  ];
  expect(spacelessProjects(shown, spaces, panes, "/h")).toEqual([
    { name: "unopened" },
    { name: "remote-closed" },
  ]);
});

test("astrolabe-cost: sessions counts exact and bare parent helpers in one pass", async () => {
  const { sessions } = await loadMod("astrolabe-cost", ["sessions"], {
    DASH: "—",
    LEDGER_KEY: "astrolabe.cost.ledger",
    LINE_KEY: "astrolabe.cost.line",
    PACE_WARN: 0.8,
    WINDOW_MS: 18000000,
    advance: (b: unknown) => b,
    clock: () => "",
    contextOf: () => null,
    dailyLine: () => null,
    money: () => "",
    pace: () => null,
    paceStep: () => 0,
    percent: () => "",
    runsOutAt: () => null,
    sameLedger: () => true,
    sessionToday: () => 0,
    spentToday: () => 0,
    spentYesterday: () => 0,
    TEXT: {},
    RADIUS: {},
  });
  const agentList = [
    { address: "t1", pane: "p1", pane_name: "local" },
    { address: "m5/t2", pane: "p2", pane_name: "remote" },
    { address: "t1-sub", pane: "p3", pane_name: "helper" },
  ];
  const terminalList = [
    { address: "t1" },
    { address: "t1-sub", parent: "t1" },
    { address: "t1-sub2", parent: "t1" },
    { address: "m5/t2" },
    { address: "m5/t2-sub", parent: "m5/t2" },
    { address: "m5/t2-bare", parent: "t2" },
  ];
  const rows = sessions(agentList, terminalList, null, Date.now());
  expect(rows.map((r: { address: string; helpers: number }) => [r.address, r.helpers])).toEqual([
    ["t1", 2],
    ["m5/t2", 2],
  ]);
});
