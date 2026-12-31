// FORK(parked-end): a parked agent idle long enough ends, and comes back with its conversation.
import { expect, test } from "bun:test";
import { mkdir, mkdtemp, readFile, rm, utimes, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as agents from "../../defaults/mods/parked-end/agents.js";
import { endedRows, refusal } from "../../defaults/mods/astrolabe-asks/parked.js";

const { ENDED, LOOK, PS, add, backArgv, bringBack, commandOf, comeback, holds, inFront, inMode, prune, resting, transcriptOf } = agents as any;
const H = 3_600_000;
const S = "0b9d3f52-1111-4222-8333-444455556666";
const path = `/h/.claude/projects/-h-code-my-app/${S}.jsonl`;
const agent = (over: any = {}) => ({
  address: "t1", state: "live", pid: 10, turn: 3, status: "idle", title: "✳ Fix login", report: { app: "claude-code" },
  program: { name: "Claude Code", agent: true }, argv: ["-zsh"], cwd: "/h/code/my.app", labels: { transcript_path: `${path}\n` },
  foreground: { pid: 20, argv: ["claude", "--model", "opus", "fix it"], cwd: "/h/code/my.app" }, ...over,
});
const none = new Set<string>();

async function mod(name: string, cls: string, env: Record<string, unknown>) {
  const source = (await readFile(new URL(`../../defaults/mods/${name}/main.js`, import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1");
  const names = { ...env, View: class {}, div: () => ({}) };
  return new Function(...Object.keys(names), `${source}; return { ${cls} };`)(...Object.values(names));
}

test("parked agents: only a Claude Code agent at rest that can come back is ended", () => {
  expect(resting(agent(), none)).toEqual({ path, agent: 20, record: {
    session: S, path, name: "Fix login", cwd: "/h/code/my.app", program: { name: "Claude Code", agent: true },
    argv: ["claude", "--model", "opus", "--resume", S], terminal: "t1", pid: 10 } });
  expect(resting(agent({ status: "done" }), none).record).toBeTruthy();
  for (const status of ["working", "blocked", "error", null]) expect(resting(agent({ status }), none)).toBeNull();
  const labels = (l: object) => agent({ labels: { transcript_path: path, ...l } });
  for (const t of [
    agent({ parent: "t0" }), labels({ "herdr.pinned": "1" }), labels({ "herdr.attention": "asks" }), labels({ "astrolabe.session": "cc-1" }),
    agent({ report: { app: "codex" } }), agent({ foreground: null }), agent({ labels: {} }),
    agent({ foreground: { pid: 20, argv: ["claude"], cwd: "/h/elsewhere" } }),
  ]) expect(resting(t, none).why).toBeTruthy();
  expect(resting(agent(), new Set(["t1"])).why).toBeTruthy();
  // Ctrl-Z, then an editor: the status and label are still Claude's, the process is not.
  expect(resting(agent({ foreground: { pid: 30, argv: ["vim", "claude"], cwd: "/h/code/my.app" } }), none).why).toContain("in front");
  expect(["claude", "/opt/bin/claude", "/h/.local/share/claude/versions/2.1.9"].every((w) => inFront({ foreground: { pid: 1, argv: [w] } }))).toBe(true);
  expect(transcriptOf({ labels: { transcript_path: `/h/../projects/x/${S}.jsonl` } })).toBeNull();
  expect(transcriptOf({ labels: { transcript_path: "/h/projects/x/$(id).jsonl" } })).toBeNull();
});

test("parked agents: it comes back with the flags it had, never a bypass mode or its first message", () => {
  const back = (argv: string[], start: string[] = ["-zsh"]) => backArgv({ argv: start, foreground: { argv } }, S).argv;
  expect(back(["claude", "--effort=high", "--permission-mode", "auto", "--add-dir", "/x", "/y", "--verbose", "do it"])).toEqual(["claude", "--add-dir", "/x", "/y", "--effort", "high", "--permission-mode", "auto", "--resume", S]);
  expect(back(["claude", "--add-dir=--dangerously-skip-permissions"])).toBeUndefined();
  expect(back(["claude", "--dangerously-skip-permissions", "--permission-mode", "bypassPermissions"])).toEqual(["claude", "--resume", S]);
  expect(back(["claude", "--permission-mode", "plan", "--permission-mode", "bypassPermissions"])).toEqual(["claude", "--resume", S]);
  expect(back(["claude", "--permission-mode", "dontAsk", "-r", "old", "--continue"])).toEqual(["claude", "--permission-mode", "dontAsk", "--resume", S]);
  expect(back(["node", "/x/claude-code/cli.js", "--model", "opus"])).toEqual(["claude", "--model", "opus", "--resume", S]);
  // A flag that may limit it is never dropped quietly.
  for (const f of ["--disallowedTools", "--settings", "--tools=Read", "--strict-mcp-config", "-p"]) expect(resting(agent({ foreground: { pid: 20, argv: ["claude", f, "x"], cwd: "/h/code/my.app" } }), none).why).toContain("started with");
  // The mode it was last in wins over the one it started in.
  const now = (stdout: string, argv: string[]) => inMode({ argv }, { code: 0, stdout }).argv;
  expect(now('mode "permissionMode":"plan"\n', ["claude", "--permission-mode", "auto", "--resume", S])).toEqual(["claude", "--permission-mode", "plan", "--resume", S]);
  expect(now('mode "permissionMode":"bypassPermissions"\n', ["claude", "--permission-mode", "auto", "--resume", S])).toEqual(["claude", "--resume", S]);
  expect(now("", ["claude", "--permission-mode", "auto", "--resume", S])).toEqual(["claude", "--permission-mode", "auto", "--resume", S]);
  expect(back(["claude", "--", "--model", "opus"])).toEqual(["claude", "--resume", S]);
  expect(back(["claude"], ["/bin/zsh", "-lic", '"$@"; exec "$0" -li', "/bin/zsh", "command", "claude"])).toEqual(["command", "claude", "--resume", S]);
});

test("parked agents: one that still has work stays", () => {
  const ps = (...rows: string[]) => ({ code: 0, stdout: ["1 0 init", "10 1 -zsh", "20 10 claude --model opus", ...rows].join("\n") });
  const quiet = { code: 0, stdout: "" };
  expect(holds(quiet, ps("30 20 node mcp-server.js"), 20)).toBeNull();
  const shell = "/bin/zsh -c source /h/.claude/shell-snapshots/snapshot-zsh-1.sh && eval 'npm run dev'";
  expect(holds(quiet, ps(`31 20 ${shell}`), 20)).toContain("still running");
  expect(holds(quiet, ps("30 20 node helper", `31 30 ${shell}`), 20)).toContain("still running");
  expect(holds(quiet, ps(`31 99 ${shell}`), 20)).toBeNull(); // another agent's
  expect(holds({ code: 0, stdout: "recent\n" }, ps(), 20)).toContain("active");
  expect(holds({ code: 0, stdout: "cron\n" }, ps(), 20)).toContain("scheduled");
  for (const [l, p] of [[{ code: 3, stdout: "" }, ps()], [quiet, { code: 1, stdout: "" }], [quiet, ps()]] as any[]) if (p.code || l.code) expect(holds(l, p, 20)).toBeTruthy();
  expect(holds(quiet, ps(), 77)).toBeTruthy(); // gone meanwhile
});

test.skipIf(process.platform === "win32")("parked agents: the check reads a real session's files and processes", async () => {
  const dir = await mkdtemp(join(tmpdir(), "parked agents-"));
  try {
    const config = join(dir, "cfg"), folder = join(config, "projects", "-x");
    await mkdir(folder, { recursive: true });
    const file = join(folder, `${S}.jsonl`), helper = join(folder, S, "subagents", "a.jsonl");
    const look = () => { const r = Bun.spawnSync(["sh", "-c", LOOK, "sh", file, "60"], { env: { PATH: process.env.PATH!, CLAUDE_CONFIG_DIR: config } }); return { code: r.exitCode, stdout: r.stdout.toString() }; };
    expect(look().code).toBe(3);
    await writeFile(file, '{"text":"\\"name\\":\\"CronCreate\\""}\n');
    expect(look()).toEqual({ code: 0, stdout: "recent\n" });
    const old = new Date(Date.now() - 2 * H);
    await utimes(file, old, old);
    expect(look()).toEqual({ code: 0, stdout: "" });
    await mkdir(join(folder, S, "subagents"), { recursive: true });
    await writeFile(helper, "{}");
    expect(look().stdout).toBe("recent\n");
    await utimes(helper, old, old);
    await writeFile(file, '{"type":"tool_use","name":"CronCreate"}\n');
    await utimes(file, old, old);
    expect(look().stdout).toBe("cron\n");
    await writeFile(file, '{"permissionMode":"auto"}\n{"permissionMode":"plan","text":"\\"permissionMode\\":\\"auto\\""}\n');
    await utimes(file, old, old);
    expect(look().stdout).toBe('mode "permissionMode":"plan"\n');
    const other = Bun.spawnSync(["sh", "-c", LOOK, "sh", file, "60"], { env: { PATH: process.env.PATH!, HOME: dir } });
    expect(other.stdout.toString()).toContain("config\n");
    const ps = Bun.spawnSync(["ps", ...PS]);
    expect(holds({ code: 0, stdout: "" }, { code: ps.exitCode, stdout: ps.stdout.toString() }, process.pid)).toBeNull();
  } finally { await rm(dir, { recursive: true }); }
});

test("parked agents: a record goes when its session runs again, and a second press starts nothing", () => {
  const { record } = comeback(agent());
  const ended = add([], record, 5);
  // Its own terminal, still going away, doesn't count; the session in another one does.
  expect(prune(ended, [agent()])).toEqual(ended);
  expect(prune(ended, [agent({ address: "t8", pid: 80 })])).toEqual([]);
  // A shell the session once ran in keeps the label; nothing runs there.
  expect(prune(ended, [agent({ address: "t5", pid: 50, foreground: { pid: 50, argv: ["-zsh"] } })])).toEqual(ended);
  expect(add(ended, record, 9)).toHaveLength(1);
  const first = bringBack(ended, [], S, 1000);
  expect(first).toMatchObject({ act: "start", record: { argv: ["claude", "--model", "opus", "--resume", S] } });
  expect(bringBack(first.ended, [], S, 2000).act).toBe("busy");
  expect(bringBack(first.ended, [], S, 1000 + 60_000).act).toBe("start"); // it never came: try again
  expect(bringBack(ended, [agent({ address: "t8", pid: 80 })], S, 0)).toEqual({ act: "show", terminal: "t8", ended: [] });
  expect(bringBack(ended, [agent()], S, 100)).toEqual({ act: "wait" }); // still going away
  expect(bringBack(ended, [agent()], S, 60_000)).toMatchObject({ act: "show", terminal: "t1" }); // the end was refused
  expect(bringBack([], [], S, 0).act).toBe("none");
  expect(commandOf(`restore:${S}`)).toEqual({ action: "restore", session: S });
  expect(commandOf("end:t9")).toEqual({ action: "end", ids: ["t9"] });
  expect(commandOf("end:t9,t8,t9")).toEqual({ action: "end", ids: ["t9", "t8"] });
  expect(commandOf("undo:t9")).toEqual({ action: "undo", ids: ["t9"] });
  expect(commandOf(`unforget:${S}`)).toEqual({ action: "unforget", ids: [S] });
  expect(commandOf("sweep")).toEqual({ action: "sweep", by: null });
  expect(commandOf("sweep:1700000000000")).toEqual({ action: "sweep", by: 1700000000000 });
  for (const bad of ["sweep:t1", "sweep:", "restore:x", `restore:${S};rm`, "end:vps/t9", "kill:t9", "end:t9,", "end:t9,vps/t8", "end:", "constructor:x", `forget:${S},x`, null]) expect(commandOf(bad)).toBeNull();
});

function app(over: any = {}) {
  const store: Record<string, any> = {}, runs: any[] = [], notes: any[] = [], tasks: Promise<void>[] = [];
  const w: any = { store, runs, notes, now: 0, all: [agent()], panes: [], look: { code: 0, stdout: "" }, ...over };
  w.cx = { timer: { every: () => {} }, spawn: (f: () => Promise<void>) => { tasks.push(f()); } };
  w.settle = async () => { await Promise.all(tasks.splice(0)); };
  w.env = {
    ...agents, terminals: () => w.all, panes: () => w.panes, focused: () => ({ space: "s1" }), spaces: () => [{ id: "s1", machine: null }],
    layoutOptions: () => ({ parked_auto_end: "4", parked_agent_end: "1" }), run: (...a: any[]) => { runs.push(a); }, notify: (n: any) => { notes.push(n); },
    shared: (k: string) => store[k], setShared: (k: string, v: any) => { store[k] = v; }, checking: () => false,
    nextCommand: () => new Promise(() => {}), console: { log: () => {} }, Date: { now: () => w.now },
    exec: async (cmd: string, args: string[]) => { w.during?.(); if (cmd === "sh") expect(args[3]).toBe(path); return cmd === "ps" ? { code: 0, stdout: "10 1 -zsh\n20 10 claude\n" } : w.look; },
  };
  return w;
}
async function views(w: any, n = 1) {
  const { ParkedEnd } = await mod("parked-end", "ParkedEnd", w.env);
  return Array.from({ length: n }, () => Object.assign(new ParkedEnd(), { prev: new Set(), said: {}, asking: new Set(), forgotten: new Map() }));
}

test("parked agents: an hour idle ends it once with two windows, and restore opens it in its folder", async () => {
  const w = app(), [a, b] = await views(w, 2);
  for (const v of [a, b]) v.tick(w.cx);
  expect(w.store["parked-end.since"]).toEqual({ t1: { at: 0, pid: 20, turn: 3 } });
  w.now = H;
  for (const v of [a, b]) v.tick(w.cx);
  await w.settle();
  expect(w.runs).toEqual([["terminal.kill", { terminal: "t1" }]]);
  expect(w.notes).toHaveLength(1);
  expect(w.notes[0].action).toEqual({ name: `parked-end.restore:${S}` });
  expect(w.store[ENDED]).toMatchObject([{ session: S, name: "Fix login", at: H }]);
  w.all = [];
  a.tick(w.cx);
  expect(w.store[ENDED]).toHaveLength(1);
  // The mode it was switched to just before it ended, which only its exit wrote down.
  // An unreadable session starts nothing, says so, and can be tried again at once.
  w.look = { code: 3, stdout: "" };
  await a.restore(S, w.cx);
  expect(w.runs).toHaveLength(1);
  expect(w.notes.at(-1)).toMatchObject({ level: "error", action: { name: `parked-end.restore:${S}` } });
  w.look = { code: 0, stdout: 'recent\nmode "permissionMode":"plan"\n' };
  await Promise.all([a, b].map((v) => v.restore(S, w.cx)));
  expect(w.runs.slice(1)).toEqual([["tab.new", { space: "s1", folder: "/h/code/my.app", name: "Fix login", argv: ["claude", "--model", "opus", "--permission-mode", "plan", "--resume", S] }]]);
  w.all = [agent({ address: "t2", pid: 90 })];
  a.tick(w.cx);
  expect(w.store[ENDED]).toEqual([]);
});

test("parked agents: work, a pane, or a refused check keeps it", async () => {
  for (const during of [(w: any) => { w.all = [agent({ status: "working" })]; }, (w: any) => { w.panes = [{ terminal: "t1" }]; }, (w: any) => { w.all = [agent({ turn: 4 })]; }]) {
    const w = app(), [v] = await views(w);
    w.during = () => during(w);
    v.tick(w.cx); w.now = H; v.tick(w.cx);
    await w.settle();
    expect(w.runs).toEqual([]);
    expect(w.store[ENDED]).toBeUndefined();
  }
  // End pressed while the hour's check ran: its Undo comes first, and the clock stays.
  const e = app(), [x] = await views(e);
  e.during = () => { e.store["parked-end.ending"] = { t1: { session: S, at: H } }; };
  x.tick(e.cx); e.now = H; x.tick(e.cx);
  await e.settle();
  expect(e.runs).toEqual([]);
  expect(e.store["parked-end.since"].t1).toMatchObject({ at: 0 });
  // A turn taken between two looks starts the hour again.
  const t = app(), [u] = await views(t);
  u.tick(t.cx); t.now = H - 1; t.all = [agent({ turn: 4 })]; u.tick(t.cx); t.now = H; u.tick(t.cx);
  await t.settle();
  expect(t.store["parked-end.since"].t1.at).toBe(H - 1);
  expect(t.runs).toEqual([]);
  // Held: the list says why, and it is asked again ten minutes later.
  const w = app({ look: { code: 0, stdout: "cron\n" } }), [v] = await views(w);
  let asked = 0;
  w.during = () => { asked++; };
  v.tick(w.cx); w.now = H; v.tick(w.cx);
  await w.settle();
  expect(w.store["parked-end.since"].t1).toMatchObject({ at: 0, why: "it has scheduled work" });
  expect(asked).toBe(2);
  w.now = H + 60_000; v.tick(w.cx); await w.settle();
  expect(asked).toBe(2);
  w.now = H + 11 * 60_000; w.look = { code: 0, stdout: "" }; v.tick(w.cx); await w.settle();
  expect(w.runs).toEqual([["terminal.kill", { terminal: "t1" }]]);
});

test("parked agents: several ended by one look are one notice", async () => {
  const other = "1b9d3f52-1111-4222-8333-444455556666";
  const second = agent({ address: "t2", pid: 11, labels: { transcript_path: path.replace(S, other) }, foreground: { pid: 21, argv: ["claude"], cwd: "/h/code/my.app" } });
  const w = app({ all: [agent(), second] });
  const { ParkedEnd } = await mod("parked-end", "ParkedEnd", { ...w.env, exec: async (cmd: string) => ({ code: 0, stdout: cmd === "ps" ? "20 10 claude\n21 11 claude\n" : "" }) });
  const both = Object.assign(new ParkedEnd(), { prev: new Set(), said: {}, asking: new Set() });
  both.tick(w.cx); w.now = H; both.tick(w.cx);
  await w.settle();
  expect(w.runs).toHaveLength(2);
  expect(w.notes).toMatchObject([{ title: "Ended 2 idle agents", action: { name: "astrolabe-asks.parked" } }]);
});

test("parked agents: End by hand waits for Undo, and one that can't come back is asked about", async () => {
  const w = app({ all: [agent({ status: "working" }), agent({ address: "t2", report: { app: "codex" } })] }), [v] = await views(w);
  let wake = () => {};
  const cx = { sleep: () => new Promise<void>((r) => { wake = r; }) };
  // Not ended: the tray asks first, with the reason.
  await v.endNow("t2", cx);
  await v.endNow("t3", cx);
  expect(w.runs).toEqual([]);
  expect(w.store["parked-end.cant"]).toMatchObject({ terminal: "t2", why: "only Claude Code can come back" });
  // The reason is that agent's: another one in the same terminal, or another session, is looked at again.
  const cant = w.store["parked-end.cant"], t2 = w.all[1];
  expect(refusal(cant, "t2", w.all)).toBe("only Claude Code can come back");
  for (const all of [[{ ...t2, foreground: { ...t2.foreground, pid: 88 } }], [{ ...t2, labels: {} }], []]) expect(refusal(cant, "t2", all)).toBeNull();
  expect(refusal(cant, "t1", w.all)).toBeNull();
  // Listed as ended at once; Undo keeps it.
  let end = v.endNow("t1", cx);
  await Bun.sleep(0);
  expect(endedRows(w.store[ENDED], w.all, w.store["parked-end.ending"], "/h")).toMatchObject([{ id: S, title: "Fix login", sub: "Claude · my.app" }]);
  expect(w.notes.at(-1)).toMatchObject({ title: "Ended Fix login", verb: "Undo", timeout: 8000, action: { name: "parked-end.undo:t1" } });
  v.undo("t1");
  wake(); await end;
  expect([w.runs, w.store[ENDED], w.store["parked-end.ending"]]).toEqual([[], [], {}]);
  // Bring back within those seconds is Undo too, and shows it.
  end = v.endNow("t1", cx);
  await Bun.sleep(0);
  await v.restore(S, cx);
  wake(); await end;
  expect(w.runs).toEqual([["terminal.keep", { terminal: "t1", place: "tab" }]]);
  // End, Undo, then End again: the first press's time running out doesn't cut the second's short.
  w.runs.length = 0;
  const first = v.endNow("t1", cx);
  await Bun.sleep(0);
  const wakeFirst = wake;
  v.undo("t1");
  w.now = 5000;
  const second = v.endNow("t1", cx);
  await Bun.sleep(0);
  wakeFirst(); await first;
  expect(w.runs).toEqual([]);
  // Another agent started there meanwhile: it isn't the one End was pressed on.
  const was = w.all;
  w.all = [agent({ foreground: { pid: 77, argv: ["claude"], cwd: "/h/code/my.app" } })];
  wake(); await second;
  expect([w.runs, w.store[ENDED], w.store["parked-end.ending"]]).toEqual([[], [], {}]);
  w.all = was;
  // Left alone, it ends once, and its record says when.
  w.runs.length = 0;
  end = v.endNow("t1", cx);
  await Bun.sleep(0);
  await v.endNow("t1", cx); // a second press
  w.now = 8000;
  wake(); await end;
  expect(w.runs).toEqual([["terminal.kill", { terminal: "t1" }]]);
  expect(w.store[ENDED]).toMatchObject([{ session: S, at: 8000 }]);
  // The app quit in those seconds: it never ended.
  // (A newer one is another window's, still counting.)
  w.store["parked-end.ending"] = { t1: { session: S, at: 0 } };
  v.settle();
  expect(w.store[ENDED]).toHaveLength(1);
  w.now = 20_000;
  v.settle();
  expect([w.store[ENDED], w.store["parked-end.ending"]]).toEqual([[], {}]);
  // Given a pane again some other way before the time is up: it stays, and isn't listed as ended.
  w.runs.length = 0;
  end = v.endNow("t1", cx);
  await Bun.sleep(0);
  w.panes = [{ pane: "p1", terminal: "t1" }];
  wake(); await end;
  expect([w.runs, w.store[ENDED], w.store["parked-end.ending"]]).toEqual([[], [], {}]);
});

test("parked agents: several end with one notice and one Undo, and the ones that can't come back stay", async () => {
  const other = "1b9d3f52-1111-4222-8333-444455556666";
  const second = agent({ address: "t2", pid: 11, labels: { transcript_path: path.replace(S, other) }, foreground: { pid: 21, argv: ["claude"], cwd: "/h/code/my.app" } });
  const w = app({ all: [agent(), second, agent({ address: "t3", report: { app: "codex" } })] });
  w.env.exec = async () => w.look; // any session's
  const [v] = await views(w);
  let wake = () => {};
  const cx = { sleep: () => new Promise<void>((r) => { wake = r; }) };
  const end = v.endNow(["t1", "t2", "t3"], cx);
  await Bun.sleep(0);
  expect(w.notes).toMatchObject([{ title: "Kept 1 that couldn't be brought back" }, { title: "Ended 2 agents", verb: "Undo", action: { name: "parked-end.undo:t1,t2" } }]);
  expect([w.store[ENDED].length, w.store["parked-end.cant"]]).toEqual([2, undefined]);
  v.undo("t1");
  wake(); await end;
  expect(w.runs).toEqual([["terminal.kill", { terminal: "t2" }]]);
  // One that comes to a question is no longer ended with others: at once, or while Undo is open.
  w.notes.length = w.runs.length = 0; w.store[ENDED] = []; w.store["parked-end.ending"] = {};
  const one = agent({ status: "blocked" }), two = { ...second };
  w.all = [one, two];
  const both = v.endNow(["t1", "t2"], cx);
  await Bun.sleep(0);
  expect(w.notes.map((n: any) => n.title)).toEqual(["Kept 1 waiting for you", "Ended Fix login"]);
  two.status = "blocked"; wake(); await both;
  expect([w.runs, w.store[ENDED], w.store["parked-end.ending"], w.notes.at(-1).title]).toEqual([[], [], {}, "Kept Fix login: it is waiting for you"]);
  // The last one left of several is still one of them, and a helper that waits would end with it.
  two.status = "idle"; w.notes.length = 0;
  const last = v.endNow(["t2"], cx, true);
  await Bun.sleep(0);
  w.all = [two, { address: "h1", parent: "t2", status: "blocked" }]; wake(); await last;
  expect([w.runs, w.notes.length]).toEqual([[], 2]);
  await v.endNow(["t2"], cx, true); expect([w.notes.at(-1).title, w.store[ENDED]]).toEqual(["Kept 1 waiting for you", []]);
  // Forgotten together, and back together.
  w.store[ENDED] = [S, other].map((session) => ({ ...comeback(agent()).record, session, at: 7 }));
  v.forget([S, other]);
  expect([w.store[ENDED], w.notes.at(-1).title, w.notes.at(-1).action.name]).toEqual([[], "Forgot 2 agents", `parked-end.unforget:${S},${other}`]);
  v.unforget([S, other]);
  expect(w.store[ENDED]).toHaveLength(2);
});

test("parked agents: Forget can be undone, and End all ends the idle shells alone", async () => {
  const shell = (address: string, over = {}) => ({ address, state: "live", pid: 5, status: null, program: { shell: true }, foreground: { pid: 5, argv: ["-zsh"] }, ...over });
  const w = app({ all: [agent(), shell("t5"), shell("t6"), shell("t7", { foreground: { pid: 9, argv: ["bun", "dev"] } }), shell("t8"), shell("t9", { pid: 10, foreground: { pid: 10, argv: ["zsh"] } })] }), [v] = await views(w);
  w.store[ENDED] = add([], comeback(agent()).record, 7);
  v.forget(S);
  expect(w.store[ENDED]).toEqual([]);
  expect(w.notes[0]).toMatchObject({ title: "Forgot Fix login", action: { name: `parked-end.unforget:${S}` } });
  v.unforget(S);
  v.unforget(S);
  expect(w.store[ENDED]).toMatchObject([{ session: S, at: 7 }]);
  // Only what the tray counted (t8 was parked since its last look), and never one with a job (t9).
  w.store["parked-end.since"] = { t5: { at: 0 }, t6: { at: 0 }, t9: { at: 0 }, t1: { at: 0 } };
  // One whose clock started after the question was drawn was not in its count.
  w.store["parked-end.since"].t8 = { at: 50 };
  await v.sweep(49);
  expect(w.runs).toEqual([["terminal.kill", { terminal: "t5" }], ["terminal.kill", { terminal: "t6" }]]);
  expect(w.store["parked-end.since"]).toEqual({ t8: { at: 50 }, t9: { at: 0 }, t1: { at: 0 } });
  expect(w.notes.at(-1).title).toBe("Kept 1 shell with a job in the background");
});

test("parked agents: a helper whose tab was just closed still keeps what started it", async () => {
  const shell = (address: string, over = {}) => ({ address, state: "live", pid: 5, status: null, program: { shell: true }, foreground: { pid: 5, argv: ["-zsh"] }, ...over });
  const helper = (parent: string, over = {}) => agent({ address: `${parent}-helper`, parent, status: "blocked", ...over });
  const held = (...terminals: string[]) => ({ count: 1, items: [{ id: "tab-1", terminals }] });
  // End all: t5's helper waits for an answer in a tab that is only held, and ending t5 would end it.
  const w = app({ all: [shell("t5"), helper("t5"), shell("t6")] }), [v] = await views(w);
  w.store["fork.held"] = held("t5-helper");
  w.store["parked-end.since"] = { t5: { at: 0 }, t6: { at: 0 } };
  await v.sweep(49);
  expect(w.runs).toEqual([["terminal.kill", { terminal: "t6" }]]);
  // By itself, after the hours in Settings: the shell and the agent with a held helper stay, the others go.
  const e = app({ all: [shell("t5"), helper("t5"), shell("t6"), agent(), helper("t1")] }), [x] = await views(e);
  e.store["fork.held"] = held("t5-helper", "t1-helper");
  x.tick(e.cx); e.now = 4 * H; x.tick(e.cx);
  await e.settle();
  expect(e.runs).toEqual([["terminal.kill", { terminal: "t6" }]]);
  // Closed while the hour's check ran.
  const c = app(), [y] = await views(c);
  c.during = () => { c.all = [agent(), helper("t1")]; c.store["fork.held"] = held("t1-helper"); };
  y.tick(c.cx); c.now = H; y.tick(c.cx);
  await c.settle();
  expect([c.runs, c.store[ENDED]]).toEqual([[], undefined]);
  // One in the seconds its own End can be undone counts too.
  const u = app({ all: [shell("t5"), helper("t5")] }), [z] = await views(u);
  u.store["parked-end.ending"] = { "t5-helper": { session: S, at: 4 * H } };
  u.store["parked-end.since"] = { t5: { at: 0, pid: 5 } };
  z.prev = new Set(["t5"]); u.now = 4 * H; z.tick(u.cx);
  await u.settle();
  expect(u.runs).toEqual([]);
});

test("parked agents: an ended one is listed once, after its terminal is gone", () => {
  const ended = add([], comeback(agent()).record, 0);
  expect(endedRows(ended, [], null, "/h")).toMatchObject([{ id: S, title: "Fix login", sub: "Claude · my.app" }]);
  expect(endedRows(ended, [agent()], null, "/h")).toEqual([]);
  // Home draws this beside the approvals: a bad record never takes the list down.
  expect(endedRows([null, { session: "x", name: 4, cwd: 7, program: { name: 3 } }], [], null, "/h")).toHaveLength(1);
});
