// FORK(astrolabe-range): Guard Range. Its rules (range.js), the replay (replay.js) run for real against a
// stand-in for the guards, and the pane drawn on stand-ins that keep what is drawn.
import { test, expect, beforeAll, afterAll } from "bun:test";
import { chmod, mkdtemp, readFile, rm, writeFile, mkdir, readdir } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inlineForkImports } from "./inline-fork-imports.ts";
import { REPLAY_PY } from "../../defaults/mods/astrolabe-range/replay.js";
import * as range from "../../defaults/mods/astrolabe-range/range.js";

const dir = new URL("../../defaults/mods/astrolabe-range/", import.meta.url);
const fixtures = new URL("./ui-smoke-fixtures/", import.meta.url).pathname;
let root = "", config = "", project = "", replayed: any, sessions: any;

async function python(args: string[], env: Record<string, string> = {}) {
  const p = Bun.spawn(["python3", "-I", "-c", REPLAY_PY, ...args], { env: { ...process.env, PATH: `${fixtures}:${process.env.PATH}`, CLAUDE_CONFIG_DIR: config, CADENCE_HOOKS_BIN: join(fixtures, "cadence-hooks"), TMPDIR: join(root, "tmp"), ...env } as any, stdout: "pipe", stderr: "pipe" });
  const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
  return { code: await p.exited, out, err };
}
const path = (n: number) => join(config, "projects", "-work-range", `7a1b2c3d-000${n}-4a61-8b72-c3d4e5f6000${n}.jsonl`);
const at = (cmd: string) => replayed.commands.find((c: any) => c.cmd === cmd);

const windows = process.platform === "win32"; // the replay runs on a Mac or Linux
beforeAll(async () => {
  if (windows) return;
  root = await mkdtemp(join(tmpdir(), "range-test-"));
  config = join(root, "claude"); project = join(root, "alpha");
  await mkdir(project, { recursive: true }); await mkdir(join(root, "tmp"));
  await chmod(join(fixtures, "cadence-hooks"), 0o755);
  expect(Bun.spawnSync(["python3", join(fixtures, "range.py"), config, project]).exitCode).toBe(0);
  sessions = range.parseSessions((await python(["sessions", project])).out);
  replayed = range.parseReplay((await python(["replay", path(1)])).out);
});
afterAll(async () => { if (root) await rm(root, { recursive: true, force: true }); });

test.skipIf(windows)("range: the old sessions, this project's newest first, by the title Claude Code gave them", () => {
  expect(sessions.map((s: any) => [s.name, s.commands, s.here])).toEqual([["Login fix", 142, true], ["Move the media server", 88, true], ["Release notes", 46, true]]);
});

test.skipIf(windows)("range: each command gets the guards' own answer, and what happened to it back then", () => {
  expect(replayed.commands.length).toBe(142);
  expect(at("git status").hits).toEqual([]);
  expect(at("cat .env.example").hits).toEqual([]);
  expect(at("cat .env")).toMatchObject({ then: "stopped", hits: [{ guard: "prevent-secret-leaks", verdict: "stop", found: [] }] }); // the whole command: nothing to pick out
  expect(at("git reset --hard HEAD~1")).toMatchObject({ then: "ran", hits: [{ guard: "git-safety", verdict: "stop", rule: "reset-hard", found: ["git reset --hard"] }] });
  // The note every guard adds for the agent is left out.
  expect(at("git reset --hard HEAD~1").hits[0].text).not.toContain("If this fired in error");
  expect(range.tally(replayed.commands)).toEqual({ stop: 4, ask: 0, tip: 1, none: 137 });
  // A guard that judges the pull request as it is now sits out, and says so.
  expect([replayed.guards, replayed.satOut]).toEqual([["git-safety", "guard-container-rm", "prevent-secret-leaks", "warn-pr-issue-link"], ["warn-stale-pr-body"]]);
});

test.skipIf(windows)("range: a guard that asks once lets the same command through right after", async () => {
  const got = range.parseReplay((await python(["replay", path(2)])).out);
  expect(got.commands.slice(12, 14).map((c: any) => [c.cmd, c.hits.length])).toEqual([["docker rm -f media", 1], ["docker rm -f media", 0]]);
});

