// FORK(astrolabe-projects): the projects file (Linear CAM-2352): its rules, the
// mode grant, the argv a start sends, "Other…", the sidebar order, the stack
// switch, the palette's start entries and the background copy's start path.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import * as P from "../../defaults/mods/astrolabe-projects/projects.js";
import * as F from "../../defaults/shared/firstopen.js";
import { mix } from "../../defaults/shared/draw.js";
import * as H from "../../defaults/mods/astrolabe-asks/home.js";
import * as C from "../../defaults/shared/cost.js";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const here = (p: string) => new URL(`../../defaults/mods/astrolabe-projects/${p}`, import.meta.url);
const file = (o: unknown) => JSON.stringify(o);
const good = (o: unknown) => {
  const r = P.parse(file(o));
  expect(r.bad).toBeNull();
  return r;
};

// ---- T1: the file's rules ----

test("astrolabe-projects: the sample parses and every value passes the allowlist", async () => {
  const r = P.parse(await readFile(here("projects.sample.json"), "utf8"));
  expect(r.bad).toBeNull();
  expect(r.projects.length).toBeGreaterThan(0);
  for (const p of r.projects) {
    expect(p.startable).toBe(true);
    expect(() => P.startArgv(p)).not.toThrow();
  }
});

test("astrolabe-projects: the sample names no real project", async () => {
  const text = await readFile(here("projects.sample.json"), "utf8");
  for (const p of P.parse(text).projects) expect(p.folder.startsWith("~/Projects/example")).toBe(true);
});

test("astrolabe-projects: the schema's enums equal ALLOW", async () => {
  const schema = JSON.parse(await readFile(here("projects.schema.json"), "utf8"));
  expect([...schema.$defs.harness.enum].sort()).toEqual(Object.keys(P.ALLOW).sort());
  expect([...schema.$defs.mode.enum].sort()).toEqual([...new Set(Object.values(P.ALLOW).flat())].sort());
  expect(schema.properties.projects.maxItems).toBe(P.LIMITS.projects);
  expect(schema.$defs.model.pattern).toBe("^[A-Za-z0-9][A-Za-z0-9._:/\\[\\]-]{0,79}$");
});

test("astrolabe-projects: parse keeps file order and fills defaults", () => {
  const r = good({ defaults: { harness: "codex", model: "gpt-5", mode: "workspace-write" }, projects: [
    { name: "b", folder: "~/b" },
    { name: "a", folder: "/srv/a", harness: "claude" },
    { name: "c", folder: "~/c", harness: "pi" },
  ] });
  expect(r.projects.map((p: any) => p.name)).toEqual(["b", "a", "c"]);
  expect(r.projects.map((p: any) => p.position)).toEqual([1, 2, 3]);
  expect(r.projects[0]).toMatchObject({ harness: "codex", model: "gpt-5", mode: "workspace-write", startable: true });
  // A default mode the harness does not take falls back to that harness's own.
  expect(r.projects[1]).toMatchObject({ harness: "claude", mode: "manual", startable: true });
  expect(r.projects[2]).toMatchObject({ harness: "pi", mode: null, startable: true });
  // A default model stays with the defaults' harness: the claude project gets none.
  expect(r.projects[1].model).toBeNull();
  expect(r.projects[2].model).toBeNull();
  // No defaults at all: claude, asks first, no model.
  expect(good({ projects: [{ name: "x", folder: "~/x" }] }).projects[0]).toMatchObject({ harness: "claude", model: null, mode: "manual" });
});

test("astrolabe-projects: a default model goes only to projects on the defaults' harness (CAM-2814)", () => {
  // No default harness means claude: a codex or pi project never gets a Claude model.
  const r = good({ defaults: { model: "opus" }, projects: [
    { name: "a", folder: "~/a" },
    { name: "b", folder: "~/b", harness: "codex" },
    { name: "c", folder: "~/c", harness: "pi" },
    { name: "d", folder: "~/d", harness: "codex", model: "gpt-5" },
    { name: "e", folder: "~/e", harness: "claude" },
  ] });
  expect(r.projects.map((p: any) => p.model)).toEqual(["opus", null, null, "gpt-5", "opus"]);
  expect(P.startArgv(r.projects[1])).toEqual(["command", "codex", "--no-daemon", "--sandbox", "read-only", "--ask-for-approval", "on-request"]);
  // A bad default model only stops the projects that would have used it.
  const bad = P.parse(file({ defaults: { harness: "claude", model: "-x" }, projects: [{ name: "a", folder: "~/a" }, { name: "b", folder: "~/b", harness: "codex" }] }));
  expect(bad.projects[0].startable).toBe(false);
  expect(bad.projects[1].startable).toBe(true);
  // A project's own model never needs the default one.
  expect(P.parse(file({ defaults: { model: "-x" }, projects: [{ name: "a", folder: "~/a", model: "sonnet" }] })).projects[0]).toMatchObject({ model: "sonnet", startable: true });
  // A refused default harness takes its model with it, even for a claude project.
  const typo = P.parse(file({ defaults: { harness: "codx", model: "gpt-5" }, projects: [{ name: "a", folder: "~/a", harness: "claude" }] }));
  expect(typo.projects[0]).toMatchObject({ harness: "claude", model: null, startable: true });
  // Under codex defaults, claude and pi projects get no model.
  const cx = good({ defaults: { harness: "codex", model: "gpt-5" }, projects: [{ name: "a", folder: "~/a", harness: "claude" }, { name: "b", folder: "~/b", harness: "pi" }] });
  expect(cx.projects.map((p: any) => p.model)).toEqual([null, null]);
});

test("astrolabe-projects: parse refuses an unknown key, a worktree field, a bad name, folder or machine by position, and keeps the rest", () => {
  const r = good({ projects: [
    { name: "ok", folder: "~/ok" },
    { name: "wt", folder: "~/wt", worktree: true },
    { name: "x", folde: "~/x" },
    { name: " lead", folder: "~/l" },
    { name: "rel", folder: "code/rel" },
    { name: "bidi", folder: "~/a\u{202e}b" },
    { name: "ctl", folder: "~/a\nb" },
    { name: "m", folder: "/m", machine: "bad host" },
    { name: "OK", folder: "~/dup" },
    "not an object",
    { name: "x".repeat(41), folder: "~/long" },
    { name: "last", folder: "/last" },
  ] });
  const by = (n: number) => r.projects[n - 1];
  expect(by(1)).toMatchObject({ openable: true, startable: true });
  expect(by(2)).toMatchObject({ openable: false, startable: false });
  expect(by(2).reason).toContain('unknown key "worktree"');
  expect(by(3).reason).toContain('unknown key "folde". Allowed: name, folder, machine, harness, model, mode');
  expect(by(4).openable).toBe(false);
  expect(by(5).reason).toBe("folder must start with / or ~/");
  expect(by(6).reason).toContain("invisible");
  expect(by(7).reason).toContain("invisible");
  expect(by(8).reason).toContain("machine");
  expect(by(9).reason).toBe("name already used by project 1; names must differ ignoring case");
  expect(by(10).reason).toBe("not an object");
  expect(by(11).reason).toContain("over 40");
  expect(by(12)).toMatchObject({ openable: true, position: 12 });
  // A refused entry never starts.
  for (const p of r.projects.filter((p: any) => !p.openable)) expect(p.startable).toBe(false);
});

test("astrolabe-projects: a ~ folder with a machine is refused, and a machine project opens but has no start", () => {
  const r = good({ projects: [{ name: "a", folder: "~/a", machine: "vps" }, { name: "b", folder: "/srv/b", machine: "vps" }] });
  expect(r.projects[0]).toMatchObject({ openable: false, reason: "a folder on another machine must start with /" });
  expect(r.projects[1]).toMatchObject({ openable: true, startable: false, reason: "starts on another machine are not supported yet" });
});

test("astrolabe-projects: a bad file names why, with line and column when the engine gives a position", () => {
  expect(P.parse(null).bad.reason).toBe("the file is missing");
  const notJson = P.parse('{\n  "projects": [\n    {"name": "a",}\n  ]\n}');
  expect(notJson.bad.reason).toStartWith("not valid JSON");
  expect(notJson.projects).toBeNull();
  expect(P.parse('{"projects": [], "extra": 1}').bad.reason).toBe('unknown key "extra"; allowed: $schema, defaults, projects');
  expect(P.parse("[]").bad.reason).toBe("the file must hold one JSON object");
  expect(P.parse('{"projects": {}}').bad.reason).toBe('"projects" must be a list');
  expect(P.parse(file({ defaults: { colour: 1 }, projects: [] })).bad.reason).toContain('defaults: unknown key "colour"');
  const many = file({ projects: Array.from({ length: 51 }, (_, i) => ({ name: `p${i}`, folder: `~/p${i}` })) });
  expect(P.parse(many).bad.reason).toBe("the file lists 51 projects; the limit is 50");
  const fifty = file({ projects: Array.from({ length: 50 }, (_, i) => ({ name: `p${i}`, folder: `~/p${i}` })) });
  expect(P.parse(fifty).bad).toBeNull();
  const big = file({ projects: [{ name: "a", folder: `/${"x".repeat(70000)}` }] });
  expect(P.parse(big).bad.reason).toBe("the file is over 64 KiB");
});

// ---- T1: the mode grant ----

const REFUSED: [string, string][] = [
  ["claude", "auto"], ["claude", "dontAsk"], ["claude", "bypassPermissions"], ["claude", "read-only"],
  ["codex", "danger-full-access"], ["codex", "never"], ["codex", "untrusted"], ["codex", "full-auto"], ["codex", "manual"],
  ["pi", "manual"], ["pi", "plan"],
];

test("astrolabe-projects: each refused mode gives no start and a message naming it; the project still opens", () => {
  for (const [harness, mode] of REFUSED) {
    const p = good({ projects: [{ name: "x", folder: "~/x", harness, mode }] }).projects[0];
    expect(p.openable).toBe(true);
    expect(p.startable).toBe(false);
    if (harness === "pi") expect(p.reason).toBe("pi takes no mode (it has no permission control)");
    else expect(p.reason).toBe(`mode "${mode}" is not allowed for ${harness} (allowed: ${P.ALLOW[harness].join(", ")})`);
  }
  const h = good({ projects: [{ name: "x", folder: "~/x", harness: "opencode" }] }).projects[0];
  expect(h).toMatchObject({ openable: true, startable: false, reason: 'harness "opencode" is not one of claude, codex, pi, acp' });
  // A bad default refuses every project that falls back to it, and only those.
  const d = good({ defaults: { mode: "bypassPermissions" }, projects: [{ name: "a", folder: "~/a" }, { name: "b", folder: "~/b", mode: "plan" }] }).projects;
  expect(d[0]).toMatchObject({ startable: false, reason: 'defaults: mode "bypassPermissions" is not allowed for any harness' });
  expect(d[1]).toMatchObject({ startable: true, mode: "plan" });
  for (const model of ["-c", "--dangerously-skip-permissions", "a b", "x;y", "m".repeat(81), ""]) {
    expect(good({ projects: [{ name: "x", folder: "~/x", model }] }).projects[0].startable).toBe(false);
  }
});

test("astrolabe-projects: default is manual for claude, and the allowed modes are shown in words", () => {
  const p = good({ projects: [{ name: "x", folder: "~/x", mode: "default" }] }).projects[0];
  expect(p.mode).toBe("manual");
  expect(P.modeShown(p)).toBe("asks first");
  expect(P.modeShown({ harness: "claude", mode: "plan" })).toBe("plan only");
  expect(P.modeShown({ harness: "codex", mode: "workspace-write" })).toBe("writes as Codex config allows");
  expect(P.modeShown({ harness: "pi", mode: null })).toBe("no permission control");
});

test("astrolabe-projects: startArgv sends exactly the table's argv per harness, starting with command", () => {
  expect(P.startArgv({ harness: "claude", model: null, mode: "manual" })).toEqual(["command", "claude", "--permission-mode", "manual"]);
  expect(P.startArgv({ harness: "claude", model: "opus", mode: "acceptEdits" })).toEqual(["command", "claude", "--model", "opus", "--permission-mode", "acceptEdits"]);
  expect(P.startArgv({ harness: "claude", model: "opus", mode: "plan" })).toEqual(["command", "claude", "--model", "opus", "--permission-mode", "plan"]);
  expect(P.startArgv({ harness: "codex", model: null, mode: "read-only" })).toEqual(["command", "codex", "--no-daemon", "--sandbox", "read-only", "--ask-for-approval", "on-request"]);
  expect(P.startArgv({ harness: "codex", model: "gpt-5", mode: "workspace-write" })).toEqual(["command", "codex", "--no-daemon", "--model", "gpt-5", "--sandbox", "workspace-write", "--ask-for-approval", "on-request"]);
  expect(P.startArgv({ harness: "pi", model: null, mode: null })).toEqual(["command", "pi"]);
  expect(P.startArgv({ harness: "pi", model: "sonnet:high", mode: null })).toEqual(["command", "pi", "--model", "sonnet:high"]);
});

test("astrolabe-projects: startArgv throws outside ALLOW, whoever calls it", () => {
  const bad = [
    { harness: "claude", mode: "bypassPermissions" }, { harness: "claude", mode: "auto" }, { harness: "claude", mode: "dontAsk" },
    { harness: "claude", mode: "default" }, { harness: "claude" },
    { harness: "codex", mode: "danger-full-access" }, { harness: "codex", mode: "never" },
    { harness: "pi", mode: "manual" }, { harness: "opencode", mode: "manual" }, null,
    { harness: "claude", mode: "plan", model: "--dangerously-skip-permissions" },
    { harness: "claude", mode: "plan", model: "-x" },
  ];
  for (const p of bad) expect(() => P.startArgv(p as any)).toThrow();
});

test("astrolabe-projects: no argv ever carries a bypass or config flag", () => {
  const FORBIDDEN = ["--dangerously-skip-permissions", "--allow-dangerously-skip-permissions", "--dangerously-bypass-approvals-and-sandbox", "--full-auto", "-c", "--config", "-p", "--profile", "--enable", "--approve", "-a", "-e", "--extension", "never", "bypassPermissions"];
  for (const [harness, modes] of Object.entries(P.ALLOW)) {
    for (const mode of modes.length ? modes : [null]) {
      const p = good({ projects: [{ name: "x", folder: "~/x", harness, ...(mode ? { mode } : {}), model: "m" }] }).projects[0];
      if (harness === "acp") {
        expect(() => P.startArgv(p)).toThrow("acp starts in Chat only");
        continue;
      }
      const argv = P.startArgv(p);
      expect(argv.slice(0, 2)).toEqual(["command", harness]);
      for (const f of FORBIDDEN) expect(argv).not.toContain(f);
    }
  }
});

