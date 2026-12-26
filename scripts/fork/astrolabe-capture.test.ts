// FORK(astrolabe-capture): the Capture box (Linear CAM-2387): what it writes, where, how it hands
// a thought to an agent, and that the pane gets the keyboard back.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import * as C from "../../defaults/mods/astrolabe-capture/capture.js";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const here = (p: string) => new URL(`../../defaults/mods/astrolabe-capture/${p}`, import.meta.url);
const AT = new Date(2026, 11, 7, 14, 5).getTime();

test("capture: the typed thought keeps its lines and loses control and bidi characters", () => {
  expect(C.thoughtOf("  Asks panel should group by repo  ")).toBe("  Asks panel should group by repo");
  expect(C.thoughtOf("one\r\ntwo\u202e\u0007\n\n")).toBe("one\ntwo");
  expect(C.thoughtOf("\x1b[201~ end paste")).toBe("[201~ end paste");
  expect(C.thoughtOf("   \n\t")).toBeNull();
  expect(C.thoughtOf(null)).toBeNull();
  expect(Array.from(C.thoughtOf("x".repeat(9000))!).length).toBe(C.MAX_CHARS);
});

test("capture: Enter's line break comes back out at the cursor only", () => {
  expect(C.withoutEnter("abc\n", 4)).toBe("abc");
  expect(C.withoutEnter("ab\nc", 3)).toBe("abc");
  expect(C.withoutEnter("abc", 3)).toBe("abc");
  expect(C.withoutEnter("a\nbc", 4)).toBe("a\nbc");
});

test("capture: inbox and task entries are one list item, with where it came from and when", () => {
  expect(C.entryOf("inbox", "Group asks by repo", "auth-fix", AT)).toBe("- Group asks by repo (from auth-fix, 2026-12-07 14:05)\n");
  expect(C.entryOf("task", "Ship it", "", AT)).toBe("- [ ] Ship it (2026-12-07 14:05)\n");
  expect(C.entryOf("inbox", "first\nsecond\n\nthird", "", AT)).toBe("- first (2026-12-07 14:05)\n  second\n\n  third\n");
});

test("capture: a vault note gets a safe dated name and front matter", () => {
  const n = C.noteOf("Asks panel: should group by repo / once there are more than ten", "auth-fix", AT);
  expect(n.name).toBe("2026-12-07 1405 Asks panel should group by repo once there are m.md");
  expect(n.name).not.toContain("/");
  expect(n.text).toBe('---\ncaptured: 2026-12-07 14:05\nfrom: "auth-fix"\n---\n\nAsks panel: should group by repo / once there are more than ten\n');
  expect(C.noteOf("///", "", AT).name).toBe("2026-12-07 1405 capture.md");
  expect(C.noteOf("../../etc", "", AT).name).not.toContain("/");
});

test("capture: capture.json picks places per Mac and refuses anything odd", () => {
  const d = C.settingsOf(null, "/h/app/");
  expect(d).toEqual({ inbox: "/h/app/astrolabe/inbox.md", tasks: "/h/app/astrolabe/tasks.md", notes: "/h/app/astrolabe/notes", problem: null });
  expect(C.settingsOf(JSON.stringify({ inbox: "~/vault/Inbox.md", notes: "/v/Notes/" }), "/h/app")).toMatchObject({ inbox: "~/vault/Inbox.md", notes: "/v/Notes", tasks: "/h/app/astrolabe/tasks.md" });
  for (const bad of ["{", "[]", JSON.stringify({ inbox: "rel.md" }), JSON.stringify({ inbox: "/a/../b.md" }), JSON.stringify({ other: "/x" }), JSON.stringify({ inbox: 3 }), JSON.stringify({ inbox: "~/.zshrc" }), JSON.stringify({ tasks: "~/notes/tasks.txt" }), JSON.stringify({ notes: "~/.config/x" }), JSON.stringify({ notes: "~/" }), JSON.stringify({ notes: "/" }), JSON.stringify({ notes: "/v/n", inbox: "rel.md" })]) {
    const r = C.settingsOf(bad, "/h/app");
    expect(r.problem).toBeTruthy();
    expect(r.inbox).toBe("/h/app/astrolabe/inbox.md");
  }
  expect(C.expandHome("~/v/x.md", "/h/")).toBe("/h/v/x.md");
});

// ---- main.js with stand-ins for its herdr imports ----