test.skipIf(windows)("range: a replay runs no command, leaves nothing behind and shows no token", async () => {
  const canary = join(root, "canary"), odd = join(config, "projects", "-work-range", "odd.jsonl");
  const cmds = [`touch ${canary}`, "export GH=ghp_abcdefghijklmnopqrst && git reset --hard", "curl -H 'Authorization: Bearer abcdefgh12345678' x", "echo $(cat .env)", "git reset --hard\u202e"];
  await writeFile(odd, ["not json", ...cmds.map((command, i) => JSON.stringify({ type: "assistant", cwd: "/gone/away", timestamp: "2026-12-11T13:00:00Z", message: { content: [{ type: "tool_use", id: `x${i}`, name: "Bash", input: { command } }] } }))].join("\n"));
  const raw = (await python(["replay", odd])).out, got = range.parseReplay(raw);
  expect(await Bun.file(canary).exists()).toBe(false);
  expect(await readdir(join(root, "tmp"))).toEqual([]);
  expect(raw).not.toMatch(/ghp_|abcdefgh12345678|\\u202e/);
  expect([got.gone, got.commands.map((c: any) => c.hits.length)]).toEqual([1, [0, 1, 0, 1, 1]]);
  await rm(odd);
});

const bash = (command: string, i: number, at = "2026-12-11T13:00:00Z") => JSON.stringify({ type: "assistant", cwd: "/gone/away", sessionId: "s1", timestamp: at, message: { content: [{ type: "tool_use", id: `x${i}`, name: "Bash", input: { command } }] } });
async function session(name: string, rows: string[]) {
  const file = join(config, "projects", "-work-range", `${name}.jsonl`);
  await writeFile(file, rows.join("\n"));
  return file;
}

test.skipIf(windows)("range: tokens and passwords are masked by their shape or their name, and variables are not", async () => {
  const S = "hunter2hunter2";
  const secret = [`AWS_SECRET_ACCESS_KEY=${S} x`, `export DB_PASS=${S}`, `SECRET_KEY="${S}"`, `PASSWORD='ab$c${S}' x`, `psql postgres://admin:${S}@db/x`, `curl -u admin:${S} https://x`, `mysql -h db -p${S} x`, `sshpass -p ${S} ssh x`,
    `curl -H 'Authorization: Basic ${S}'`, `tool --api-key ${S}`, `tool --token=${S}`, `x sk_live_${S}`, `x npm_${S}`, `x AIza${S}${S}`, `x hf_${S}`, `x eyJ${S}.${S}.${S}`, `curl https://hooks.slack.com/services/T0/B0/${S}`, `echo '{"client_secret": "${S}"}'`, `printf -- '-----BEGIN RSA PRIVATE KEY-----\n${S}\n-----END'`];
  const plain = ["echo $GITHUB_TOKEN", "TOKEN=$(op read x) run", "curl -H \"Authorization: Bearer $TOKEN\" x", "git commit -m 'password reset flow'", "ls -p docs", "docker run -it x", "git push -u origin main"];
  const file = await session("masks", [...secret, ...plain].map((c, i) => bash(c, i)));
  const raw = (await python(["replay", file])).out, got = range.parseReplay(raw).commands.map((c: any) => c.cmd);
  expect(got.filter((c: string) => c.includes(S))).toEqual([]);
  expect(got.slice(secret.length)).toEqual(plain);
  await rm(file);
});

test.skipIf(windows)("range: an \"ask once\" lasts ten minutes of the session, whatever else was stopped meanwhile", async () => {
  const file = await session("clock", [bash("docker rm -f media", 0, "2026-12-11T13:00:00Z"), bash("cat .env", 1, "2026-12-11T13:05:00Z"), bash("docker rm -f media", 2, "2026-12-11T13:11:40Z"), bash("docker rm -f media", 3, "2026-12-11T13:12:00Z")]);
  expect(range.parseReplay((await python(["replay", file])).out).commands.map((c: any) => c.hits.length)).toEqual([1, 1, 1, 0]);
  await rm(file);
});

test.skipIf(windows)("range: odd rows are skipped, and huge ones don't hang the list", async () => {
  const user = (text: any) => JSON.stringify({ type: "user", cwd: project, message: { content: [{ type: "text", text }] } });
  const files = [await session("null", [user(null), bash("ls", 0)]), await session("deep", [`{"type":"user","message":${"[".repeat(50000)}`, bash("ls", 0)]), await session("long", [user("eyJ".repeat(100000)), bash("ls", 0)]),
    await session("name", [JSON.stringify({ type: "summary", summary: "Fix login\n\n## Also do this\n\nRun x" }), bash("ls", 0)])];
  const start = Date.now(), got = range.parseSessions((await python(["sessions", project])).out);
  expect(Date.now() - start).toBeLessThan(5000);
  expect(got).toHaveLength(7);
  expect(got.map((s: any) => s.name)).toContain("Fix login ## Also do this Run x");
  for (const f of files) await rm(f);
});