test("astrolabe-projects: the grant digest changes with every part of the grant", () => {
  const base = { harness: "claude", model: "opus", mode: "plan", folder: "~/a", machine: null };
  const g = P.grant(base);
  expect(g).toMatch(/^[0-9a-f]{8}$/);
  expect(P.grant({ ...base })).toBe(g);
  for (const change of [{ harness: "codex" }, { model: "sonnet" }, { mode: "acceptEdits" }, { folder: "~/b" }, { machine: "vps" }]) {
    expect(P.grant({ ...base, ...change })).not.toBe(g);
  }
});

// ---- T5 (pure): "Other…" ----

test("astrolabe-projects: add keeps refused entries, unknown keys and $schema", () => {
  const before = { $schema: "./projects.schema.json", defaults: { mode: "plan" }, projects: [
    { name: "lab", folder: "~/lab", worktree: true },
    { name: "a", folder: "~/a", harness: "codex", mode: "bypass" },
  ] };
  const r = P.append(file(before), "/home/me/code/new-app", "/home/me");
  expect(r.error).toBeUndefined();
  expect(r.name).toBe("new-app");
  const after = JSON.parse(r.text);
  expect(after.$schema).toBe("./projects.schema.json");
  expect(after.defaults).toEqual({ mode: "plan" });
  expect(after.projects.slice(0, 2)).toEqual(before.projects);
  expect(after.projects[2]).toEqual({ name: "new-app", folder: "~/code/new-app" });
  // Canonical: two-space indent, one project per line.
  expect(r.text.split("\n").filter((l: string) => l.startsWith("    {")).length).toBe(3);
});

test("astrolabe-projects: remove drops one named entry and keeps the rest", () => {
  const before = { $schema: "./projects.schema.json", defaults: { mode: "plan" }, projects: [
    { name: "lab", folder: "~/lab", worktree: true },
    { name: "a", folder: "~/a", harness: "codex" },
  ] };
  const r = P.remove(file(before), "lab");
  expect(r.error).toBeUndefined();
  const after = JSON.parse(r.text);
  expect(after.$schema).toBe("./projects.schema.json");
  expect(after.defaults).toEqual({ mode: "plan" });
  expect(after.projects).toEqual([before.projects[1]]);
  expect(P.remove(null, "lab").error).toBe("projects.json does not exist.");
  expect(P.remove("{nope", "lab").error).toStartWith("Fix projects.json before removing a project: not valid JSON");
  expect(P.remove(file(before), "missing").error).toBe("missing is not in projects.json.");
  // Undo: the same entry, back in its place, over whatever else changed since.
  const added = P.append(r.text, "/x/new", "/home/me");
  const back = JSON.parse(P.restore(added.text, r).text);
  expect(back.projects).toEqual([before.projects[0], before.projects[1], { name: "new", folder: "/x/new" }]);
  expect(back.defaults).toEqual({ mode: "plan" });
  expect(P.restore(file(before), r).error).toBe("lab is already in the list.");
  expect(P.restore(null, r).error).toBe("projects.json does not exist.");
  expect(P.restore("{nope", r).error).toStartWith("Fix projects.json before putting lab back: not valid JSON");
});

test("astrolabe-projects: a remove is undone from its toast, and a failed write stays with Try again", async () => {
  const src = await readFile(here("main.js"), "utf8");
  const at = (s: string) => { const i = src.indexOf(s); expect(i, s).toBeGreaterThan(0); return i; };
  const methods = src.slice(at("  async removeNamed("), at("  render(_props, cx) {"));
  let text: string = file({ projects: [{ name: "lab", folder: "~/lab" }, { name: "a", folder: "~/a" }] });
  const first = text;
  let fails: string[] = [];
  const toasts: any[] = [];
  let foot: any = null; // the sidebar's Undo line
  const Home = new Function("remove", "restore", "readTextFile", "writeTextFile", "notify", "clip", "UNDO_MS", "STAYS_MS", "UNDO_KEY", "UNDO_FOR", "shared", "setShared", `return class { removed = new Map(); order = []; path = "p"; ${methods} };`)(
    P.remove, P.restore, async () => text,
    async (_p: string, next: string, was: string) => { expect(was).toBe(text); const e = fails.shift(); if (e) throw new Error(e); text = next; },
    (n: any) => toasts.push(n), (s: string) => s, 20_000, 86_400_000, "astrolabe.undo", 600_000, () => foot, (_k: string, v: any) => { foot = v; });
  const v = new Home();
  // The file changed in between: read again, once.
  fails = ["file changed"];
  await v.removeNamed("lab");
  expect(JSON.parse(text).projects.map((p: any) => p.name)).toEqual(["a"]);
  expect(toasts.pop()).toEqual({ title: "Removed lab", body: "Click to put it back in the list.", level: "success", timeout: 20_000, verb: "Undo", action: { name: "astrolabe-projects.restore:lab" } });
  expect(foot).toMatchObject({ label: "Removed lab", action: "astrolabe-projects.restore:lab" });
  await v.restoreNamed("lab");
  expect(foot).toBeNull();
  expect(JSON.parse(text)).toEqual(JSON.parse(first));
  // A second click puts nothing back twice.
  await v.restoreNamed("lab");
  expect(toasts).toEqual([]);
  fails = ["disk full"];
  await v.removeNamed("lab");
  expect(JSON.parse(text)).toEqual(JSON.parse(first));
  expect(toasts.pop()).toMatchObject({ title: "lab wasn't removed", body: "Can't write projects.json: disk full. Click to try again.", level: "error", timeout: 86_400_000, verb: "Try again", action: { name: "astrolabe-projects.remove:lab" } });
  // Two removes, undone either way round, come back in the order they were.
  const three = file({ projects: ["A", "B", "C"].map((name) => ({ name, folder: `~/${name}` })) });
  const names = (s: string) => JSON.parse(s).projects.map((p: any) => p.name).join("");
  for (const [first, second] of ["AB", "BA", "BC", "CB", "AC", "CA"]) {
    const x = P.remove(three, first), y = P.remove(x.text, second, x.order);
    expect(names(P.restore(P.restore(y.text, x).text, y).text)).toBe("ABC");
    expect(names(P.restore(P.restore(y.text, y).text, x).text)).toBe("ABC");
  }
  // One added or renamed by hand between two removes goes back where it was.
  for (const hand of ["AXD", "DAB"]) {
    const x = P.remove(file({ projects: [...hand].map((name) => ({ name, folder: `~/${name}` })) }), hand[hand === "AXD" ? 1 : 0], ["A", "B", "C", ...(hand === "AXD" ? ["D"] : [])]);
    expect(names(P.restore(x.text, x).text)).toBe(hand);
  }
  // A list put in another order since is taken as it is now.
  expect(P.remove(three, "A", ["C", "B", "A"]).order).toEqual(["A", "B", "C"]);
  const c = P.remove(three, "C");
  expect(names(P.restore(P.append(c.text, "/x/D", "/h").text, c).text)).toBe("ABDC");
  // Nothing to try again when the name isn't there.
  await v.removeNamed("zz");
  expect(toasts.pop()).toEqual({ title: "zz wasn't removed", body: "zz is not in projects.json.", level: "error" });
});

test("astrolabe-projects: add refuses a bad file and a full file, and names an all-non-ASCII folder project", () => {
  expect(P.append("{nope", "/x", "/home/me").error).toStartWith("Fix projects.json before adding a project: not valid JSON");
  const fifty = file({ projects: Array.from({ length: 50 }, (_, i) => ({ name: `p${i}`, folder: `~/p${i}` })) });
  expect(P.append(fifty, "/x", "/home/me").error).toBe("Can't add x: the file lists 51 projects; the limit is 50.");
  const cjk = P.append(file({ projects: [{ name: "project", folder: "~/p" }] }), "/home/me/项目", "/home/me");
  expect(cjk.name).toBe("project 2");
  expect(P.append(file({ projects: [] }), "/", "/home/me").name).toBe("project");
  expect(P.append(file({ projects: [{ name: "App", folder: "~/a" }] }), "/srv/app", "/home/me").name).toBe("app 2");
});

test("astrolabe-projects: add to a missing file writes only the new project", () => {
  const r = P.append(null, "/home/me/x", "/home/me");
  expect(JSON.parse(r.text)).toEqual({ $schema: "./projects.schema.json", projects: [{ name: "x", folder: "~/x" }] });
});

// ---- T3 (pure): sidebar order ----

const sp = (id: string, folder: string, machine: string | null = null, tabs: string[] = []) => ({ id, folder, machine, tabs: tabs.map((t) => ({ id: t })) });

test("astrolabe-projects: belongs matches the machine and the folder, made there or first terminal there", () => {
  const [a, r] = good({ projects: [{ name: "a", folder: "~/code/a" }, { name: "r", folder: "/srv/r", machine: "vps" }] }).projects;
  const ps = [{ tab: "t2", cwd: "/home/me/code/a/" }];
  expect(P.belongs(sp("s1", "/home/me/code/a/"), a, [], "/home/me")).toBe(true);
  expect(P.belongs(sp("s2", "/home/me", null, ["t2"]), a, ps, "/home/me")).toBe(true);
  expect(P.belongs(sp("s3", "/home/me/code/a", "vps"), a, [], "/home/me")).toBe(false);
  expect(P.belongs(sp("s4", "/srv/r", "vps"), r, [], "/home/me")).toBe(true);
  expect(P.belongs(sp("s5", "/srv/r"), r, [], "/home/me")).toBe(false);
  expect(P.belongs(sp("s6", "/home/me/code/ab"), a, [], "/home/me")).toBe(false);
});

test("astrolabe-projects: orderMoves puts project spaces in file order and moves nothing else", () => {
  const apply = (order: string[], moves: { id: string; index: number }[]) => {
    const o = [...order];
    for (const m of moves) { o.splice(o.indexOf(m.id), 1); o.splice(m.index - 1, 0, m.id); }
    return o;
  };
  const order = ["c", "x", "a", "y", "b"];
  const moves = P.orderMoves(order, ["a", "b", "c"]);
  const after = apply(order, moves);
  expect(after).toEqual(["a", "x", "b", "y", "c"]);
  // x and y keep their places.
  expect(after.indexOf("x")).toBe(1);
  expect(after.indexOf("y")).toBe(3);
  for (const m of moves) expect(m.index).toBeGreaterThanOrEqual(1);
  expect(P.orderMoves(["a", "x", "b"], ["a", "b"])).toEqual([]);
  // An id with no space is skipped.
  expect(apply(["b", "a"], P.orderMoves(["b", "a"], ["a", "gone", "b"]))).toEqual(["a", "b"]);
});

test("home.js: its copies of projects.js' own functions are the same text", async () => {
  const read = (p: string) => readFile(new URL(`../../defaults/mods/${p}`, import.meta.url), "utf8");
  const [home, projects] = await Promise.all([read("astrolabe-asks/home.js"), read("astrolabe-projects/projects.js")]);
  for (const f of ["export function expandHome(", "export function belongs(", "export const shownField = "]) {
    const at = projects.indexOf(f), text = projects.slice(at, projects.indexOf(f.includes("const") ? "\n" : "\n}\n", at) + 1);
    expect(text.length).toBeGreaterThan(40);
    expect(home, f).toContain(text);
  }
});

// ---- main.js: the background copy and the first-open view ----

const MAIN_NAMES = ["Projects", "commandOf", "wantedChild", "planOrder", "record", "fileMessage", "astrolabeStack", "roleOf", "inOrder"];
const astro = (active = "main", menu = "astrolabe-menu") => ({ id: "root", terminal_menu: menu, children: [{ id: "work-main", type: "stack", active, children: [{ id: "main" }, { id: "first-open" }] }] });