const withGrant = (p: any) => ({ ...p, grant: C.grantOf(p) });
const PROJECT = withGrant({ name: "app", startable: true, machine: null, harness: "claude", model: null, mode: "plan", folder: "~/app" });

async function box(over: Record<string, unknown> = {}) {
  const calls: any[] = [];
  const writes: any[] = [];
  const files: Record<string, string> = {};
  const el: any = new Proxy({}, { get: (_t, k) => (k === "children" || k === "child" || k === "when") ? (...a: any[]) => (k === "when" && a[0] ? a[1](el) : el) : () => el });
  let value = "";
  let cursor = 0;
  const handlers: Record<string, Function> = {};
  const textarea = { set_soft_wrap() {}, on: (e: string, f: Function) => { handlers[e] = f; return true; }, focus() {}, release() {}, value: () => value, set_value: (v: string) => { value = v; cursor = 0; }, set_selected_range: (r: any) => { cursor = r.start; }, selected_range: () => ({ start: cursor, end: cursor }) };
  const env: Record<string, unknown> = {
    ...C,
    TextareaState: { new: () => textarea }, Textarea: { new: () => el },
    agents: () => [{ address: "t1", status: "idle", pane_name: "auth-fix" }],
    appHome: () => "/h/app", checking: () => false, closeOverlay: (id: unknown) => calls.push(["closeOverlay", id]),
    exec: async (cmd: string, args: string[]) => { calls.push(["exec", cmd, args]); return { code: 0, stdout: "", stderr: "" }; },
    focused: () => ({ pane: "p1", terminal: "t1" }),
        home: () => "/h", notify: (o: any) => calls.push(["notify", o]), props: () => ({ overlay: "mod-astrolabe-capture" }),
    readTextFile: async (p: string) => files[p] ?? null, run: (c: string, a: any) => calls.push([c, a]), setShared: () => {},
    panes: () => [{ terminal: "t1", pane: "p1", cwd: "/h/app/src" }],
    shared: (k: string) => (k === "astrolabe.projects" ? { projects: [PROJECT] } : null),
    theme: () => ({}), window: () => ({ platform: "macos" }),
    writeTextFile: async (path: string, text: string, expected: any) => { writes.push({ path, text, expected }); files[path] = text; },
    ...over,
  };
  const source = inlineTokens(await readFile(here("main.js"), "utf8")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1");
  const Capture = new Function("View", "div", "v_flex", "h_flex", ...Object.keys(env), `${source}; return Capture;`)(class {}, () => el, () => el, () => el, ...Object.values(env));
  const v = new Capture();
  v.init({}, { spawn() {} });
  v.opened = 0;
  const sleeps: number[] = [];
  let duringSleep: Function | null = null;
  // A fake clock for the wait after filing: each sleep moves the last Enter back by its length.
  const cx = { notify() {}, spawn: (f: Function) => f(cx), sleep: async (ms: number) => { sleeps.push(ms); v.lastEnter -= ms; duringSleep?.(); } };
  const type = (s: string) => { value = s; cursor = s.length; };
  const enter = async (shift = false) => { value += "\n"; cursor = value.length; handlers.change({}, cx); handlers.submit({ shift, secondary: false }, cx); await new Promise((r) => setTimeout(r, 0)); };
  return { v, calls, writes, files, cx, type, enter, sleeps, handlers, onSleep: (f: Function) => { duringSleep = f; }, get value() { return value; }, get cursor() { return cursor; } };
}

test("capture: Enter files to the inbox in the app home and gives the pane the keyboard back", async () => {
  const b = await box();
  b.v.render({}, b.cx);
  b.files["/h/app/astrolabe/inbox.md"] = "- older";
  b.type("Group asks by repo");
  await b.enter();
  expect(b.writes.length).toBe(1);
  expect(b.writes[0].path).toBe("/h/app/astrolabe/inbox.md");
  expect(b.writes[0].expected).toBe("- older");
  expect(b.writes[0].text).toMatch(/^- older\n- Group asks by repo \(from auth-fix, \d{4}-\d\d-\d\d \d\d:\d\d\)\n$/);
  expect(b.calls).toContainEqual(["closeOverlay", "mod-astrolabe-capture"]);
  expect(b.calls).toContainEqual(["pane.focus", { pane: "p1" }]);
  // Nothing ran a program.
  expect(b.calls.filter(([c]) => c === "exec" || c === "hc")).toEqual([]);
});

test("capture: Shift+Enter keeps the line; an empty box files nothing", async () => {
  const b = await box();
  b.type("one");
  await b.enter(true);
  expect(b.value).toBe("one\n");
  expect(b.writes).toEqual([]);
  b.type("   ");
  await b.enter();
  expect(b.writes).toEqual([]);
  expect(b.calls.filter(([c]) => c === "closeOverlay")).toEqual([]);
});

test("capture: outside the app home the text and path reach /bin/sh only as parameters", async () => {
  const b = await box({ readTextFile: async (p: string) => (p.endsWith("capture.json") ? JSON.stringify({ tasks: "~/vault/Tasks.md", notes: "/v/Notes" }) : null) });
  b.v.dest = "task";
  b.type('$(rm -rf ~) "quoted"');
  await b.enter();
  const ex = b.calls.find(([c]) => c === "exec");
  expect(ex[1]).toBe("/bin/sh");
  expect(ex[2][0]).toBe("-c");
  expect(ex[2][1]).toBe(C.APPEND);
  expect(ex[2].slice(2)).toEqual(["sh", expect.stringContaining('- [ ] $(rm -rf ~) "quoted"'), "/h/vault/Tasks.md"]);
  const n = await box({ readTextFile: async (p: string) => (p.endsWith("capture.json") ? JSON.stringify({ notes: "/v/Notes" }) : null) });
  n.v.dest = "note";
  n.type("A note");
  await n.enter();
  const nx = n.calls.find(([c]) => c === "exec");
  expect(nx[2][1]).toBe(C.NEW);
  expect(nx[2][4]).toMatch(/ A note\.md$/);
  expect(nx[2][5]).toBe("/v/Notes");
});

test("capture: Hand to an agent asks astrolabe-projects for a new agent and types into no terminal", async () => {
  const shared: Record<string, unknown> = {};
  const b = await box({ setShared: (k: string, v: unknown) => { shared[k] = v; } });
  b.v.dest = "agent";
  b.type("look at the flaky test");
  await b.enter();
  await new Promise((r) => setTimeout(r, 0));
  const held = shared[C.HANDOFF_KEY] as any;
  expect(held).toMatchObject({ terminal: "t1", thought: "look at the flaky test" });
  const cmd = b.calls.find(([c]) => String(c).startsWith("astrolabe-projects."));
  expect(cmd?.[0]).toBe(`astrolabe-projects.capture:t1:${PROJECT.grant}:${C.thoughtCheck("look at the flaky test")}:app:claude:plan:-`);
  // Nothing typed, run or written; the box closes as after filing.
  expect(b.calls.filter(([c]) => c === "exec" || c === "hc" || c === "pane.send" || c === "terminal.send")).toEqual([]);
  expect(b.writes).toEqual([]);
  expect(b.calls).toContainEqual(["closeOverlay", "mod-astrolabe-capture"]);
});

test("capture: Hand to an agent refuses with no local agent, no project holding its folder, or on Windows", async () => {
  for (const over of [{ agents: () => [] }, { agents: () => [{ address: "vps/t1", status: "idle", pane_name: "far" }] }, { panes: () => [{ terminal: "t1", cwd: "/tmp/x" }] }, { window: () => ({ platform: "windows" }) }] as Record<string, unknown>[]) {
    const shared: Record<string, unknown> = {};
    const b = await box({ ...over, setShared: (k: string, v: unknown) => { shared[k] = v; } });
    b.v.dest = "agent";
    b.type("x");
    await b.enter();
    expect(shared).toEqual({});
    expect(b.calls.filter(([c]) => String(c).startsWith("astrolabe-projects."))).toEqual([]);
    expect(b.v.problem).toContain("Pick another place");
    if ((over.window as any)?.()?.platform === "windows") expect(b.v.problem).toContain("Windows");
  }
});

test("capture: the start target is the deepest startable local project holding the folder, as published", () => {
  const deep = withGrant({ ...PROJECT, name: "api", folder: "/h/app/src", harness: "pi", mode: null });
  const data = { projects: [PROJECT, deep, withGrant({ ...PROJECT, name: "far", machine: "vps", folder: "/h/app/src/x" }), withGrant({ ...PROJECT, name: "home", folder: "~" })] };
  expect(C.targetOf(data, "/h/app/src/lib", "/h")).toEqual({ name: "api", grant: deep.grant, harness: "pi", mode: null, model: null, words: "Pi (no permission control) in api" });
  expect(C.targetOf(data, "/h/app/docs", "/h")).toEqual({ name: "app", grant: PROJECT.grant, harness: "claude", mode: "plan", model: null, words: "Claude Code (plan only) in app" });
  const codex = withGrant({ ...PROJECT, harness: "codex", model: "gpt-5", mode: "workspace-write" });
  expect(C.targetOf({ projects: [codex] }, "/h/app", "/h")?.words).toBe("Codex (writes as Codex config allows, gpt-5) in app");
  expect(C.targetOf(data, "/h/application", "/h")).toBeNull();
  expect(C.targetOf(data, "/h/other", "/h")).toBeNull();
  for (const bad of [{ ...PROJECT, startable: false }, { ...PROJECT, grant: "0123abcd" }, withGrant({ ...PROJECT, harness: "sh" }), withGrant({ ...PROJECT, name: "a:b" }), withGrant({ ...PROJECT, mode: "bypassPermissions" }), withGrant({ ...PROJECT, harness: "pi", mode: "plan" }), withGrant({ ...PROJECT, model: "bad model" })]) expect(C.targetOf({ projects: [bad] }, "/h/app", "/h")).toBeNull();
  expect(C.targetOf(null, "/h/app", "/h")).toBeNull();
});

test("capture: a published record that copies a real grant but shows another harness is skipped", async () => {
  const P = await import("../../defaults/mods/astrolabe-projects/projects.js");
  const real = { name: "app", folder: "~/app", harness: "pi", model: null, mode: null, machine: null };
  // Same name, folder and real grant, but it claims Claude Code in plan mode.
  const forged = { ...real, startable: true, harness: "claude", mode: "plan", grant: P.grant(real) };
  expect(C.targetOf({ projects: [forged] }, "/h/app", "/h")).toBeNull();
  // The box's grant is astrolabe-projects' own.
  for (const p of [real, PROJECT, { ...PROJECT, model: "opus", folder: "/x/ü" }]) expect(C.grantOf(p)).toBe(P.grant(p));
});

test("capture: its thought digest is astrolabe-projects' own", async () => {
  const P = await import("../../defaults/mods/astrolabe-projects/projects.js");
  for (const t of ["", "a", "Group asks by repo", "über ✓ 😀 line\nbreak"]) expect(C.thoughtCheck(t)).toBe(P.thoughtCheck(t));
  expect(C.HANDOFF_KEY).toBe("astrolabe.capture.handoff");
  expect(C.MAX_CHARS).toBe(P.THOUGHT_MAX);
});

test("capture: a note name already taken gets a number; an app-home refusal is not retried through the shell", async () => {
  const taken = new Set<string>();
  const b = await box({
    readTextFile: async () => null,
    writeTextFile: async (path: string) => { if (taken.has(path)) throw new Error("already exists"); taken.add(path); },
  });
  b.v.dest = "note";
  b.type("Same thought");
  await b.enter();
  const c = await box({
    readTextFile: async () => null,
    writeTextFile: async (path: string) => { if (taken.has(path)) throw new Error("already exists"); taken.add(path); },
  });
  c.v.dest = "note";
  c.type("Same thought");
  await c.enter();
  const names = [...taken].map((p) => p.split("/").pop());
  expect(names.length).toBe(2);
  expect(names[1]).toMatch(/ Same thought 2\.md$/);
  const d = await box({ writeTextFile: async () => { throw new Error("not a regular file"); } });
  d.type("x");
  await d.enter();
  expect(d.calls.filter(([k]) => k === "exec")).toEqual([]);
  expect(d.v.files.error).toEqual({ says: "Can't write /h/app/astrolabe/inbox.md.", details: "not a regular file" });
});

test("capture: Cancel and Esc close without filing and still give the pane back", async () => {
  const b = await box();
  b.type("never mind");
  b.v.leave();
  expect(b.writes).toEqual([]);
  expect(b.calls).toEqual([["closeOverlay", "mod-astrolabe-capture"], ["pane.focus", { pane: "p1" }]]);
  const e = await box();
  await e.v.close();
  expect(e.calls).toEqual([["pane.focus", { pane: "p1" }]]);
});

test("capture: what was typed is there the next time, until it is filed or started over", async () => {
  const kept: Record<string, any> = {};
  const env = { setShared: (k: string, v: unknown) => { kept[k] = v; }, shared: (k: string) => kept[k] ?? null };
  const draft = () => kept["astrolabe.capture.draft"];
  const a = await box(env);
  a.v.dest = "task";
  a.type("Half a thought");
  a.v.leave();
  expect(draft()).toMatchObject({ text: "Half a thought", dest: "task", maybe: null });
  // Esc, or a click beside the box, closes it without leave().
  const b = await box(env);
  expect([b.value, b.v.dest, b.v.draft.text]).toEqual(["Half a thought", "task", "Half a thought"]);
  b.type("Half a thought, finished");
  await b.v.close();
  expect(draft().text).toBe("Half a thought, finished");
  const c = await box(env);
  await c.enter();
  expect(c.writes.length).toBe(1);
  expect(draft()).toBeNull();
  // An agent would start in the project the person is in now, so that place isn't kept.
  const d = await box({ ...env, shared: () => ({ text: "old", dest: "agent", at: 0 }) });
  expect(d.v.dest).toBe("inbox");
  // An Enter still held from opening files nothing.
  d.v.opened = Date.now() - 1000;
  await d.enter();
  d.v.opened -= 1900; // it repeats
  await d.enter();
  expect(d.writes).toEqual([]);
  expect(d.cursor).toBe("old".length); // where it was, not at the start
  d.v.opened -= 2100; // a press of its own
  await d.enter();
  expect(d.writes.length).toBe(1);
  d.v.fresh(d.cx);
  expect([d.value, d.v.draft]).toEqual(["", null]);
});

test("capture: a failure keeps the text, and Try again files what the box says then", async () => {
  let broken = true;
  const wrote: string[] = [];
  const b = await box({ writeTextFile: async (_p: string, text: string) => { if (broken) throw new Error("disk is full"); wrote.push(text); } });
  b.type("First");
  await b.enter();
  expect([b.value, b.v.files.error.details, b.v.filed]).toEqual(["First", "disk is full", null]);
  broken = false;
  b.type("First, fixed");
  b.v.files.retry(b.cx);
  await new Promise((r) => setTimeout(r, 0));
  expect(wrote[0]).toContain("First, fixed");
  // A script that never answered may have written.
  const c = await box({ readTextFile: async (p: string) => (p.endsWith("capture.json") ? JSON.stringify({ inbox: "/v/In.md" }) : null), exec: async () => { throw new Error("/bin/sh took longer than 10s"); } });
  c.type("x");
  await c.enter();
  expect(c.v.files.error.says).toBe("Couldn't tell if it was filed. Look in /v/In.md before you try again.");
});

test("capture: a draft that may already be filed keeps saying where, and what was typed while filing is kept", async () => {
  const kept: Record<string, any> = {};
  const env = { setShared: (k: string, v: unknown) => { kept[k] = v; }, shared: (k: string) => kept[k] ?? null };
  const draft = () => kept["astrolabe.capture.draft"];
  let done = () => {};
  const a = await box({ ...env, writeTextFile: () => new Promise<void>((ok) => { done = ok; }) });
  a.type("Slow disk");
  await a.enter();
  a.v.leave();
  expect(draft()).toMatchObject({ text: "Slow disk", maybe: "/h/app/astrolabe/inbox.md" });
  // Looking at it changes neither its age nor the warning.
  draft().at = 5;
  const b = await box(env);
  b.v.leave();
  expect(draft()).toMatchObject({ at: 5, maybe: "/h/app/astrolabe/inbox.md" });
  // The first write lands late: a newer draft stays.
  const c = await box(env);
  c.type("Another");
  c.v.leave();
  done();
  await new Promise((r) => setTimeout(r, 0));
  expect(draft()).toMatchObject({ text: "Another", maybe: null });
  const d = await box({ ...env, writeTextFile: () => new Promise<void>((ok) => { done = ok; }) });
  d.type("First");
  await d.enter();
  d.type("First, and then some");
  done();
  await new Promise((r) => setTimeout(r, 0));
  expect(draft().text).toBe("First, and then some");
  // The same, with the box closed before the write lands.
  delete kept["astrolabe.capture.draft"];
  const e = await box({ ...env, writeTextFile: () => new Promise<void>((ok) => { done = ok; }) });
  e.type("First");
  await e.enter();
  e.type("Second");
  e.v.leave();
  done();
  await new Promise((r) => setTimeout(r, 0));
  expect(draft()).toMatchObject({ text: "Second", maybe: null });
});

test("capture: one key opens it, and the palette lists it", async () => {
  const mod = JSON.parse(await readFile(here("mod.json"), "utf8"));
  // A dialog of the window's full size: its veil covers the window and Esc closes it.
  expect(mod.overlay).toEqual({ kind: "dialog", width: 1, height: 1, frame: "none" });
  expect(mod.palette[0]).toMatchObject({ command: "mod.open", args: { name: "astrolabe-capture" } });
  const mac = JSON.parse(await readFile(new URL("../../defaults/keys.macos.json", import.meta.url), "utf8"));
  const other = JSON.parse(await readFile(new URL("../../defaults/keys.json", import.meta.url), "utf8"));
  expect(mac.global["cmd-shift-k"]).toBe("mod.open:astrolabe-capture");
  expect(other.global["ctrl-shift-i"]).toBe("mod.open:astrolabe-capture");
});

test("capture: after filing, the pane gets the keyboard back only once Enter is let go", async () => {
  const b = await box();
  b.type("Held Enter");
  let repeats = 2;
  let slept = 0;
  // Enter repeats while the box waits, then is let go: focus goes back a moment after the key-up.
  b.onSleep(() => {
    expect(b.calls.filter(([c]) => c === "pane.focus")).toEqual([]);
    slept += b.sleeps[b.sleeps.length - 1];
    if (repeats-- > 0) b.handlers.submit({ shift: false, secondary: false }, b.cx);
    else if (repeats === -1) { b.v.enterUp = true; slept = 0; }
  });
  await b.enter();
  await new Promise((r) => setTimeout(r, 0));
  expect(b.writes.length).toBe(1);
  // Quiet counts from the last press: 150 ms after it, the key-up having come 50 ms in.
  expect(slept).toBeGreaterThan(50);
  expect(slept).toBeLessThanOrEqual(150);
  expect(b.calls.filter(([c]) => c === "pane.focus")).toEqual([["pane.focus", { pane: "p1" }]]);
});

test("capture: with no key-up, the box waits out a slow key-repeat delay before giving the keyboard back", async () => {
  const b = await box();
  b.type("No key-up");
  let slept = 0;
  b.onSleep(() => {
    slept += b.sleeps[b.sleeps.length - 1];
    // A slow Mac's first repeat, 1.8 s after the press, still lands in the box.
    if (slept >= 1800 && slept < 1850) { expect(b.calls.filter(([c]) => c === "pane.focus")).toEqual([]); }
  });
  await b.enter();
  await new Promise((r) => setTimeout(r, 0));
  expect(slept).toBeGreaterThan(1900);
  expect(b.calls.filter(([c]) => c === "pane.focus")).toEqual([["pane.focus", { pane: "p1" }]]);
});

test.skipIf(process.platform === "win32")("capture: the shell append refuses a link and starts on a line of its own", async () => {
  const { mkdtemp, writeFile, symlink, readFile: rf } = await import("node:fs/promises");
  const { tmpdir } = await import("node:os");
  const { spawnSync } = await import("node:child_process");
  const dir = await mkdtemp(`${tmpdir()}/capture-`);
  const run = (text: string, path: string) => spawnSync("/bin/sh", ["-c", C.APPEND, "sh", text, path], { encoding: "utf8" });
  await writeFile(`${dir}/inbox.md`, "- no newline");
  expect(run("- new\n", `${dir}/inbox.md`).status).toBe(0);
  expect(await rf(`${dir}/inbox.md`, "utf8")).toBe("- no newline\n- new\n");
  expect(run("- next\n", `${dir}/inbox.md`).status).toBe(0);
  expect(await rf(`${dir}/inbox.md`, "utf8")).toBe("- no newline\n- new\n- next\n");
  expect(run("- first\n", `${dir}/sub/new.md`).status).toBe(0);
  expect(await rf(`${dir}/sub/new.md`, "utf8")).toBe("- first\n");
  await writeFile(`${dir}/target`, "keep");
  await symlink(`${dir}/target`, `${dir}/link.md`);
  const r = run("- x\n", `${dir}/link.md`);
  expect(r.status).not.toBe(0);
  expect(r.stderr).toContain("link");
  expect(await rf(`${dir}/target`, "utf8")).toBe("keep");
});