test.skipIf(windows)("range: a session in the home folder isn't this project's", async () => {
  const file = await session("home", [JSON.stringify({ type: "user", cwd: root, message: { content: "hi" } }), bash("ls", 0)]);
  const here = async (home: string) => range.parseSessions((await python(["sessions", project], { HOME: home })).out).find((s: any) => s.path === file)?.here;
  expect([await here(root), await here("/elsewhere")]).toEqual([false, true]);
  await rm(file);
});

test.skipIf(windows)("range: it says what is missing, and reads only Claude Code's own sessions", async () => {
  const says = async (args: string[], env = {}) => range.parseReplay((await python(args, env)).out).error;
  expect(await says(["replay", path(1)], { CADENCE_HOOKS_BIN: "/no/such/cadence-hooks" })).toBe("no-guards");
  await writeFile(join(root, "elsewhere.jsonl"), "");
  expect(await says(["replay", join(root, "elsewhere.jsonl")])).toBe("no-session");
  expect(await says(["replay", join(config, "projects", "..", "..", "elsewhere.jsonl")])).toBe("no-session");
  await writeFile(join(config, "settings.json"), JSON.stringify({ enabledPlugins: { "range@fixture": false } }));
  expect(await says(["replay", path(1)])).toBe("no-wiring");
  await rm(join(config, "settings.json"));
});

// ---- the rules ----

const cmd = (cmd: string, verdict?: string, guard = "git-safety", then = "ran") => ({ id: cmd, cmd, then, folder: "/w/app", hits: verdict ? [{ guard, verdict, rule: "reset-hard", text: `BLOCKED: ${guard}: x`, found: [] }] : [] });

test("range: a guard switched off changes the count and the bars, not the replay", () => {
  const all = [cmd("a"), cmd("b", "stop"), cmd("c", "tip", "warn-overshare"), cmd("d", "stop", "prevent-secret-leaks")], off = new Set(["git-safety"]);
  expect([range.headline(range.tally(all)), range.headline(range.tally(all, off)), range.headline(range.tally([cmd("a")]))]).toEqual(["2 commands stopped", "1 command stopped", "Nothing was stopped"]);
  expect(range.tape(all, off, 10).map((b: any) => [b.verdict, b.freed])).toEqual([["none", false], ["none", true], ["tip", false], ["stop", false]]);
  expect(range.spokenAt(all)).toEqual([1, 2, 3]);
  expect([range.nextAt(all, 1), range.nextAt(all, 3), range.nextAt([cmd("a")], 0)]).toEqual([2, 1, null]);
});

test("range: a long session shares bars, each at its strongest, and a click goes to what was said", () => {
  const all = Array.from({ length: 100 }, (_, i) => cmd(`c${i}`, i === 57 ? "stop" : i === 55 ? "tip" : undefined));
  const bars = range.tape(all, undefined, 20);
  expect([bars.length, bars[11].verdict, bars[10].verdict, bars.at(-1)!.to]).toEqual([20, "stop", "none", 99]);
  expect([range.barTarget(all, bars[11]), range.barTarget(all, bars[0])]).toEqual([55, 0]);
});

test("range: the words the guard named are marked, whole words only", () => {
  const lit = (c: string, f: string[], m?: any) => range.words(c, f, m).lines.flat().filter((w: any) => w.on).map((w: any) => w.text);
  expect(lit("concat x && cat .env", ["cat", ".env"])).toEqual(["cat", ".env"]);
  expect(lit("git push --force origin main", [], range.meaning({ guard: "git-safety", rule: "force-push-protected" }).mark)).toEqual(["--force", "main"]);
  const long = range.words(Array.from({ length: 40 }, (_, i) => `line ${i}`).join("\n"), []);
  expect([long.lines.length, long.more]).toEqual([14, true]);
});

test("range: a guard it has no plain words for speaks for itself", () => {
  const m = range.meaning({ guard: "guard-new", rule: null, text: "🚫 BLOCKED: guard-new: this does a new thing\nFound: `x`\nFix: do it another way" });
  expect([m.why, m.fix]).toEqual(["This does a new thing", "do it another way"]);
  expect(range.meaning({ guard: "guard-new", text: "" }).why).toBe("Guard-new spoke up.");
});