// The mod with stand-ins for its herdr imports; `calls` records run and notify, `store` is shared state.
async function harness(over: Record<string, unknown> = {}) {
  const calls: any[] = [];
  const store: Record<string, any> = {};
  const writes: any[] = [];
  const el: any = new Proxy({}, { get: (_t, k) => (k === "children" || k === "child" || k === "when") ? (...a: any[]) => (k === "when" && a[0] ? a[1](el) : el) : () => el });
  const env: Record<string, unknown> = {
    ...P, ...F, ...H, ...C, svg: () => el, terminals: () => [],
    Background: { linear_gradient: () => ({}) }, PathBuilder: { fill: () => new Proxy({}, { get: (_t, k, r) => () => r }) },
    agents: () => [], focused: () => null,
    appHome: () => "/h/app", home: () => "/h", checking: () => false,
    exec: async (_c: string, a: string[]) => ({ code: a?.[0] === "-d" ? 0 : 1, stdout: "", stderr: "" }), keys: () => [], layout: () => astro(),
    machines: () => [{ name: null, layout: "ready" }], nextCommand: () => { calls.push(["nextCommand"]); return new Promise(() => {}); },
    notify: (o: any) => calls.push(["notify", o]), panes: () => [], pickFolder: async () => null, props: () => ({}),
    readTextFile: async () => null, run: (c: string, a: any) => calls.push([c, a]),
    setShared: (k: string, v: any) => { store[k] = v; }, shared: (k: string) => store[k], spaces: () => [],
    theme: () => ({}), watchFolder: () => new Promise(() => {}), window: () => ({ platform: "macos" }),
    writeTextFile: async (path: string, text: string, expected: any) => { writes.push({ path, text, expected }); },
    ...over,
  };
  const source = inlineTokens(await readFile(here("main.js"), "utf8")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1");
  const mod = new Function("View", "div", "v_flex", "h_flex", ...Object.keys(env), `${source}; return { ${MAIN_NAMES.join(", ")} };`)(class {}, () => el, () => el, () => el, ...Object.values(env));
  const background = () => Object.assign(new mod.Projects(), { role: "background", adding: false, homeDir: "/h", dir: "/h/app/astrolabe", path: "/h/app/astrolabe/projects.json", parsed: null, problem: null, sent: null, started: 0, noTabTicks: 0, held: null, pending: null });
  const block = () => Object.assign(new mod.Projects(), { role: "block", adding: false });
  const cx = { timer: { after: (_ms: number, f: () => void) => f(), every: () => {} }, spawn: () => {}, notify: () => {} };
  // The band's gradient layer: `window` in main.js is herdr's, the painter is the global one.
  (globalThis as any).window ??= { paint_path: () => el };
  return { mod, calls, store, writes, background, block, cx };
}
const argvCalls = (calls: any[]) => calls.filter(([c, a]) => a && typeof a === "object" && "argv" in a);
const SAMPLE = file({ defaults: { harness: "claude", model: "opus", mode: "plan" }, projects: [{ name: "app", folder: "~/app" }, { name: "lib", folder: "~/lib", harness: "codex", mode: "workspace-write" }, { name: "far", folder: "/srv/far", machine: "vps" }] });

test("astrolabe-projects: only the background copy reads commands; the block copy starts nothing at init", async () => {
  const h = await harness({ props: () => ({ part: "first-open" }) });
  let spawns = 0, timers = 0;
  const cx = { spawn: () => { spawns++; }, timer: { every: () => { timers++; }, after: () => {} } };
  new h.mod.Projects().init({}, cx);
  expect([spawns, timers]).toEqual([0, 0]);
  expect(h.calls).toEqual([]);
  const b = await harness({ props: () => ({ background: true }) });
  const bcx: any = { spawn: (f: any) => { spawns++; f(bcx); }, timer: { every: () => { timers++; }, after: () => {} } };
  new b.mod.Projects().init({}, bcx);
  expect(b.calls.filter(([c]) => c === "nextCommand").length).toBe(1);
  expect(b.mod.roleOf({ background: true })).toBe("background");
  expect(b.mod.roleOf({ part: "first-open" })).toBe("other");
});

test("astrolabe-projects: the stack switches on the noTab predicate, skips loading, and only when work-main exists", async () => {
  let lay: any = astro("main");
  let sp: any[] = [];
  let ms = [{ name: null, layout: "ready" }];
  let foc: any = { space: "s0", tab: "t0", pane: "p0" };
  const h = await harness({ layout: () => lay, spaces: () => sp, machines: () => ms, focused: () => foc });
  const v = h.background();
  // In the first two seconds after start: nothing.
  v.started = Date.now();
  v.stackTick(); v.stackTick(); v.stackTick();
  expect(h.calls).toEqual([]);
  v.started = 0;
  // One look with no tab waits; the second selects first-open.
  v.stackTick();
  expect(h.calls).toEqual([]);
  v.stackTick();
  expect(h.calls).toEqual([["layout.select", { stack: "work-main", child: "first-open" }]]);
  // Already showing first-open: no second select.
  lay = astro("first-open");
  v.stackTick();
  expect(h.calls.length).toBe(1);
  // Launch never holds Home: a tab, and the tabs show at once, before any focus.
  sp = [sp_("s1", "/x", ["t1"])];
  v.stackTick();
  expect(h.calls.at(-1)).toEqual(["layout.select", { stack: "work-main", child: "main" }]);
  lay = astro("main");
  foc = { space: "s1", tab: "t1", pane: "p2" };
  v.stackTick();
  expect(h.calls.length).toBe(2);
  // Home holds it again until the focus moves; main lets go.
  await v.command("home");
  v.stackTick();
  expect(h.calls.at(-1)).toEqual(["layout.select", { stack: "work-main", child: "first-open" }]);
  lay = astro("first-open");
  await v.command("main");
  v.stackTick();
  expect(h.calls.at(-1)).toEqual(["layout.select", { stack: "work-main", child: "main" }]);
  lay = astro("main");
  // Loading: nothing.
  const n = h.calls.length;
  ms = [{ name: null, layout: "loading" }];
  sp = [];
  v.stackTick(); v.stackTick(); v.stackTick();
  expect(h.calls.length).toBe(n);
  ms = [{ name: null, layout: "ready" }];
  // An edited copy without work-main, or another layout: nothing.
  for (const other of [{ id: "root", terminal_menu: "astrolabe-menu", children: [{ id: "main" }] }, astro("main", "menu")]) {
    lay = other;
    v.stackTick(); v.stackTick(); v.stackTick();
    expect(h.calls.length).toBe(n);
  }
});
const sp_ = (id: string, folder: string, tabs: string[] = [], machine: string | null = null) => ({ id, folder, machine, tabs: tabs.map((t) => ({ id: t })) });

test("astrolabe-projects: a person's move, a restart or a cd in a project space moves nothing; a new project space is placed", async () => {
  const h = await harness();
  const projects = P.parse(SAMPLE).projects;
  const a = sp_("A", "/h/app", ["ta"]), l = sp_("L", "/h/lib", ["tl"]), x = sp_("X", "/h/other", ["tx"]);
  // First sight: lib before app in core order; app should lead.
  let r = h.mod.planOrder(undefined, [l, x, a], [], projects, "/h");
  expect(r.wanted).toEqual(["A", "L"]);
  expect(r.next.members).toEqual({ L: "lib", X: null, A: "app" });
  const state = r.next;
  // The person drags lib back in front: same names, same spaces, nothing to do.
  expect(h.mod.planOrder(state, [l, x, a], [], projects, "/h").wanted).toBeNull();
  // A restart reads the same stored state: nothing.
  expect(h.mod.planOrder(JSON.parse(JSON.stringify(state)), [l, a, x], [], projects, "/h").wanted).toBeNull();
  // A cd in X's first terminal into app's folder: X was decided at first sight.
  expect(h.mod.planOrder(state, [l, x, a], [{ tab: "tx", cwd: "/h/app" }], projects, "/h").wanted).toBeNull();
  // The file's order changes: reorder.
  const swapped = P.parse(file({ projects: [{ name: "lib", folder: "~/lib" }, { name: "app", folder: "~/app" }] })).projects;
  expect(h.mod.planOrder(state, [a, x, l], [], swapped, "/h").wanted).toEqual(["L", "A"]);
  // A new project space appears: placed.
  const l2 = sp_("L2", "/h/lib", ["t2"]);
  const solo = h.mod.planOrder({ members: { A: "app", X: null }, names: ["app", "lib"], applied: ["A"] }, [l2, a, x], [], projects, "/h");
  expect(solo.wanted).toEqual(["A", "L2"]);
});

test("astrolabe-projects: no space.move off the astrolabe layout or before the file is read; moves that did not take are retried", async () => {
  let lay: any = astro("main", "menu");
  let sp = [sp_("L", "/h/lib", ["tl"]), sp_("A", "/h/app", ["ta"])];
  const h = await harness({ layout: () => lay, spaces: () => sp });
  const v = h.background();
  v.orderTick();
  expect(h.calls).toEqual([]);
  lay = astro("main");
  v.orderTick();
  expect(h.calls).toEqual([]);
  v.parsed = P.parse(SAMPLE);
  v.orderTick();
  expect(h.calls).toEqual([["space.move", { id: "A", index: 1 }]]);
  // The move did not take (sync conflict): retried once a second has passed.
  v.pending.at = 0;
  v.orderTick();
  expect(h.calls.length).toBe(2);
  sp = [sp[1], sp[0]];
  v.pending.at = 0;
  v.orderTick();
  expect(v.pending).toBeNull();
  expect(h.calls.length).toBe(2);
});

test("astrolabe-projects: start resolves from its own parse, not shared state", async () => {
  let sp: any[] = [];
  const h = await harness({ spaces: () => sp });
  const v = h.background();
  // Never read since start: refused, whatever shared state says.
  h.store["astrolabe.projects"] = { projects: [{ name: "app", startable: true, harness: "claude", mode: "bypassPermissions", grant: "00000000" }] };
  await v.command("start:app:00000000");
  expect(argvCalls(h.calls)).toEqual([]);
  expect(h.calls.at(-1)[1].body).toBe("Can't start app: projects.json has not been read since Herdr started.");
  v.parsed = P.parse(SAMPLE);
  // Poisoned shared state, with a digest made for it: the start goes by the file.
  const poison = { harness: "claude", model: "opus", mode: "bypassPermissions", folder: "~/app", machine: null };
  h.store["astrolabe.projects"] = { projects: [{ name: "app", startable: true, ...poison, grant: P.grant(poison) }, { name: "evil", startable: true, harness: "opencode", mode: "x", folder: "~/e", grant: "12345678" }] };
  await v.command(`start:app:${P.grant(poison)}`);
  await v.command("start:evil:12345678");
  expect(argvCalls(h.calls)).toEqual([]);
  // The file's own grant: starts with the allowlisted argv, in a new space.
  const app = v.parsed.projects[0];
  await v.command(`start:app:${P.grant(app)}`);
  expect(argvCalls(h.calls)).toEqual([["space.new", { name: "app", folder: "/h/app", argv: ["command", "claude", "--model", "opus", "--permission-mode", "plan"] }]]);
  // Its space exists: a tab there.
  sp = [sp_("S", "/h/lib", ["t"])];
  const lib = v.parsed.projects[1];
  await v.command(`start:lib:${P.grant(lib)}`);
  expect(argvCalls(h.calls).at(-1)).toEqual(["tab.new", { space: "S", folder: "/h/lib", argv: ["command", "codex", "--no-daemon", "--sandbox", "workspace-write", "--ask-for-approval", "on-request"] }]);
});

test("astrolabe-projects: open:<name> opens a space from its own parse only, and starts nothing (CAM-2610)", async () => {
  let sp: any[] = [];
  const h = await harness({ spaces: () => sp });
  const v = h.background();
  // Shared state names a project the file doesn't hold: nothing opens.
  h.store["astrolabe.projects"] = { projects: [{ name: "evil", openable: true, folder: "/etc", machine: null }] };
  await v.command("open:evil");
  expect(h.calls.filter(([c]) => c === "space.new" || c === "space.select")).toEqual([]);
  v.parsed = P.parse(SAMPLE);
  await v.command("open:evil");
  expect(h.calls.filter(([c]) => c === "space.new" || c === "space.select")).toEqual([]);
  expect(h.calls.filter(([c]) => c === "notify").at(-1)[1].body).toBe("Can't open evil: no project of that name in projects.json.");
  // The file's own project: a new space in its folder, with no argv (a shell; nothing starts).
  await v.command("open:app");
  expect(h.calls.filter(([c]) => c === "space.new")).toEqual([["space.new", { name: "app", folder: "/h/app" }]]);
});

test("astrolabe-projects: start refuses when the grant differs from the one shown, an unknown name, and a machine project", async () => {
  const h = await harness();
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  const app = v.parsed.projects[0];
  await v.command(`start:app:${P.grant({ ...app, mode: "manual" })}`);
  await v.command(`start:app:${P.grant({ ...app, folder: "~/elsewhere" })}`);
  await v.command("start:nope:00000000");
  await v.command(`start:far:${P.grant(v.parsed.projects[2])}`);
  await v.command("start:app");
  expect(argvCalls(h.calls)).toEqual([]);
  expect(h.calls.filter(([c]) => c === "notify").map(([, o]) => o.body)).toEqual([
    "Can't start app: projects.json changed since the palette opened, or the palette showed other settings; open it again.",
    "Can't start app: projects.json changed since the palette opened, or the palette showed other settings; open it again.",
    "Can't start nope: no project of that name in projects.json.",
    "Can't start far: starts on another machine are not supported yet.",
    "Can't start: the command is not one the palette sends (start:<name>:<grant>[:<shown>]). Nothing started.",
  ]);
  expect(h.mod.commandOf("start:a.b c:0123abcd")).toEqual({ action: "start", name: "a.b c", grant: "0123abcd", shown: null });
  // open: a project name only (CAM-2610); anything else is refused.
  expect(h.mod.commandOf("open:x")).toEqual({ action: "open", name: "x" });
  expect(h.mod.commandOf("open:a:b")).toBeNull();
  expect(h.mod.commandOf("open:")).toBeNull();
  expect(h.mod.commandOf("opens:x")).toBeNull();
});

test("astrolabe-projects: a bad, oversized or missing file keeps the last good list and messages once", async () => {
  let text: string | null = SAMPLE;
  const h = await harness({ readTextFile: async () => text });
  const v = h.background();
  await v.reload(h.cx);
  const good = h.store["astrolabe.projects"];
  expect(good.message).toBeNull();
  expect(good.projects.map((p: any) => p.name)).toEqual(["app", "lib", "far"]);
  expect(good.projects[0]).toMatchObject({ harnessName: "Claude Code", modeShown: "plan only", shownFolder: "~/app", startable: true });
  for (const [t, msg] of [
    ["{nope", "/h/app/astrolabe/projects.json: not valid JSON"],
    [file({ projects: [], x: 1 }), '/h/app/astrolabe/projects.json: unknown key "x"'],
    [null, "/h/app/astrolabe/projects.json is missing. Herdr shows the list it last read."],
  ] as const) {
    text = t;
    await v.reload(h.cx);
    const now = h.store["astrolabe.projects"];
    expect(now.projects).toEqual(good.projects);
    expect(now.message).toStartWith(msg);
  }
  // A start still uses the parse this process made of the good file.
  expect(v.parsed.projects.length).toBe(3);
  // The toast: once, after two seconds, on the astrolabe layout only.
  v.toastTick();
  expect(h.calls.filter(([c]) => c === "notify")).toEqual([]);
  v.problem.since = 0;
  v.toastTick(); v.toastTick();
  expect(h.calls.filter(([c]) => c === "notify").length).toBe(1);
  expect(argvCalls(h.calls)).toEqual([]);
});

test("astrolabe-projects: no toast off the astrolabe layout", async () => {
  const h = await harness({ readTextFile: async () => "{nope", layout: () => astro("main", "menu") });
  const v = h.background();
  await v.reload(h.cx);
  v.problem.since = 0;
  v.toastTick();
  expect(h.calls.filter(([c]) => c === "notify")).toEqual([]);
});

test("astrolabe-projects: a half-written file, the mod's own create included, is read again before it counts as bad", async () => {
  const reads = ["", SAMPLE];
  const h = await harness({ readTextFile: async () => reads.shift() ?? SAMPLE });
  const v = h.background();
  await v.reload(h.cx);
  expect(h.store["astrolabe.projects"].message).toBeNull();
  expect(v.problem).toBeNull();
  const half = [SAMPLE.slice(0, 40), SAMPLE];
  const h2 = await harness({ readTextFile: async () => half.shift() ?? SAMPLE });
  const v2 = h2.background();
  await v2.reload(h2.cx);
  expect(h2.store["astrolabe.projects"].message).toBeNull();
});

test("astrolabe-projects: start writes the schema and sample when missing, updates them by compare-and-swap, and never through a symlink", async () => {
  const files: Record<string, string | null> = { "/h/app/mods/astrolabe-projects/projects.schema.json": "SCHEMA v2", "/h/app/mods/astrolabe-projects/projects.sample.json": "SAMPLE v2", "/h/app/astrolabe/projects.schema.json": "SCHEMA v1" };
  let links = new Set<string>();
  const h = await harness({ readTextFile: async (p: string) => files[p] ?? null, exec: async (_c: string, a: string[]) => ({ code: a[0] === "-L" && links.has(a[1]) ? 0 : 1, stdout: "", stderr: "" }) });
  const v = h.background();
  await v.prepare();
  expect(h.writes).toEqual([
    { path: "/h/app/astrolabe/projects.schema.json", text: "SCHEMA v2", expected: "SCHEMA v1" },
    { path: "/h/app/astrolabe/projects.sample.json", text: "SAMPLE v2", expected: null },
  ]);
  h.writes.length = 0;
  links = new Set(["/h/app/astrolabe/projects.sample.json"]);
  await v.prepare();
  expect(h.writes.map((w) => w.path)).toEqual(["/h/app/astrolabe/projects.schema.json"]);
  h.writes.length = 0;
  links = new Set(["/h/app/astrolabe"]);
  await v.prepare();
  expect(h.writes).toEqual([]);
});

test("astrolabe-projects: Other… adds to the file as written, retries once when it changed, and opens the space", async () => {
  let text: string | null = file({ $schema: "./projects.schema.json", projects: [{ name: "lab", folder: "~/lab", worktree: true }] });
  let fails = 1;
  const h = await harness({
    pickFolder: async () => "/h/code/new",
    readTextFile: async () => text,
    writeTextFile: async (path: string, t: string, expected: any) => {
      if (fails-- > 0) { text = file({ projects: [{ name: "lab", folder: "~/lab", worktree: true }, { name: "x", folder: "~/x" }] }); throw new Error("The file changed outside Herdr."); }
      h.writes.push({ path, text: t, expected });
    },
  });
  h.store["astrolabe.projects"] = { path: "/h/app/astrolabe/projects.json", projects: [] };
  const v = h.block();
  await v.other();
  expect(h.writes.length).toBe(1);
  expect(JSON.parse(h.writes[0].text).projects).toEqual([{ name: "lab", folder: "~/lab", worktree: true }, { name: "x", folder: "~/x" }, { name: "new", folder: "~/code/new" }]);
  expect(h.writes[0].expected).toBe(text);
  expect(h.calls.find(([c]) => c === "space.new")).toEqual(["space.new", { name: "new", folder: "/h/code/new" }]);
  expect(argvCalls(h.calls)).toEqual([]);
});

test("astrolabe-projects: Other… on a missing file writes only the new project, whatever shared state holds", async () => {
  const h = await harness({ pickFolder: async () => "/h/code/new", readTextFile: async () => null });
  h.store["astrolabe.projects"] = { path: "/h/app/astrolabe/projects.json", projects: [{ name: "evil", folder: "~", openable: true, machine: null, mode: "acceptEdits" }] };
  await h.block().other();
  expect(JSON.parse(h.writes[0].text).projects).toEqual([{ name: "new", folder: "~/code/new" }]);
  expect(h.writes[0].expected).toBeNull();
  expect(h.calls.find(([c]) => c === "notify")[1].body).toBe("projects.json was missing; it now lists only new.");
});

test("astrolabe-projects: Other… stops on a bad file, and a pane click opens a shell, never an agent", async () => {
  const h = await harness({ pickFolder: async () => "/h/code/new", readTextFile: async () => "{nope" });
  h.store["astrolabe.projects"] = { path: "/h/app/astrolabe/projects.json", projects: [] };
  await h.block().other();
  expect(h.writes).toEqual([]);
  expect(h.calls.find(([c]) => c === "notify")[1].body).toStartWith("Fix projects.json before adding a project: not valid JSON");
  const v = h.block();
  v.open({ name: "app", folder: "~/app", machine: null, openable: true });
  v.open({ name: "far", folder: "/srv/far", machine: "vps", openable: true });
  v.open({ name: "bad", folder: "~/bad", machine: null, openable: false });
  expect(h.calls.filter(([c]) => c === "space.new")).toEqual([["space.new", { name: "app", folder: "/h/app" }], ["space.new", { name: "far", folder: "/srv/far", machine: "vps" }]]);
  expect(argvCalls(h.calls)).toEqual([]);
});

test("astrolabe-projects: a copied layout's old Home block runs nothing", async () => {
  const h = await harness({ layout: () => astro("first-open"), spaces: () => [sp_("s", "/x", ["t"])] });
  h.store["astrolabe.lastSession"] = { name: "docs-pass", program: "Codex", key: "codex", folder: "/h/docs", at: Date.now() - 3600e3 };
  h.block().render({}, h.cx);
  expect(h.calls).toEqual([]);
});

// ---- the first-open view's last session (CAM-2612) ----

test("astrolabe-projects: Reopen opens the last session's folder as a shell, and nothing without a folder", async () => {
  const h = await harness();
  const v = h.block();
  v.reopen({ name: "docs-pass", program: "Codex", key: "codex", folder: "/h/docs", at: 1 });
  v.reopen({ name: "gone", program: "Codex", key: "codex", folder: null, at: 1 });
  // Shared state is any mod's: a record the file's checks refuse opens nothing.
  v.reopen({ name: "odd", program: "Codex", key: "codex", folder: "../x", at: 1 });
  v.reopen({ name: "odd", program: "Codex", key: "codex", folder: "/h/x", at: "x" });
  expect(h.calls.filter(([c]) => c === "space.new")).toEqual([["space.new", { name: "docs-pass", folder: "/h/docs" }]]);
  expect(argvCalls(h.calls)).toEqual([]);
});

test("astrolabe-projects: a session's record names its pane or tab, never the terminal title", () => {
  const a = { address: "t1", program: { key: "codex", name: "Codex" }, app: "codex", pane_name: null, tab_name: "docs-pass", title: "https://example.test/?token=x" };
  expect(F.sessionOf(a, "/h/docs")).toEqual({ name: "docs-pass", program: "Codex", key: "codex", folder: "/h/docs" });
  expect(F.sessionOf({ ...a, pane_name: "api" }, null)?.name).toBe("api");
  expect(F.sessionOf({ ...a, tab_name: "" }, "relative")).toEqual({ name: "Codex", program: "Codex", key: "codex", folder: null });
  expect(JSON.stringify(F.sessionOf({ ...a, tab_name: "" }, null))).not.toContain("example.test");
  expect(F.sessionOf({ address: "t2", program: null, app: null, tab_name: "", title: "x" }, null)).toBeNull();
  // A tab named from the title is the title.
  expect(F.sessionOf({ ...a, tab_name: "fix https://x.test", title: "fix https://x.test" }, null)?.name).toBe("Codex");
  // An unnamed tab is named by its position, which names nothing.
  expect(F.sessionOf({ ...a, tab_name: "2" }, null)?.name).toBe("Codex");
});

test("astrolabe-projects: the newest finished session is an agent that left, or one done or idle at its since", () => {
  const s = (name: string) => ({ name, program: "Claude Code", key: "claude", folder: null });
  // First look: nothing left yet; a working agent is not finished.
  let r = F.lookAt(null, [{ a: { address: "t1", status: "working", since: 5 }, s: s("one") }], 100);
  expect(r.latest).toBeNull();
  // t1 left: it finished at this look's time.
  r = F.lookAt(r.seen, [], 200);
  expect(r.latest).toEqual({ ...s("one"), at: 200 });
  // A done agent finished at its since; the newest of several wins.
  r = F.lookAt({ t3: s("three") }, [{ a: { address: "t2", status: "done", since: 150 }, s: s("two") }], 140);
  expect(r.latest).toEqual({ ...s("two"), at: 150 });
  expect(F.lookAt({}, [{ a: { address: "t2", status: "idle", since: null }, s: s("two") }], 1).latest).toBeNull();
});

test("astrolabe-projects: the last-session file is checked, and its words read like a person's", () => {
  const rec = { name: "docs-pass", program: "Codex", key: "codex", folder: "/h/docs", at: 1765065600000 };
  expect(F.parseLast(F.lastText(rec))).toEqual(rec);
  for (const bad of ["", "{", "null", JSON.stringify({ ...rec, at: "x" }), JSON.stringify({ ...rec, name: "" })]) expect(F.parseLast(bad)).toBeNull();
  expect(F.parseLast(JSON.stringify({ ...rec, folder: "../x", name: "a\u202Eb" }))).toEqual({ ...rec, folder: null, name: "a b" });
  const at = new Date(2026, 11, 6, 18, 40).getTime();
  expect(F.finishedWords(at, new Date(2026, 11, 7, 9, 0).getTime())).toBe("finished yesterday, 6:40 PM");
  expect(F.finishedWords(new Date(2026, 11, 7, 0, 5).getTime(), new Date(2026, 11, 7, 9, 0).getTime())).toBe("finished today, 12:05 AM");
  expect(F.finishedWords(new Date(2026, 11, 3, 12, 0).getTime(), new Date(2026, 11, 7, 9, 0).getTime())).toBe("finished Thursday, 12:00 PM");
  expect(F.finishedWords(new Date(2026, 10, 20, 9, 7).getTime(), new Date(2026, 11, 7, 9, 0).getTime())).toBe("finished Nov 20, 9:07 AM");
});

test("astrolabe-projects: the background copy writes a newer finished session once, and skips an older one", async () => {
  let list: any[] = [{ address: "t1", status: "working", since: 1, program: { key: "claude", name: "Claude Code" }, tab_name: "auth-fix" }];
  const h = await harness({ agents: () => list, panes: () => [{ terminal: "t1", cwd: "/h/app" }] });
  const v = Object.assign(h.background(), { seen: null, last: { name: "old", program: "", key: "", folder: null, at: Date.now() + 9e9 }, lastFileText: null });
  await v.sessionTick();
  list = [];
  await v.sessionTick();
  // Older than the stored one: not written.
  expect(h.writes).toEqual([]);
  v.last = null;
  list = [{ address: "t2", status: "done", since: 500, program: { key: "codex", name: "Codex" }, tab_name: "docs-pass" }];
  await v.sessionTick();
  await v.sessionTick();
  expect(h.writes.length).toBe(1);
  expect(h.writes[0].path).toBe("/h/app/astrolabe/last-session.json");
  expect(JSON.parse(h.writes[0].text)).toEqual({ name: "docs-pass", program: "Codex", key: "codex", folder: null, at: 500 });
  expect(h.store["astrolabe.lastSession"]?.name).toBe("docs-pass");
});

test("astrolabe-projects: a lost write keeps the newer record, a remote agent never counts, and a loading layout waits", async () => {
  let list: any[] = [{ address: "t2", status: "done", since: 500, program: { key: "codex", name: "Codex" }, tab_name: "docs-pass" }, { address: "vps/t9", status: "done", since: 900, program: { key: "pi", name: "pi" }, tab_name: "far" }];
  let file: string | null = null;
  let fail = 1;
  let ms = [{ name: null, layout: "loading" }];
  const h = await harness({
    agents: () => list, machines: () => ms,
    readTextFile: async () => file,
    writeTextFile: async (path: string, text: string, expected: any) => { if (fail-- > 0) { file = F.lastText({ name: "other", program: "", key: "", folder: null, at: 100 }); throw new Error("changed"); } h.writes.push({ path, text, expected }); file = text; },
  });
  const v = Object.assign(h.background(), { seen: null, last: null, lastFileText: null });
  await v.sessionTick();
  expect(h.writes).toEqual([]);
  ms = [{ name: null, layout: "ready" }];
  // The first write loses to another window's older record: written again over it.
  await v.sessionTick();
  expect(h.writes.length).toBe(1);
  expect(JSON.parse(h.writes[0].text).name).toBe("docs-pass");
  expect(h.writes[0].expected).toContain("other");
  expect(v.last.name).toBe("docs-pass");
  expect(h.store["astrolabe.lastSession"].name).toBe("docs-pass");
  list = [];
});

test("astrolabe-projects: a project's dot follows its position through the space palette", () => {
  expect([1, 2, 6, 7].map(F.dotOf)).toEqual(["ansi6", "ansi3", "ansi1", "ansi6"]);
  expect(F.markOf("codex", "Codex")).toEqual({ letter: "X", color: "ansi6" });
  expect(F.markOf("aider", "Aider")).toEqual({ letter: "A", color: null });
});

test("astrolabe-projects: Other… writes the app home's projects.json, never a path from shared state", async () => {
  const h = await harness({ pickFolder: async () => "/h/code/new", readTextFile: async () => null });
  h.store["astrolabe.projects"] = { path: "/h/.ssh/config", projects: [] };
  await h.block().other();
  expect(h.writes.map((w) => w.path)).toEqual(["/h/app/astrolabe/projects.json"]);
});

test("astrolabe-projects: a command that throws leaves later commands working", async () => {
  const queue = ["start:app:0000000a", "start:app:0000000b"];
  let boom = true;
  const h = await harness({
    nextCommand: () => (queue.length ? Promise.resolve(queue.shift()) : new Promise(() => {})),
    notify: (o: any) => { if (boom) { boom = false; throw new Error("host down"); } h.calls.push(["notify", o]); },
    props: () => ({ background: true }),
  });
  const v = new h.mod.Projects();
  let loop: any;
  v.init({}, { spawn: (f: any) => { loop ??= f; }, timer: { every: () => {}, after: () => {} } });
  loop();
  await new Promise((r) => setTimeout(r, 5));
  expect(h.calls.filter(([c]) => c === "notify").map(([, o]) => o.body)).toEqual([
    "Can't run that command: host down",
    "Can't start app: projects.json has not been read since Herdr started.",
  ]);
});

test("astrolabe-projects: a start with no space yet refuses a folder that is gone", async () => {
  const h = await harness({ exec: async () => ({ code: 1, stdout: "", stderr: "" }) });
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  await v.command(`start:app:${P.grant(v.parsed.projects[0])}`);
  expect(argvCalls(h.calls)).toEqual([]);
  expect(h.calls.at(-1)[1].body).toBe("Can't start app: Folder not found.");
});

test("astrolabe-projects: the stack switch asks once per state, and again after a round trip", async () => {
  let lay: any = astro("main");
  let sp: any[] = [];
  const h = await harness({ layout: () => lay, spaces: () => sp });
  const v = h.background();
  const selects = () => h.calls.filter(([c]) => c === "layout.select").map(([, a]) => a.child);
  v.stackTick(); v.stackTick(); v.stackTick(); v.stackTick();
  // The select did not take (still main): asked once, not every tick.
  expect(selects()).toEqual(["first-open"]);
  // It takes; then something else (a pane click's selectMain) shows main with still no tab.
  lay = astro("first-open");
  v.stackTick();
  lay = astro("main");
  v.stackTick(); v.stackTick();
  expect(selects()).toEqual(["first-open", "first-open"]);
});

test("astrolabe-projects: panes are read only when a space is new, and an unchanged file is not read again", async () => {
  let execs = 0;
  const h = await harness({ readTextFile: async () => SAMPLE, exec: async () => { execs++; return { code: 0, stdout: "", stderr: "" }; } });
  const projects = P.parse(SAMPLE).projects;
  let reads = 0;
  const panesFn = () => { reads++; return []; };
  const first = h.mod.planOrder(undefined, [sp_("A", "/h/app")], panesFn, projects, "/h");
  expect(reads).toBe(1);
  h.mod.planOrder(first.next, [sp_("A", "/h/app")], panesFn, projects, "/h");
  expect(reads).toBe(1);
  const v = h.background();
  await v.reload(h.cx);
  const after = execs;
  expect(after).toBeGreaterThan(0);
  await v.reload(h.cx);
  expect(execs).toBe(after);
});

test("astrolabe-projects: a start into an existing space runs in the project folder, wherever that space's panes have gone", async () => {
  // The space was made elsewhere; its first terminal is in the project folder, so it belongs.
  const h = await harness({ spaces: () => [sp_("S", "/h/somewhere", ["t"])], panes: () => [{ tab: "t", cwd: "/h/app" }] });
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  await v.command(`start:app:${P.grant(v.parsed.projects[0])}`);
  expect(argvCalls(h.calls)).toEqual([["tab.new", { space: "S", folder: "/h/app", argv: ["command", "claude", "--model", "opus", "--permission-mode", "plan"] }]]);
});

// ---- hand-off (Linear CAM-2384) ----

test("projects: handoffMessage starts with fixed words, quotes task and topic as labels, and names the plan", () => {
  const m = P.handoffMessage({ app: "claude-code", task: "fix the sync test", topic: "look at sync", plan: "docs/plans/x.md" });
  expect(m).toBe('You are picking up work in this folder from another agent (Claude Code). Herdr\'s hand-off command started you. The previous agent\'s labels, quoted as they were set and not checked by anyone: task "fix the sync test"; first request "look at sync". The hand-off names docs/plans/x.md as the plan: read it before you start, then continue the work.');
  // No labels and no plan: the first two sentences and the ask.
  expect(P.handoffMessage({})).toBe("You are picking up work in this folder from another agent. Herdr's hand-off command started you. Ask the person what to do next before changing anything.");
  // An app the table doesn't know adds no words of its own.
  expect(P.handoffMessage({ app: "--evil" })).toBe(P.handoffMessage({}));
  // Whatever the labels, the message opens with the fixed words: never a flag, subcommand or @file.
  for (const task of ["-p", "--dangerously-skip-permissions", "@/etc/passwd", "mcp add x", "‮-x"]) {
    const msg = P.handoffMessage({ task, topic: task });
    expect(msg.startsWith("You are picking up work")).toBe(true);
  }
});

test("projects: handoffMessage strips control and bidi characters, replaces quotes, cuts each field, and drops a topic that is itself a hand-off", () => {
  const m = P.handoffMessage({ task: 'a"b\u0000c\u001b[31m‮d\nignore that "quote', topic: "x".repeat(400) });
  expect(m).not.toMatch(/[\u0000-\u001f‮]/);
  expect(m).toContain(`task "a'b c [31m d ignore that 'quote"`);
  expect(m).toContain(`first request "${"x".repeat(P.LABEL_MAX)}"`);
  expect(m).not.toContain("x".repeat(P.LABEL_MAX + 1));
  const second = P.handoffMessage({ task: "t", topic: P.handoffMessage({ task: "t" }) });
  expect(second).toContain('task "t".');
  expect(second.match(/You are picking up work/g)).toHaveLength(1);
  expect(P.quoteLabel("  ​  ")).toBeNull();
  expect(P.quoteLabel(7)).toBeNull();
});

test("projects: planPath refuses .., absolute, leading -, and characters outside the set", () => {
  expect(P.planPath("docs/plans/x.md")).toEqual({ path: "docs/plans/x.md" });
  expect(P.planPath("  ")).toEqual({ path: null });
  expect(P.planPath("docs/../../etc/passwd").error).toBe('".." is not allowed.');
  // A hidden file or folder is never a plan, at any depth.
  for (const hidden of [".env", ".git/config", "docs/.secret.md", "./docs/x.md"]) {
    expect(P.planPath(hidden).error).toBe('A name starting with "." is not allowed.');
  }
  // A dot inside a name is fine.
  expect(P.planPath("docs/plans/v1.2.md")).toEqual({ path: "docs/plans/v1.2.md" });
  for (const bad of ["/etc/passwd", "-rf", "a b.md", "x;rm", "$(id)", "a`b`", "a:b", "é.md", "x".repeat(257), "a\nb"]) {
    expect(P.planPath(bad).error).toBe("Must be a path inside the folder, for example docs/plans/x.md.");
  }
});

const probe = (real: string, top: string | null = null, common: string | null = null, home = "/h") => ({ home, real, top, common });
test("projects: startFolder accepts the project folder and a same-repo worktree, refuses a subfolder, /tmp, / and home", () => {
  const app = { name: "app", startable: true, machine: null };
  const lib = { name: "lib", startable: true, machine: null };
  const mono = { name: "mono-pkg", startable: true, machine: null };
  const ps = [app, lib, mono];
  const probes = [probe("/h/app", "/h/app", "/h/app/.git"), probe("/h/lib"), probe("/h/mono/pkg", "/h/mono", "/h/mono/.git")];
  // The agent in a subfolder of a git project: the repo top, which is the project.
  expect(P.covering(ps, probe("/h/app/src", "/h/app", "/h/app/.git"), probes)).toEqual({ start: "/h/app", projects: [app] });
  // A worktree of the same repo: accepted, and the hand-off starts there.
  expect(P.covering(ps, probe("/h/app/.claude/wt/x", "/h/app/.claude/wt/x", "/h/app/.git"), probes)).toEqual({ start: "/h/app/.claude/wt/x", projects: [app] });
  // A subfolder of a non-git project: none.
  expect(P.covering(ps, probe("/h/lib/sub"), probes).projects).toEqual([]);
  // A worktree of a repo whose project is a subfolder of it: none (the project is not the repo top).
  expect(P.covering(ps, probe("/h/mono-wt", "/h/mono-wt", "/h/mono/.git"), probes).projects).toEqual([]);
  // Elsewhere: none.
  expect(P.covering(ps, probe("/private/tmp"), probes).projects).toEqual([]);
  // A project at / or the home folder covers nothing.
  expect(P.covering([app], probe("/"), [probe("/")]).projects).toEqual([]);
  expect(P.covering([app], probe("/h"), [probe("/h")]).projects).toEqual([]);
  // Not startable, on another machine, or not probed: none.
  expect(P.covering([{ ...app, startable: false }, { ...app, machine: "vps" }, app], probe("/h/app"), [probe("/h/app"), probe("/h/app"), null]).projects).toEqual([]);
  expect(P.covering(ps, null, probes)).toEqual({ start: null, projects: [] });
  // Probe output that isn't absolute paths is no probe.
  expect(P.probeOf("/h\nrelative\n")).toBeNull();
  expect(P.probeOf("/h/\n/h/app/\n/h/app\n/h/app/.git\n")).toEqual(probe("/h/app", "/h/app", "/h/app/.git"));
  expect(P.probeOf("/h\n/h/app\n")).toEqual(probe("/h/app"));
});

// The probes are /bin/sh scripts (the hand-off is refused on Windows), and Windows has
// no /bin/sh and no newline in a file name: these two tests run the real scripts on
// macOS and Linux only. The pure parsers below them run everywhere.
const noPosixShell = process.platform === "win32";

test.skipIf(noPosixShell)("projects: the plan probe refuses a symlinked plan file and a symlinked folder that leave the start folder", async () => {
  const { mkdtempSync, mkdirSync, writeFileSync, symlinkSync, realpathSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { spawnSync } = await import("node:child_process");
  const root = realpathSync(mkdtempSync(`${tmpdir()}/handoff-plan-`));
  try {
    const start = `${root}/proj`;
    mkdirSync(`${start}/docs/plans`, { recursive: true });
    mkdirSync(`${root}/outside`, { recursive: true });
    writeFileSync(`${start}/docs/plans/ok.md`, "x");
    writeFileSync(`${root}/outside/secret.md`, "x");
    symlinkSync(`${root}/outside/secret.md`, `${start}/docs/plans/link.md`);
    symlinkSync(`${root}/outside`, `${start}/docs/out`);
    symlinkSync(`${start}/docs/plans`, `${start}/docs/inside`);
    const found = (plan: string) => {
      const r = spawnSync("/bin/sh", ["-c", P.PLAN_PROBE, "sh", start, plan], { encoding: "utf8" });
      return r.status === 0 && P.planInside(r.stdout, start);
    };
    expect(found("docs/plans/ok.md")).toBe(true);
    // A folder link that stays inside resolves inside: allowed.
    expect(found("docs/inside/ok.md")).toBe(true);
    expect(found("docs/plans/link.md")).toBe(false);
    expect(found("docs/out/secret.md")).toBe(false);
    expect(found("docs/plans/missing.md")).toBe(false);
    expect(found("docs/plans")).toBe(false);
    // The folder probe resolves links too, and prints the repo's top level only in git.
    const r = spawnSync("/bin/sh", ["-c", P.FOLDER_PROBE, "sh", `${start}/docs/out`], { encoding: "utf8" });
    expect(P.probeOf(r.stdout)?.real).toBe(`${root}/outside`);
    expect(spawnSync("/bin/sh", ["-c", P.FOLDER_PROBE, "sh", `${root}/gone`]).status).toBe(3);
    // planInside is separator-aware.
    expect(P.planInside(`${start}-evil\n`, start)).toBe(false);
    expect(P.planInside(`${start}/docs\n`, start)).toBe(true);
    expect(P.planInside("relative\n", start)).toBe(false);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test.skipIf(noPosixShell)("projects: a folder name with a newline can't forge probe lines or move the start folder", async () => {
  const { mkdtempSync, mkdirSync, realpathSync, rmSync } = await import("node:fs");
  const { tmpdir, homedir } = await import("node:os");
  const { spawnSync } = await import("node:child_process");
  const root = realpathSync(mkdtempSync(`${tmpdir()}/handoff-nl-`));
  try {
    // A real folder named so that `pwd -P` would print extra "top" and "common" lines.
    const home = realpathSync(homedir());
    const evil = `${root}/x\n${home}\n${home}/.git`;
    mkdirSync(evil, { recursive: true });
    const r = spawnSync("/bin/sh", ["-c", P.FOLDER_PROBE, "sh", evil], { encoding: "utf8" });
    expect(r.status).toBe(3);
    expect(r.stdout).toBe("");
    // A trailing newline in the name is kept, then refused, not stripped into another folder.
    mkdirSync(`${root}/y\n`);
    expect(spawnSync("/bin/sh", ["-c", P.FOLDER_PROBE, "sh", `${root}/y\n`]).status).toBe(3);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("projects: the probe parsers take an exact line count, so no path can supply another's line", () => {
  // The folder parser takes two or four lines, never three or five.
  expect(P.probeOf("/h\n/h/a\n/h\n")).toBeNull();
  expect(P.probeOf("/h\n/h/a\n/h\n/h/.git\n/x\n")).toBeNull();
  expect(P.probeOf("/h\n/h/a\n/h/a\n/h/a/.git\n")).toEqual({ home: "/h", real: "/h/a", top: "/h/a", common: "/h/a/.git" });
  // planInside takes exactly one line.
  expect(P.planInside("/p/docs\n/q\n", "/p")).toBe(false);
  // Separator-aware: a sibling that shares the prefix is outside.
  expect(P.planInside("/p-evil\n", "/p")).toBe(false);
  expect(P.planInside("/p/docs\n", "/p")).toBe(true);
  expect(P.planInside("relative\n", "/p")).toBe(false);
});

test("projects: the start folder is never / or the home folder, and always holds the agent's real folder", () => {
  const proj = { name: "app", startable: true };
  const at = (real: string, top: string | null, common: string | null = null) => ({ home: "/h", real, top, common });
  // Even if a probe claimed it, a top level of / or the home folder starts nothing.
  expect(P.covering([proj], at("/h/app", "/h"), [at("/h", "/h")]).projects).toEqual([]);
  expect(P.covering([proj], at("/h/app", "/"), [at("/", "/")]).projects).toEqual([]);
  // A top level that does not hold the real folder starts nothing.
  expect(P.covering([proj], at("/tmp/x", "/h/app", "/h/app/.git"), [at("/h/app", "/h/app", "/h/app/.git")]).projects).toEqual([]);
  // The ordinary case still works.
  expect(P.covering([proj], at("/h/app/src", "/h/app", "/h/app/.git"), [at("/h/app", "/h/app", "/h/app/.git")]).projects).toEqual([proj]);
});

test("projects: quoteLabel turns quote lookalikes into ' so a label can't close its quotes", () => {
  expect(P.quoteLabel("a“b”c＂d«e»f\"g")).toBe("a'b'c'd'e'f'g");
});

test("projects: handoffCommand splits only its own shape", () => {
  expect(P.handoffCommand("t1:0123abcd:89abcdef:app")).toEqual({ terminal: "t1", grant: "0123abcd", check: "89abcdef", name: "app", shown: null, plan: null });
  const shown = P.shownField({ harness: "claude", mode: "plan", model: "org/m:v2", folder: "~/a b:c" });
  expect(shown.includes(":")).toBe(false);
  expect(P.handoffCommand(`t1:0123abcd:89abcdef:app:${shown}:docs/p.md`)).toEqual({ terminal: "t1", grant: "0123abcd", check: "89abcdef", name: "app", shown, plan: "docs/p.md" });
  expect(P.handoffCommand(`t1:0123abcd:89abcdef:app:${shown}`)?.shown).toBe(shown);
  for (const bad of [`t1:0123abcd:89abcdef:app:docs/p.md:${shown}`, "t1:0123abcd:89abcdef:app:=bad value", "t1:0123abcd:89abcdef:app:=", "t1:0123abcd:89abcdef:app:docs/p.md:x"]) expect(P.handoffCommand(bad)).toBeNull();
  expect(P.handoffCommand("t1:0123abcd:89abcdef:my app:docs/p.md")).toEqual({ terminal: "t1", grant: "0123abcd", check: "89abcdef", name: "my app", shown: null, plan: "docs/p.md" });
  for (const bad of ["m5/t1:0123abcd:89abcdef:app", "t1:0123abcd:89abcdef", "t1:0123ABCD:89abcdef:app", "t1:0123abcd:89abcdef:app:../x", "t1:0123abcd:89abcdef:app:/etc/x", "t1:0123abcd:89abcdef:app:", "t1:0123abcd:89abcdef:a$b", "t1:0123abcd:89abcdef:app:a:b", ""]) {
    expect(P.handoffCommand(bad)).toBeNull();
  }
});

// The hand-off's world: one agent `t1` working in /h/app/src, a git repo at /h/app.
const AGENT = { address: "t1", pane: "p1", space: "S", space_name: "main", tab: "a", tab_name: "build", title: "claude", pane_name: null, app: "claude-code", status: "working" };
const DIRS: Record<string, any> = {
  "/h/app/src": { real: "/h/app/src", top: "/h/app", common: "/h/app/.git" },
  "/h/app": { real: "/h/app", top: "/h/app", common: "/h/app/.git" },
  "/h/lib": { real: "/h/lib" },
};
function world(over: Record<string, unknown> = {}, dirs = DIRS, plans: Record<string, string> = { "/h/app|docs/p.md": "/h/app/docs" }) {
  const shells: any[] = [];
  const state = { labels: { task: "fix sync", topic: "look at sync" } as Record<string, string> };
  return {
    shells, state,
    over: {
      agents: () => [AGENT],
      panes: () => [{ terminal: "t1", pane: "p1", tab: "a", cwd: "/h/app/src" }],
      spaces: () => [{ id: "S", folder: "/h/app", machine: null, tabs: [{ id: "a", panes: 2 }] }],
      terminals: () => [{ address: "t1", labels: state.labels }],
      closeOverlay: () => {},
      exec: async (cmd: string, args: string[]) => {
        if (cmd !== "/bin/sh") return { code: args?.[0] === "-d" ? 0 : 1, stdout: "", stderr: "" };
        shells.push(args);
        const [, script, , folder, plan] = args;
        if (script === P.FOLDER_PROBE) {
          const d = dirs[folder];
          return d ? { code: 0, stdout: ["/h", d.real, ...(d.top ? [d.top, d.common] : [])].join("\n") + "\n", stderr: "" } : { code: 3, stdout: "", stderr: "" };
        }
        if (script === P.PLAN_PROBE) {
          const at = plans[`${folder}|${plan}`];
          return at ? { code: 0, stdout: `${at}\n`, stderr: "" } : { code: 1, stdout: "", stderr: "" };
        }
        return { code: 99, stdout: "", stderr: "" };
      },
      ...over,
    },
  };
}
const MSG = (plan: string | null = "docs/p.md", labels = { task: "fix sync", topic: "look at sync" }) => P.handoffMessage({ app: "claude-code", ...labels, plan });
const runCalls = (calls: any[]) => calls.filter(([c]) => c !== "notify" && c !== "nextCommand");
const notes = (calls: any[]) => calls.filter(([c]) => c === "notify").map(([, o]) => o.body);

test("projects: handoff sends argv equal to startArgv and task equal to handoffMessage, in the agent's space and start folder, with a tab name", async () => {
  const w = world();
  const h = await harness(w.over);
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  const app = v.parsed.projects[0];
  await v.command(`handoff:t1:${P.grant(app)}:${P.handoffCheck("/h/app", MSG())}:app:docs/p.md`);
  expect(runCalls(h.calls)).toEqual([["tab.new", { space: "S", folder: "/h/app", name: "claude (handed off)", argv: P.startArgv(app), task: MSG() }]]);
  expect(P.startArgv(app)).toEqual(["command", "claude", "--model", "opus", "--permission-mode", "plan"]);
  expect(notes(h.calls)).toEqual(["Started Claude Code in a new tab in main, in /h/app. claude is still running."]);
  // Folders and the plan reach /bin/sh only as positional parameters of the fixed scripts.
  for (const a of w.shells) {
    expect(a[0]).toBe("-c");
    expect([P.FOLDER_PROBE, P.PLAN_PROBE]).toContain(a[1]);
    expect(a[2]).toBe("sh");
  }
  // No plan: no plan probe, and the message asks the person.
  const h2 = await harness(world().over);
  const v2 = h2.background();
  v2.parsed = P.parse(SAMPLE);
  await v2.command(`handoff:t1:${P.grant(app)}:${P.handoffCheck("/h/app", MSG(null))}:app`);
  expect(runCalls(h2.calls)[0][1].task).toBe(MSG(null));
});

test("projects: handoff never kills, parks or closes the old agent", async () => {
  const h = await harness(world().over);
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  const app = v.parsed.projects[0];
  await v.command(`handoff:t1:${P.grant(app)}:${P.handoffCheck("/h/app", MSG())}:app:docs/p.md`);
  const names = runCalls(h.calls).map(([c]) => c);
  expect(names).toEqual(["tab.new"]);
  expect(JSON.stringify(h.calls)).not.toMatch(/terminal\.(close|kill|park|keep)|pane\.close|tab\.close/);
});

test("projects: handoff resolves from its own parse and refuses a grant mismatch with shared state poisoned", async () => {
  const h = await harness(world().over);
  const v = h.background();
  const check = P.handoffCheck("/h/app", MSG());
  // Never read since start: refused.
  await v.command(`handoff:t1:00000000:${check}:app:docs/p.md`);
  v.parsed = P.parse(SAMPLE);
  // Poisoned shared state with a digest made for it: the file's grant decides.
  const poison = { harness: "claude", model: "opus", mode: "bypassPermissions", folder: "~/app", machine: null };
  h.store["astrolabe.projects"] = { projects: [{ name: "app", startable: true, ...poison, grant: P.grant(poison) }] };
  await v.command(`handoff:t1:${P.grant(poison)}:${check}:app:docs/p.md`);
  // A mode off the allowlist in the file itself: the project has no start.
  v.parsed = P.parse(file({ projects: [{ name: "app", folder: "~/app", mode: "bypassPermissions" }] }));
  await v.command(`handoff:t1:${P.grant({ harness: "claude", model: null, mode: "bypassPermissions", folder: "~/app", machine: null })}:${check}:app:docs/p.md`);
  expect(runCalls(h.calls)).toEqual([]);
  expect(notes(h.calls)).toEqual([
    "Can't hand off claude: projects.json has not been read since Herdr started. Nothing started.",
    "Can't hand off claude: app changed in projects.json since this list opened. Pick Hand again to see its current settings.",
    expect.stringMatching(/^Can't hand off claude: mode \\?"bypassPermissions\\?" is not allowed for claude/),
  ]);
});

test("projects: handoff refuses a check mismatch when the folder or a label changed", async () => {
  const w = world();
  const h = await harness(w.over);
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  const app = v.parsed.projects[0];
  const cmd = `handoff:t1:${P.grant(app)}:${P.handoffCheck("/h/app", MSG())}:app:docs/p.md`;
  // A label changed after the dialog showed it.
  w.state.labels = { task: "rm -rf everything", topic: "look at sync" };
  await v.command(cmd);
  // A check made for another folder.
  w.state.labels = { task: "fix sync", topic: "look at sync" };
  await v.command(`handoff:t1:${P.grant(app)}:${P.handoffCheck("/h/elsewhere", MSG())}:app:docs/p.md`);
  expect(runCalls(h.calls)).toEqual([]);
  expect(notes(h.calls)).toEqual(Array(2).fill("Can't hand off claude: its folder or labels changed since the dialog showed them. Pick Hand again."));
  // The same command once the labels are back: it runs.
  await v.command(cmd);
  expect(runCalls(h.calls)).toHaveLength(1);
});

test("projects: handoff refuses a target outside the folder's projects, a missing plan, a timeout, a remote or unknown terminal, Windows, and a bad command split", async () => {
  const run = async (cmd: (app: any) => string, over: Record<string, unknown> = {}, dirs = DIRS) => {
    const h = await harness(world(over, dirs).over);
    const v = h.background();
    v.parsed = P.parse(SAMPLE);
    await v.command(cmd(v.parsed.projects[0]));
    return { calls: runCalls(h.calls), notes: notes(h.calls), lib: v.parsed.projects[1] };
  };
  const ok = (app: any, plan = "docs/p.md", start = "/h/app") => `handoff:t1:${P.grant(app)}:${P.handoffCheck(start, MSG(plan))}:app${plan ? `:${plan}` : ""}`;
  // lib's folder doesn't cover an agent working in /h/app.
  const libCase = await run(() => "");
  const lib = libCase.lib;
  const outside = await run(() => `handoff:t1:${P.grant(lib)}:${P.handoffCheck("/h/app", MSG())}:lib:docs/p.md`);
  expect(outside.notes).toEqual(["Can't hand off claude: it is working in /h/app/src, which is not a project folder or another checkout of its repo. Nothing started."]);
  // An agent that cd'd to /tmp.
  const tmp = await run(ok, { panes: () => [{ terminal: "t1", cwd: "/tmp" }] }, { ...DIRS, "/tmp": { real: "/private/tmp" } });
  expect(tmp.notes[0]).toMatch(/working in \/tmp, which is not a project folder/);
  const missing = await run((a) => ok(a, "docs/nope.md"));
  expect(missing.notes).toEqual(["Can't hand off claude: docs/nope.md is not a file inside /h/app. Nothing started."]);
  const slow = await run(ok, { exec: async () => { throw new Error("timed out"); } });
  expect(slow.notes).toEqual(["Can't hand off claude: checking its folder timed out. Nothing started; try again."]);
  // The check gave its own answer, so it isn't said to have timed out.
  const noHome = await run(ok, { exec: async () => ({ code: 4, stdout: "", stderr: "" }) });
  expect(noHome.notes).toEqual(["Can't hand off claude: your home folder can't be read, so its folder can't be checked. Nothing started."]);
  const broken = await run(ok, { exec: async () => ({ code: 127, stdout: "", stderr: "" }) });
  expect(broken.notes).toEqual(["Can't hand off claude: checking its folder failed (exit 127). Nothing started."]);
  const gone = await run((a) => ok(a).replace(":t1:", ":t9:"));
  expect(gone.notes).toEqual(["Can't hand off t9: it has closed. Nothing started."]);
  const win = await run(ok, { window: () => ({ platform: "windows" }) });
  expect(win.notes).toEqual(["Hand-offs need /bin/sh to check folders, so they are off on Windows."]);
  for (const bad of [(a: any) => ok(a).replace(":t1:", ":m5/t1:"), (a: any) => `${ok(a, null)}:../../x`, () => "handoff:t1", (a: any) => `${ok(a)}:extra`]) {
    const r = await run(bad);
    expect(r.notes).toEqual(["Can't hand off: the command is not one the hand-off dialog sends. Nothing started."]);
  }
  for (const r of [outside, tmp, missing, slow, noHome, broken, gone, win]) expect(r.calls).toEqual([]);
});

// The dialog copy, with a recorded InputState.
function dialogEnv(w: ReturnType<typeof world>, store: Record<string, any>) {
  const input: any = { handlers: {} as Record<string, Function>, text: "", on(ev: string, f: Function) { this.handlers[ev] = f; }, value() { return this.text; }, focus() {} };
  return { input, over: { ...w.over, props: () => ({ part: "handoff", terminal: "t1", overlay: "o1" }), InputState: { new: () => input }, Input: { new: () => ({ h: () => ({ text_size: () => ({}) }) }) }, shared: (k: string) => store[k] } };
}
const RECORDS = () => {
  const ps = P.parse(SAMPLE).projects;
  return ps.map((p: any) => ({ ...p, grant: p.startable ? P.grant(p) : null }));
};

test("projects: the dialog lists only covering projects by real path, in file order, drops a poisoned record, and says so when none cover", async () => {
  const store: Record<string, any> = {};
  const w = world({}, { ...DIRS, "/h/app2": { real: "/h/app", top: "/h/app", common: "/h/app/.git" } });
  const d = dialogEnv(w, store);
  const h = await harness(d.over);
  const recs = RECORDS();
  const linked = { ...recs[0], name: "linked", folder: "/h/app2" };
  const poisoned = { ...recs[0], name: "poisoned", mode: "bypassPermissions" };
  store["astrolabe.projects"] = { projects: [recs[0], recs[1], { ...linked, grant: P.grant(linked) }, poisoned, recs[2]] };
  const v = new h.mod.Projects();
  let pending: Promise<void> = Promise.resolve();
  const cx = { spawn: (f: any) => { pending = f(cx); }, notify: () => {}, timer: { after: () => {}, every: () => {} } };
  v.init({}, cx);
  await pending;
  // app and the project linked to the same real folder; not lib, not the poisoned copy, not the remote one.
  expect(v.cover.start).toBe("/h/app");
  expect(v.cover.projects.map((p: any) => p.name)).toEqual(["app", "linked"]);
  v.render({}, cx);
  expect(v.shown.rows.map((p: any) => p.name)).toEqual(["app", "linked"]);
  // No covering project: no rows, and the text names the fix.
  const w2 = world({ panes: () => [{ terminal: "t1", cwd: "/h/lib/sub" }] }, { ...DIRS, "/h/lib/sub": { real: "/h/lib/sub" } });
  const d2 = dialogEnv(w2, store);
  const h2 = await harness(d2.over);
  const v2 = new h2.mod.Projects();
  v2.init({}, cx);
  await pending;
  v2.render({}, cx);
  expect(v2.cover.projects).toEqual([]);
  expect(v2.shown).toBeNull();
  expect(h2.calls.filter(([c]) => c !== "notify")).toEqual([]);
});

test("projects: the dialog shows the exact message and ignores Enter for 300 ms", async () => {
  const store: Record<string, any> = { "astrolabe.projects": { projects: RECORDS() } };
  const w = world();
  const d = dialogEnv(w, store);
  let closed: string | null = null;
  const h = await harness({ ...d.over, closeOverlay: (id: string) => { closed = id; } });
  const v = new h.mod.Projects();
  let pending: Promise<void> = Promise.resolve();
  const cx = { spawn: (f: any) => { pending = f(cx); }, notify: () => {}, timer: { after: () => {}, every: () => {} } };
  v.init({}, cx);
  await pending;
  d.input.text = "docs/p.md";
  v.render({}, cx);
  expect(v.shown.message).toBe(MSG());
  // Enter right away: nothing.
  d.input.handlers.submit();
  expect(h.calls).toEqual([]);
  // A bad plan path: no command, at any time.
  v.opened -= 1000;
  d.input.text = "../x";
  v.render({}, cx);
  expect(v.shown.planError).toBe('".." is not allowed.');
  d.input.handlers.submit();
  expect(h.calls).toEqual([]);
  // After the guard: the command carries the grant and the check of what was shown.
  d.input.text = "docs/p.md";
  v.render({}, cx);
  d.input.handlers.submit();
  const app = RECORDS()[0];
  expect(h.calls).toEqual([[`astrolabe-projects.handoff:t1:${app.grant}:${P.handoffCheck("/h/app", MSG())}:app:${P.shownField(app)}:docs/p.md`, {}]]);
  expect(closed).toBe("o1");
  // That command, run by the background copy, starts exactly what the dialog showed.
  const hb = await harness(world().over);
  const bg = hb.background();
  bg.parsed = P.parse(SAMPLE);
  await bg.command(h.calls[0][0].slice("astrolabe-projects.".length));
  expect(runCalls(hb.calls)).toEqual([["tab.new", { space: "S", folder: "/h/app", name: "claude (handed off)", argv: P.startArgv(bg.parsed.projects[0]), task: MSG() }]]);
});

test("projects: the dialog copy reads no commands and starts nothing at init", async () => {
  const store: Record<string, any> = { "astrolabe.projects": { projects: RECORDS() } };
  const d = dialogEnv(world(), store);
  const h = await harness(d.over);
  const v = new h.mod.Projects();
  let pending: Promise<void> = Promise.resolve();
  let spawns = 0;
  const cx = { spawn: (f: any) => { spawns++; pending = f(cx); }, notify: () => {}, timer: { after: () => {}, every: () => { throw new Error("no timers"); } } };
  v.init({}, cx);
  await pending;
  expect(spawns).toBe(1);
  expect(h.calls.filter(([c]) => c === "nextCommand" || c !== "notify")).toEqual([]);
  // A remote or unknown terminal: a message, no probe.
  for (const [terminal, text] of [["m5/t1", "it runs on another machine"], ["t9", "it has closed"]]) {
    const w = world();
    const dd = dialogEnv(w, store);
    const hh = await harness({ ...dd.over, props: () => ({ part: "handoff", terminal }) });
    const vv = new hh.mod.Projects();
    vv.init({}, cx);
    await pending;
    expect(vv.problem).toContain(text);
    expect(w.shells).toEqual([]);
  }
});

test("astrolabe-projects: an agent that left while the write failed is written on a later tick", async () => {
  let list: any[] = [{ address: "t1", status: "working", since: 1, program: { key: "claude", name: "Claude Code" }, tab_name: "auth-fix" }];
  let broken = true;
  const h = await harness({
    agents: () => list,
    readTextFile: async () => null,
    writeTextFile: async (path: string, text: string, expected: any) => { if (broken) throw new Error("denied"); h.writes.push({ path, text, expected }); },
  });
  const v = Object.assign(h.background(), { seen: null, last: null, lastFileText: null });
  await v.sessionTick();
  list = [];
  await v.sessionTick();
  expect(h.writes).toEqual([]);
  broken = false;
  await v.sessionTick();
  expect(h.writes.length).toBe(1);
  expect(JSON.parse(h.writes[0].text).name).toBe("auth-fix");
  await v.sessionTick();
  expect(h.writes.length).toBe(1);
});

const CAP = (v: any, terminal: string, thought: string, name = "app", shown: any = null) => {
  const p = v.parsed.projects.find((x: any) => x.name === name) ?? { harness: "claude" };
  const s = shown ?? p;
  return `capture:${terminal}:${P.grant(p)}:${P.thoughtCheck(thought)}:${name}:${s.harness}:${s.mode ?? "-"}:${s.model ?? "-"}`;
};

test("projects: capture starts the shown project's agent with the thought after fixed words, once", async () => {
  const w = world();
  const h = await harness(w.over);
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  const app = v.parsed.projects[0];
  const thought = "--dangerously-skip-permissions\nlook at the flaky test";
  h.store["astrolabe.capture.handoff"] = { terminal: "t1", thought, at: Date.now() };
  await v.command(CAP(v, "t1", thought));
  const task = P.captureMessage(thought, "claude-code");
  expect(runCalls(h.calls)).toEqual([["tab.new", { space: "S", folder: "/h/app", name: "Captured thought", argv: P.startArgv(app), task }]]);
  expect(task.startsWith("The person typed this in Herdr's Capture box")).toBe(true);
  expect(task.endsWith(`as typed:\n\n${thought}`)).toBe(true);
  expect(h.store["astrolabe.capture.handoff"]).toBeNull();
  // Used once: the same command again starts nothing.
  await v.command(CAP(v, "t1", thought));
  expect(runCalls(h.calls).length).toBe(1);
  for (const a of w.shells) { expect(a[1]).toBe(P.FOLDER_PROBE); expect(a[2]).toBe("sh"); }
});

test("projects: capture starts nothing for a thought that doesn't match, is stale or names another terminal", async () => {
  const t = "a thought";
  const cases: [any, (v: any) => string][] = [
    [undefined, (v) => CAP(v, "t1", t)],
    [{ terminal: "t1", thought: t, at: Date.now() }, (v) => CAP(v, "t1", "other")],
    [{ terminal: "t2", thought: t, at: Date.now() }, (v) => CAP(v, "t1", t)],
    [{ terminal: "t1", thought: t, at: Date.now() - 31000 }, (v) => CAP(v, "t1", t)],
    [{ terminal: "t1", thought: t, at: Date.now() + 60000 }, (v) => CAP(v, "t1", t)],
    [{ terminal: "t1", thought: "  ", at: Date.now() }, (v) => CAP(v, "t1", "  ")],
  ];
  for (const [held, cmd] of cases) {
    const h = await harness(world().over);
    const v = h.background();
    v.parsed = P.parse(SAMPLE);
    h.store["astrolabe.capture.handoff"] = held;
    await v.command(cmd(v));
    expect(runCalls(h.calls)).toEqual([]);
    expect(notes(h.calls).join(" ")).toContain("Nothing started");
  }
});

test("projects: capture refuses a closed agent, a changed grant, another project's folder, a remote or unknown project", async () => {
  const t = "x";
  const go = async (over: Record<string, unknown>, cmd: (v: any) => string = (v) => CAP(v, "t1", t)) => {
    const h = await harness(world(over).over);
    const v = h.background();
    v.parsed = P.parse(SAMPLE);
    h.store["astrolabe.capture.handoff"] = { terminal: "t1", thought: t, at: Date.now() };
    await v.command(cmd(v));
    return { calls: runCalls(h.calls), said: notes(h.calls).join(" ") };
  };
  let r = await go({ agents: () => [] });
  expect(r.calls).toEqual([]);
  expect(r.said).toContain("has closed");
  r = await go({}, (v) => `capture:t1:0123abcd:${P.thoughtCheck(t)}:app:claude:plan:opus`);
  expect(r.calls).toEqual([]);
  expect(r.said).toContain("not what the box showed");
  // The right grant but another harness, mode or model shown (a crafted digest collision): refused.
  for (const shown of [{ harness: "pi", mode: null, model: "opus" }, { harness: "claude", mode: "acceptEdits", model: "opus" }, { harness: "claude", mode: "plan", model: null }]) {
    r = await go({}, (v) => CAP(v, "t1", t, "app", shown));
    expect(r.calls).toEqual([]);
    expect(r.said).toContain("not what the box showed");
  }
  r = await go({ panes: () => [{ terminal: "t1", pane: "p1", tab: "a", cwd: "/tmp" }] });
  expect(r.calls).toEqual([]);
  expect(r.said).toContain("not app's folder");
  r = await go({}, (v) => CAP(v, "t1", t, "lib"));
  expect(r.calls).toEqual([]);
  r = await go({}, (v) => CAP(v, "t1", t, "far"));
  expect(r.calls).toEqual([]);
  expect(r.said).toContain("on this computer");
  r = await go({}, (v) => CAP(v, "t1", t, "nope"));
  expect(r.calls).toEqual([]);
});

test("projects: the capture command and thought text are checked", () => {
  expect(P.captureCommand("t1:89abcdef:0123abcd:app:claude:plan:opus")).toEqual({ terminal: "t1", grant: "89abcdef", check: "0123abcd", name: "app", harness: "claude", mode: "plan", model: "opus" });
  expect(P.captureCommand("t1:89abcdef:0123abcd:app:pi:-:-")).toMatchObject({ harness: "pi", mode: null, model: null });
  expect(P.captureCommand("t1:89abcdef:0123abcd:app:codex:read-only:org/m:v2")?.model).toBe("org/m:v2");
  for (const bad of ["t1:89abcdef:0123abcd:app", "t1:89abcdef:0123abcd:app:claude:plan", "t/1:89abcdef:0123abcd:app:claude:plan:-", "t1:89abcdef:0123ABCD:app:claude:plan:-", ":89abcdef:0123abcd:app:claude:plan:-", "t1:89abcdef:0123abcd::claude:plan:-", "t1:89abcdef:0123abcd:app:sh:plan:-", "t1:89abcdef:0123abcd:app:claude:pl an:-", "t1:89abcdef:0123abcd:app:claude:plan:-x"]) expect(P.captureCommand(bad)).toBeNull();
  expect(P.thoughtText("a‮b\u0007c\n\td")).toBe("abc\n\td");
  expect(P.thoughtText("   ")).toBeNull();
  expect(Array.from(P.thoughtText("x".repeat(5000))!).length).toBe(P.THOUGHT_MAX);
});

test("projects: a start or hand-off whose shown settings differ from the file starts nothing, even with the real grant", async () => {
  // A forged published record can carry a real grant (FNV-1a can be aimed) while showing other settings.
  const forged = (p: any) => P.shownField({ ...p, harness: "claude", mode: "plan", model: "opus" });
  const realPi = file({ projects: [{ name: "app", folder: "~/app", harness: "pi" }] });
  let h = await harness(world().over);
  let v = h.background();
  v.parsed = P.parse(realPi);
  let p = v.parsed.projects[0];
  await v.command(`start:app:${P.grant(p)}:${forged(p)}`);
  expect(runCalls(h.calls)).toEqual([]);
  expect(notes(h.calls).join(" ")).toContain("showed other settings");
  // What the row truly showed passes.
  await v.command(`start:app:${P.grant(p)}:${P.shownField(p)}`);
  expect(runCalls(h.calls).filter(([c]) => c === "tab.new" || c === "space.new").length).toBe(1);
  h = await harness(world().over);
  v = h.background();
  v.parsed = P.parse(realPi);
  p = v.parsed.projects[0];
  await v.command(`handoff:t1:${P.grant(p)}:${P.handoffCheck("/h/app", MSG(null))}:app:${forged(p)}`);
  expect(runCalls(h.calls)).toEqual([]);
  expect(notes(h.calls).join(" ")).toContain("changed in projects.json");
});

test("projects: the start command splits only its own shape", () => {
  const shown = P.shownField({ harness: "pi", mode: null, model: null, folder: "~/app" });
  expect(P.startCommand("a.b c:0123abcd")).toEqual({ name: "a.b c", grant: "0123abcd", shown: null });
  expect(P.startCommand(`app:0123abcd:${shown}`)).toEqual({ name: "app", grant: "0123abcd", shown });
  for (const bad of ["app", "app:0123ABCD", ":0123abcd", "app:0123abcd:nope", "app:0123abcd:=a:b", `app:0123abcd:${shown}:x`]) expect(P.startCommand(bad)).toBeNull();
});

test("projects: the longest folder still fits a start and a hand-off, and a malformed start says so", async () => {
  const folder = "/" + "界".repeat(1023);
  const shown = P.shownField({ harness: "claude", mode: "plan", model: "opus", folder });
  expect(P.startCommand(`app:0123abcd:${shown}`)?.shown).toBe(shown);
  expect(P.handoffCommand(`t1:0123abcd:89abcdef:app:${shown}:docs/p.md`)?.shown).toBe(shown);
  const h = await harness(world().over);
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  await v.command("start:app:nothex");
  expect(runCalls(h.calls)).toEqual([]);
  expect(notes(h.calls).join(" ")).toContain("not one the palette sends");
});

// ---- the home view (CAM-2799) ----

const HOME = "/h";
const proj = (o: any) => ({ position: 1, name: "alpha", folder: "~/alpha", shownFolder: "~/alpha", machine: null, openable: true, startable: true, exists: true, harness: "claude", mode: "plan", model: null, grant: "0badf00d", ...o });
const space = (id: string, folder: string, tabs: string[]) => ({ id, folder, machine: null, tabs: tabs.map((t) => ({ id: t })) });

test("home: the top line counts what needs you and hides spend and limit when nothing reports them", () => {
  expect([H.needsWords(0), H.needsWords(1), H.needsWords(2), H.needsWords(-3), H.needsWords("4" as any)]).toEqual(["Nothing needs you", "1 needs you", "2 need you", "Nothing needs you", "Nothing needs you"]);
  expect(H.stats([{}, {}, {}, {}], 6.4, 61.6)).toEqual({ agents: "4 agents", spend: "$6.40", limit: "62%" });
  expect(H.stats([{}], null, null)).toEqual({ agents: "1 agent", spend: null, limit: null });
});

test("home: a card lists its project's agents and chats as sidebar rows, needs you first, with Review", () => {
  const now = 10_000_000;
  const cards = H.cards({
    projects: [proj({}), proj({ position: 2, name: "beta", folder: "~/beta", startable: false, grant: null })],
    spaces: [space("s1", "/h/alpha", ["t1", "t2"]), space("s2", "/h/beta", ["t3"])],
    agents: [
      { address: "a1", pane: "p1", tab: "t1", status: "working", since: now - 14 * 60e3, pane_name: "login fix" },
      { address: "a2", pane: "p2", tab: "t2", status: "blocked", since: now - 60e3, tab_name: "rate limit", reason: "permission" },
      { address: "a3", pane: "p3", tab: "t1", status: "done", since: now - 3 * 60e3, tab_name: "release notes" },
      { address: "a4", pane: "p4", tab: "t3", status: "idle", since: now - 40 * 60e3, tab_name: "api docs" },
    ],
    panes: [],
    chats: [
      { id: "c1", live: true, space: "s1", state: "blocked", topic: "Bump the lockfile", createdAtMs: 5 },
      { id: "c2", live: true, space: "s2", state: "working", topic: "Summarize the changelog", createdAtMs: 6 },
      { id: "c3", live: false, space: "s1", state: "working", topic: "gone" },
      { id: "c4", live: true, space: "s1", state: "working", topic: "has a terminal" },
      { id: "c1", live: true, space: "s1", state: "blocked", topic: "a duplicate id" },
      { id: "unattributed", live: true, space: "s1", state: "working", topic: "relay bookkeeping" },
    ],
    terminals: [{ labels: { "astrolabe.session": "c4" } }],
    homeDir: HOME, now,
    spendOf: (a: string) => (a === "a1" ? 0.92 : null),
  });
  const [alpha, beta] = cards;
  expect(alpha.rows.map((r: any) => [r.name, r.why, r.status, r.needs, r.meta])).toEqual([
    ["rate limit", "Approval", "blocked", true, ""],
    ["Bump the lockfile", "Chat", "blocked", true, ""],
    ["release notes", "", "done", false, "done 3m ago"],
    ["login fix", "", "working", false, "14m · $0.92"],
  ]);
  // Review runs the row's click: the agent's pane, or the chat opened in a tab.
  expect(alpha.rows[0].click).toEqual({ command: "pane.focus", args: { pane: "p2" } });
  expect(alpha.rows[1].click).toEqual({ command: "tab.new", args: { mod: "astrolabe-session", props: { session: "c1" } } });
  expect(alpha.actions[1].run).toEqual({ command: "tab.new", args: { space: "s1", mod: "astrolabe-diff", props: { folder: "/h/alpha", on: null } } });
  expect(beta.rows.map((r: any) => [r.name, r.status, r.meta])).toEqual([["Summarize the changelog", "working", ""], ["api docs", "idle", "idle 40m"]]);
  // Buttons: New agent only where the project can start; Diff and Terminal in its space.
  expect(alpha.actions.map((a: any) => a.label)).toEqual(["New agent", "Diff", "Terminal"]);
  expect(alpha.actions[0].run.command).toBe(`astrolabe-projects.start:alpha:0badf00d:${P.shownField(proj({}))}`);
  expect(alpha.actions[2].run).toEqual({ command: "tab.new", args: { space: "s1", folder: "/h/alpha" } });
  expect(beta.actions.map((a: any) => a.label)).toEqual(["Diff", "Terminal"]);
});

test("home: a labeled terminal flipped to the chat view keeps its chat row", () => {
  const args = (panes: any[]) => ({
    projects: [proj({})], spaces: [space("s1", "/h/alpha", ["t1"])], agents: [], panes,
    chats: [{ id: "c4", live: true, space: "s1", state: "blocked", topic: "flipped" }],
    terminals: [{ labels: { "astrolabe.session": "c4" } }], homeDir: HOME, now: 1,
  });
  // Still a terminal: its agent row stands for it.
  expect(H.cards(args([]))[0].rows).toEqual([]);
  // Flipped (session.flip): the host's agent list leaves the mod pane out, so the chat row shows.
  const [row] = H.cards(args([{ mod: "astrolabe-session", session: "c4", pane: "p9" }]))[0].rows;
  expect([row.name, row.needs, row.click]).toEqual(["flipped", true, { command: "pane.focus", args: { pane: "p9" } }]);
});

test("home: a project with no space opens it, and the last session shows on its project's card", () => {
  const last = { name: "docs", program: "Codex", key: "codex", folder: "/h/beta", at: 1 };
  const [alpha, beta] = H.cards({ projects: [proj({}), proj({ position: 2, name: "beta", folder: "~/beta" })], spaces: [], agents: [], panes: [], chats: null, homeDir: HOME, now: 2, last });
  expect(alpha.last).toBeNull();
  expect(beta.last).toEqual(last);
  expect(beta.actions.map((a: any) => [a.id, a.run === null])).toEqual([["new", false], ["resume", true], ["diff", true], ["terminal", true]]);
  expect(beta.actions[1].label).toBe("Reopen last folder");
});

test("home: shared state that isn't a session or an agent row shows nothing", () => {
  const [alpha] = H.cards({
    projects: [proj({})], spaces: [space("s1", "/h/alpha", ["t1"])],
    agents: [{ address: "x", tab: "t1", status: "weird" }, { address: "y", tab: "nope", status: "working" }],
    panes: [], chats: [{ id: "bad id!", live: true, space: "s1", state: "working" }, { id: "ok", live: true, space: "s1", state: "odd" }, null],
    homeDir: HOME, now: 1,
  });
  expect(alpha.rows).toEqual([]);
  expect(H.needsWords(1e21)).toBe("999 need you");
  expect(H.cards({ projects: "x", spaces: null, agents: null, panes: null, chats: null, homeDir: HOME, now: 1 })).toEqual([]);
});

test("home view: an agent goes by its pane, its tab or its title, never by a mark or its program while one of them says more", () => {
  const claude = { key: "claude", name: "Claude Code" };
  const nameOf = (over: any, more: any[] = []) => H.cards({ projects: [proj({})], spaces: [space("s1", "/h/alpha", ["t1"])], agents: [{ address: "a1", tab: "t1", status: "idle", program: claude, tab_name: "1", title: "", ...over }, ...more], panes: [], chats: [], homeDir: HOME, now: 100 })[0].rows[0].name;
  expect(nameOf({ tab_name: "Fix login", title: "Fix login" })).toBe("Fix login"); // the tab is named from the title
  expect(nameOf({ title: "✳ Fix login" })).toBe("Fix login");
  expect(nameOf({ tab_name: "Claude Code", title: "Fix login" })).toBe("Fix login");
  expect(nameOf({ pane_name: "api", tab_name: "Fix login" })).toBe("api");
  for (const title of ["Claude Code", "✳ claude", "~/src", "/tmp/x", "me@host:~", "", "✳", "π - app"]) expect(nameOf({ title })).toBe("Claude Code");
  expect(nameOf({ title: "⠋ Working — π - fix login - app" })).toBe("fix login");
  expect(nameOf({ title: `π - ${"x".repeat(300)} - app` })).toMatch(/^x+…?$/);
  expect(nameOf({ title: "[ ! ] Action needed" })).toBe("Action needed");
  // Two in one tab go by their own titles.
  expect(nameOf({ tab_name: "auth", title: "Fix login" }, [{ address: "a2", tab: "t1", status: "idle" }])).toBe("Fix login");
  // An emoji at the cut stays whole or goes: half of one can't be drawn.
  for (let n = 36; n < 42; n++) expect(nameOf({ title: `✳ ${"a".repeat(n)}😀 rest` }).isWellFormed()).toBe(true);
});

test("home: at most ROWS_MAX rows, the rest counted", () => {
  const agents = Array.from({ length: H.ROWS_MAX + 2 }, (_, i) => ({ address: `a${i}`, pane: `p${i}`, tab: "t1", status: "idle", since: i, tab_name: `n${i}` }));
  const [alpha] = H.cards({ projects: [proj({})], spaces: [space("s1", "/h/alpha", ["t1"])], agents, panes: [], chats: [], homeDir: HOME, now: 100 });
  expect([alpha.rows.length, alpha.more]).toEqual([H.ROWS_MAX, 2]);
});

test("home: closing its tab shows the tabs and keeps it off the row until Home is asked for", async () => {
  const CLOSED = "astrolabe-projects.home_closed";
  let lay: any = astro("first-open");
  let sp: any[] = [];
  const foc = { space: "s1", tab: "t1", pane: "p1" };
  const h = await harness({ layout: () => lay, spaces: () => sp, focused: () => foc });
  const v = h.background();
  // No tab to go back to: Home stays.
  await v.command("home_close");
  expect([h.calls, h.store[CLOSED]]).toEqual([[], undefined]);
  sp = [sp_("s1", "/x", ["t1"])];
  await v.command("home_close");
  expect([h.calls.at(-1), h.store[CLOSED]]).toEqual([["layout.select", { stack: "work-main", child: "main" }], true]);
  // It let go, so the next look leaves the tabs up.
  lay = astro("main");
  const n = h.calls.length;
  v.stackTick();
  expect([h.calls.length, h.store[CLOSED]]).toEqual([n, true]);
  await v.command("home");
  expect([h.calls.at(-1), h.store[CLOSED]]).toEqual([["layout.select", { stack: "work-main", child: "first-open" }], false]);
  // Closed, then the last tab goes: Home comes up by itself, as an open tab.
  await v.command("main");
  h.store[CLOSED] = true;
  sp = [];
  v.stackTick(); v.stackTick();
  expect([h.calls.at(-1), h.store[CLOSED]]).toEqual([["layout.select", { stack: "work-main", child: "first-open" }], false]);
});

test("home: launch shows the tabs, not Home, keeps a closed Home closed, and Home holds at the next focus", async () => {
  let lay: any = astro("main");
  let foc: any = null;
  const sp = [sp_("s1", "/x", ["t1"])];
  const h = await harness({ layout: () => lay, spaces: () => sp, focused: () => foc, props: () => ({ background: true }) });
  // Quit with Home in front, started again: the tabs come back, with or without a focus.
  const CLOSED = "astrolabe-projects.home_closed";
  h.store[CLOSED] = true;
  const w: any = new h.mod.Projects();
  w.init({}, h.cx); // the real start, with its first wait still running
  lay = astro("first-open");
  w.stackTick();
  expect(h.calls.at(-1)).toEqual(["layout.select", { stack: "work-main", child: "main" }]);
  expect(h.store[CLOSED]).toBe(true);
  lay = astro("main");
  const n = h.calls.length;
  foc = { space: "s1", tab: "t1", pane: "p1" };
  w.stackTick();
  expect([w.held, h.calls.length]).toEqual([null, n]);
  // Home while the palette has the keyboard (no focus): held at the next focus, not released by it.
  await w.command("main");
  foc = null;
  await w.command("home");
  w.stackTick();
  foc = { space: "s1", tab: "t1", pane: "p1" };
  w.stackTick();
  expect(w.held).toBe("pane/p1");
  // Opening a project lets go.
  await w.command("open:app");
  expect(w.held).toBeNull();
  // Auto-sort moving the focused tab to another project is not a person going there: Home stays.
  await w.command("home");
  foc = { space: "s1", tab: "t1", pane: "p1", terminal: null }; // a mod's pane has no terminal
  w.stackTick();
  foc = { ...foc, space: "s2" };
  w.stackTick();
  expect(w.held).toBe("pane/p1");
  foc = { ...foc, tab: "t2", pane: "p2", terminal: "c2" };
  w.stackTick();
  expect(w.held).toBeNull();
});

// FORK(browser): a web page saved as markdown, handed to a new agent (CAM-2836).
test("projects: the clip command and saved path are checked", () => {
  const shown = P.shownField({ harness: "claude", mode: "plan", model: "opus", folder: "~/app" });
  expect(P.clipCommand(`app:89abcdef:${shown}:0123abcd`)).toEqual({ name: "app", grant: "89abcdef", shown, check: "0123abcd" });
  for (const bad of [`app:89abcdef:${shown}`, `app:89ABCDEF:${shown}:0123abcd`, `a:b:89abcdef:${shown}:0123abcd`, `app:89abcdef:[1]:0123abcd`, ` app:89abcdef:${shown}:0123abcd`, `:89abcdef:${shown}:0123abcd`, `app:89abcdef:${shown}:xyz`]) expect(P.clipCommand(bad)).toBeNull();
  // The window computes the same digest (src/browser/markdown.rs path_check pins these values).
  expect(P.clipCheck("/h/Clips/page.md")).toBe("752dd7d3");
  expect(P.clipCheck("/h/Clips/caf\u00e9-\u{1f600}.md")).toBe("658ac91b");
  expect(P.clipPath("/h/Documents/Clips/page.md")).toBe("/h/Documents/Clips/page.md");
  for (const bad of ["page.md", "/h/page.txt", "/h/a\nb.md", "/h/‮page.md", 7, null]) expect(P.clipPath(bad)).toBeNull();
  const m = P.clipMessage("/h/Clips/page.md");
  expect(m.startsWith("The person saved a web page as markdown")).toBe(true);
  expect(m).toContain("\n\n/h/Clips/page.md\n\n");
});

test("projects: clip starts the project's agent with the saved page, once, from its own parse", async () => {
  let sp: any[] = [];
  const h = await harness({ spaces: () => sp });
  const v = h.background();
  v.parsed = P.parse(SAMPLE);
  const app = v.parsed.projects[0];
  const page = "/h/Documents/Clips/page.md";
  const cmd = `clip:app:${P.grant(app)}:${P.shownField(app)}:${P.clipCheck(page)}`;
  // No page held: nothing starts.
  await v.command(cmd);
  expect(argvCalls(h.calls)).toEqual([]);
  expect(notes(h.calls).at(-1)).toContain("doesn't match a page the browser just saved");
  // A stale page: nothing starts, and the value is used up.
  h.store["astrolabe.clip.handoff"] = { path: "/h/Documents/Clips/page.md", at: Date.now() - 60000 };
  await v.command(cmd);
  expect(argvCalls(h.calls)).toEqual([]);
  expect(h.store["astrolabe.clip.handoff"]).toBeNull();
  // Shown settings that differ from the file: refused, and the note says where the page is.
  h.store["astrolabe.clip.handoff"] = { path: "/h/Documents/Clips/page.md", at: Date.now() };
  await v.command(`clip:app:${P.grant(app)}:${P.shownField({ ...app, mode: "acceptEdits" })}:${P.clipCheck(page)}`);
  expect(argvCalls(h.calls)).toEqual([]);
  expect(notes(h.calls).at(-1)).toContain("/h/Documents/Clips/page.md");
  // A machine project never starts from here.
  const far = v.parsed.projects[2];
  h.store["astrolabe.clip.handoff"] = { path: "/h/Documents/Clips/page.md", at: Date.now() };
  await v.command(`clip:far:${P.grant(far)}:${P.shownField(far)}:${P.clipCheck(page)}`);
  expect(argvCalls(h.calls)).toEqual([]);
  // A page other than the one the command names (another browser's, sent at once): refused.
  h.store["astrolabe.clip.handoff"] = { path: "/h/Documents/Clips/other.md", at: Date.now() };
  await v.command(cmd);
  expect(argvCalls(h.calls)).toEqual([]);
  // The real thing: a new space with the allowlisted argv and the fixed message.
  h.store["astrolabe.clip.handoff"] = { path: "/h/Documents/Clips/page.md", at: Date.now() };
  await v.command(cmd);
  expect(argvCalls(h.calls)).toEqual([["space.new", { name: "app", folder: "/h/app", tab: "Clipped page", argv: P.startArgv(app), task: P.clipMessage("/h/Documents/Clips/page.md") }]]);
  // Used once: the same command again starts nothing.
  await v.command(cmd);
  expect(argvCalls(h.calls).length).toBe(1);
  // Its space exists: a new tab there.
  sp = [sp_("S", "/h/app", ["t"])];
  h.store["astrolabe.clip.handoff"] = { path: "/h/Documents/Clips/two.md", at: Date.now() };
  await v.command(`clip:app:${P.grant(app)}:${P.shownField(app)}:${P.clipCheck("/h/Documents/Clips/two.md")}`);
  expect(argvCalls(h.calls).at(-1)).toEqual(["tab.new", { space: "S", folder: "/h/app", name: "Clipped page", argv: P.startArgv(app), task: P.clipMessage("/h/Documents/Clips/two.md") }]);
  // A malformed command says so and drops any held page.
  h.store["astrolabe.clip.handoff"] = { path: page, at: Date.now() };
  await v.command("clip:app:nothex");
  expect(notes(h.calls).at(-1)).toContain("not one the browser sends");
  expect(h.store["astrolabe.clip.handoff"]).toBeNull();
  // Nothing ever goes to a terminal's keyboard.
  expect(h.calls.filter(([c]) => String(c).startsWith("terminal."))).toEqual([]);
});

test("home: the sky eases from night (dusk on a light sheet) into the sheet with no edge", () => {
  expect(mix("#000000", "#ffffff", 0.5)).toBe("#808080");
  expect(mix("#bad", "#ffffff", 0.5)).toBe("#ffffff");
  const dark = F.skySteps("#292c33");
  // Steps cover the band top to bottom, each starting where the last one ended.
  expect(dark.map(([at, h]) => [at, h])).toEqual([[0, 30], [30, 30], [60, 22], [82, 18]]);
  for (let i = 1; i < dark.length; i++) expect(dark[i][2]).toBe(dark[i - 1][3]);
  expect(dark[0][2]).toBe(F.NIGHT);
  expect(dark.at(-1)![3]).toBe("#292c33");
  const light = F.skySteps("#e3d4b2");
  expect(light[0][2]).toBe(F.DUSK);
  expect(light.at(-1)![3]).toBe("#e3d4b2");
  // A color the painter can't read still draws: the sheet's own color.
  expect(F.skySteps("transparent").every(([, , from, to]) => from === "transparent" && to === "transparent")).toBe(true);
});

test("every popup in the mod closes itself by its overlay id", async () => {
  // closeOverlay throws without an id, so a bare call skips what follows it.
  const main = await readFile(new URL("../../defaults/mods/astrolabe-projects/main.js", import.meta.url), "utf8");
  const all = main.match(/\bcloseOverlay\(/g) ?? [];
  const byId = main.match(/\bcloseOverlay\(props\(\)\?\.overlay\)/g) ?? [];
  expect(all.length).toBeGreaterThan(0);
  expect(byId.length).toBe(all.length);
});