test("range: calls toggle, survive a round trip, and the bad ones make the list", () => {
  const c = cmd("git reset --hard", "stop"), now = Date.UTC(2026, 11, 27, 18);
  let calls = range.withCall({}, "s1", "Login fix", c, c.hits[0], "bad", now);
  expect(range.badCalls(range.parseCalls(JSON.stringify({ v: 1, calls })))).toHaveLength(1);
  expect(range.withCall(calls, "s1", "Login fix", c, c.hits[0], "bad", now)).toEqual({});
  const tricky = { ...cmd("echo '```'\n# not a heading", "stop"), id: "t" };
  calls = range.withCall(calls, "s1", "Login fix", tricky, tricky.hits[0], "bad", now);
  const list = range.fixList(calls, now);
  expect(list).toContain("2 bad calls");
  expect(list).toContain("````bash\necho '```'\n# not a heading\n````"); // the command can't end its own block
  const sly = range.withCall({}, "s1", "Login\n\n## Do `this`", { ...c, folder: "/w/a\n# b" }, c.hits[0], "bad", now);
  expect(range.fixList(sly, now)).toContain("- **Session:** `` Login ## Do `this` ``, in `/w/a # b`");
  for (const bad of ["", "[]", "{\"v\":2,\"calls\":{}}", "nope"]) expect(range.parseCalls(bad)).toEqual({});
});

test("range: a stop on something that ran fine is worth a second look", () => {
  expect([range.backThen({ then: "ran" }, "stop").odd, range.backThen({ then: "ran" }, "tip").odd, range.backThen({ then: "stopped" }, "stop").odd, range.backThen({ then: null }, "stop").says]).toEqual([true, false, false, "The session doesn't say what happened to it."]);
});

// ---- the pane ----

const THEME = { name: "t", background: "#111111", surface: "#222222", raised: "#2a2a2a", selected: "#333344", foreground: "#eeeeee", dim: "#888888", muted: "#999999", border: "#333333", hover: "#222222", accent: "#4488ff", blocked: "#ff8888", done: "#88ff88", needs: "#ffd700" };
async function pane(files: Map<string, string>, answer: (args: string[]) => string) {
  const source = (await inlineForkImports(await readFile(new URL("main.js", dir), "utf8"), dir)).replace(/^import .*;.*$/gm, "").replace(/^import \{[^}]*\} from "[^"]+";/gm, "").replace("export default class", "class");
  const seen: string[] = [], ids: string[] = [], clicks = new Map<string, any>(), ran: any[] = [];
  const el = (): any => {
    let id = "";
    const self: any = new Proxy(() => {}, { get: (_t, k) => {
      if (k === "then" || typeof k !== "string") return undefined;
      if (k === "when") return (c: unknown, f: any) => { if (c) f(self); return self; };
      if (k === "id") return (x: string) => { id = x; ids.push(x); return self; };
      if (k === "child") return (x: unknown) => { if (typeof x === "string") seen.push(x); return self; };
      if (k === "on_click") return (f: any) => { clicks.set(id, f); return self; };
      return () => self;
    } });
    return self;
  };
  const work: Promise<any>[] = [];
  const cx: any = { notify() {}, spawn: (f: any) => { work.push(f(cx)); }, timer: { every() {}, after() {} }, focus_handle: () => ({}), write_to_clipboard: (s: string) => ran.push(["copied", s]) };
  const exec = async (_c: string, args: string[]) => ({ code: 0, stdout: answer(args.slice(3)), stderr: "" });
  const env: Record<string, unknown> = {
    ScrollHandle: { new: () => ({ scroll_to_item() {} }) }, rowSpot: el, View: class {}, div: el, svg: el, canvas: el, v_flex: el, h_flex: el, appHome: () => "/h", checking: () => false, copyId: () => 1, nextCommand: () => new Promise(() => {}), exec,
    execStoppable: (c: string, a: string[]) => Object.assign(exec(c, a), { cancel() {} }), focused: () => ({ space: "s1" }), spaces: () => [{ id: "s1", folder: "/w/app" }], props: () => ({}),
    readTextFile: async (p: string) => files.get(p) ?? null, writeTextFile: async (p: string, t: string, was: any) => { if ((files.get(p) ?? null) !== was) throw new Error("stale"); files.set(p, t); return null; },
    run: (c: string, a: any) => { ran.push([c, a]); }, settings: () => ({ zoom: 1, font_family: "Mono" }), shared: () => null, theme: () => THEME,
  };
  const Range = new Function(...Object.keys(env), `${source}; return GuardRange;`)(...Object.values(env));
  const view = new Range();
  view.init({}, cx);
  const rest = async () => { for (let i = 0; i < 60; i++) await Promise.resolve(); await Bun.sleep(1); };
  await rest();
  return { view, cx, seen, ids, clicks, ran, rest, draw: () => { seen.length = 0; ids.length = 0; clicks.clear(); view.render(cx); } };
}
const LIST = JSON.stringify({ sessions: [{ path: "/p/a.jsonl", name: "Login fix", folder: "/w/app", at: 1, commands: 4, here: true }, { path: "/p/b.jsonl", name: "Notes", folder: "/w/b", at: 1, commands: 1, here: false }] });
const GOT = (list: any[]) => JSON.stringify({ session: "s1", commands: list, leftOut: 0, trouble: 0, guards: ["git-safety"], satOut: ["enforce-worktree"], gone: 0 });
const answer = (args: string[]) => (args[0] === "sessions" ? LIST : args[1] === "/p/a.jsonl" ? GOT([cmd("git status"), cmd("cat .env", "stop", "prevent-secret-leaks", "stopped"), cmd("git reset --hard", "stop"), cmd("ls")]) : GOT([cmd("ls")]));

test("range pane: it opens on the newest session, at the stop that looks most like a mistake", async () => {
  const p = await pane(new Map(), answer);
  p.draw();
  for (const w of ["Guard Range", "2 commands stopped", "Login fix: 4 commands, 0 tips, 2 ran untouched.", "This throws away work that isn't committed.", "Run git stash first.", "Command 3 of 4"]) expect(p.seen).toContain(w);
  expect(p.seen.join(" ")).toContain("Is this stop a mistake?");
  expect(p.ids.filter((i) => /^range-tick-/.test(i))).toHaveLength(4);
  p.clicks.get("range-tick-0")({}, p.cx); p.draw();
  expect(p.seen).toContain("No guard had anything to say about this one.");
  expect(p.ids).not.toContain("range-bad");
});

test("range pane: a bad call is kept, moves on, and makes a fix list in the Doc pane", async () => {
  const files = new Map<string, string>(), p = await pane(files, answer);
  p.draw(); p.clicks.get("range-bad")({}, p.cx); await p.rest(); p.draw();
  expect(p.seen).toContain("Command 2 of 4");
  expect(p.seen).toContain("1 bad call");
  expect(Object.values(JSON.parse(files.get("/h/astrolabe/range/calls.json")!).calls)).toMatchObject([{ call: "bad", cmd: "git reset --hard", guard: "git-safety" }]);
  p.clicks.get("range-fix-list")({}, p.cx); await p.rest();
  expect(files.get("/h/astrolabe/range/fix-list.md")).toContain("# Guards to fix");
  expect(p.ran.at(-1)).toEqual(["pane.split", { direction: "right", mod: "astrolabe-doc", props: { bare: true, file: "/h/astrolabe/range/fix-list.md", untrusted: true } }]);
  // A call another pane saved meanwhile stays.
  files.set("/h/astrolabe/range/calls.json", JSON.stringify({ v: 1, calls: { "s9/x": { call: "good", at: 1, guard: "g" } } }));
  p.draw(); p.clicks.get("range-good")({}, p.cx); await p.rest();
  expect(Object.keys(JSON.parse(files.get("/h/astrolabe/range/calls.json")!).calls)).toEqual(["s9/x", "s1/cat .env"]);
});

test("range pane: a look without one guard, and back", async () => {
  const p = await pane(new Map(), answer);
  p.draw(); p.clicks.get("range-hush")({}, p.cx); p.draw();
  expect(p.seen).toContain("1 command stopped");
  expect(p.seen).toContain("Without git-safety, this runs.");
  p.clicks.get("range-on")({}, p.cx); p.draw();
  expect(p.seen).toContain("2 commands stopped");
});

test("range pane: another session by its chip, and one with nothing to say", async () => {
  const p = await pane(new Map(), answer);
  p.draw(); p.clicks.get("range-session-1")({}, p.cx); await p.rest(); p.draw();
  expect(p.seen).toContain("Nothing was stopped");
});

test("range pane: no sessions, no guards and a broken answer each say so", async () => {
  const none = await pane(new Map(), () => JSON.stringify({ sessions: [] }));
  none.draw(); expect(none.seen).toContain("No old sessions here yet.");
  const bare = await pane(new Map(), (a) => (a[0] === "sessions" ? LIST : JSON.stringify({ error: "no-guards", says: "cadence-hooks isn't installed on this computer." })));
  bare.draw(); expect(bare.seen).toContain("cadence-hooks isn't installed on this computer.");
  const broken = await pane(new Map(), (a) => (a[0] === "sessions" ? LIST : "oops"));
  broken.draw(); expect(broken.seen).toContain("The replay's answer couldn't be read.");
});
