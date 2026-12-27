// FORK(astrolabe-xray): Skill X-ray. Its rules (xray.js), the scan (scan.js) run for real on a small made-up
// project, and the pane used from start to finish on it: edit, update, reword, save, and scan again.
import { test, expect, beforeEach, afterEach } from "bun:test";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inlineForkImports } from "./inline-fork-imports.ts";
import { SCAN_PY } from "../../defaults/mods/astrolabe-xray/scan.js";
import * as xray from "../../defaults/mods/astrolabe-xray/xray.js";

const dir = new URL("../../defaults/mods/astrolabe-xray/", import.meta.url);
const fixture = new URL("./ui-smoke-fixtures/xray.py", import.meta.url).pathname;
const SKILL = "plugins/desk/skills/wrap-up/SKILL.md", SMALL = "Small jobs skip the plan and go straight to a **pull request**.\nBigger jobs need a plan the person has read.";
const windows = process.platform === "win32"; // the scan runs on a Mac or Linux
let root = "";
beforeEach(async () => {
  if (windows) return;
  root = await mkdtemp(join(tmpdir(), "xray-test-"));
  expect(Bun.spawnSync(["python3", fixture, root]).exitCode).toBe(0);
});
afterEach(async () => { if (root) await rm(root, { recursive: true, force: true }); root = ""; });

async function python(args: string[]) {
  const p = Bun.spawn(["python3", "-I", "-c", SCAN_PY, ...args], { stdout: "pipe", stderr: "pipe" });
  const out = await new Response(p.stdout).text();
  await p.exited;
  return out;
}
const scan = async (skill = SKILL) => xray.parseScan(await python(["scan", root, skill]));
const block = (s: any, start: string) => s.blocks.find((b: any) => b.text.startsWith(start));
const ties = (s: any, start: string) => xray.placesOf(s, block(s, start).id).map((p: any) => [p.how, p.kind, p.who]);

test.skipIf(windows)("xray: each line's places: the same words, other words, a test's string, a link to a heading", async () => {
  const s = await scan();
  expect(ties(s, "Small jobs")).toEqual([["same", "skill", "size-the-job"], ["copy", "skill", "plan-first"]]);
  expect(ties(s, "- Never merge")).toEqual([["same", "rule", "git"], ["check", "test", "test_wrap_up.py"]]);
  expect(ties(s, "- Run the checks")).toEqual([["copy", "rule", "git"]]);
  expect(ties(s, "## Before you stop")).toEqual([["link", "skill", "plan-first"]]);
  expect(ties(s, "name:")).toEqual([["link", "skill", "size-the-job"]]);
  expect([ties(s, "license:"), ties(s, "End with")]).toEqual([[], []]);
  // An old plan isn't an instruction, so it isn't compared.
  expect(s.places.some((p: any) => p.path.startsWith("docs/plans"))).toBe(false);
});

test.skipIf(windows)("xray: the list of skills, and a file outside the project is refused", async () => {
  expect(xray.parseSkills(await python(["skills", root])).map((s: any) => s.name)).toEqual(["plan-first", "size-the-job", "wrap-up"]);
  expect((await scan("../../../etc/hosts.md")).error).toBe("no-skill");
});

test("xray: a skill is found by any of its words, a match in its name first", () => {
  const all = [{ name: "a", plugin: "p", about: "wraps up" }, { name: "wrap-up", plugin: "p", about: "" }, { name: "c", plugin: "q", about: "" }];
  expect(xray.findSkills(all, "wrap up").map((s: any) => s.name)).toEqual(["wrap-up", "a"]);
  expect(xray.findSkills(all, "")).toHaveLength(3);
});

// ---- the rules ----

const B = { id: 0, kind: "text", from: 8, to: 9, text: SMALL };
const P = (over: any) => ({ id: 1, block: 0, how: "same", path: "o.md", from: 3, to: 3, kind: "skill", text: "- Small jobs skip the plan and go straight to a pull\n  request. Ask when unsure.", quote: "Small jobs skip the plan and go straight to a pull request.", mine: "Small jobs skip the plan and go straight to a pull request.", ...over });

test("xray: an edit beside the sentence a place relies on leaves it alone", () => {
  expect(xray.shaken(P({}), B, SMALL.replace("Bigger", "Large"))).toBe(false);
  expect(xray.shaken(P({}), B, SMALL.replace("skip the plan", "get a short plan"))).toBe(true);
  const check = P({ how: "check", quote: "go straight to a" });
  expect([xray.shaken(check, B, SMALL.replace("Small", "Tiny")), xray.shaken(check, B, SMALL.replace("straight", "right"))]).toEqual([false, true]);
  const head = { id: 0, kind: "heading", from: 0, to: 0, text: "## Before you stop" }, link = P({ how: "link" });
  expect([xray.shaken(link, head, "## Before you finish"), xray.shaken(link, head, "### Before you stop"), xray.shaken(link, B, "x")]).toEqual([true, false, false]);
});

test("xray: Update puts the new sentence where the old one stood, and keeps the rest", () => {
  const now = SMALL.replace("skip the plan", "get a two-line plan");
  expect(xray.agreed(P({}), B, now)).toBe("- Small jobs get a two-line plan and go straight to a pull request. Ask when unsure.");
  expect(xray.agreed(P({ text: "2. Small jobs skip the plan and go straight to a pull request." }), B, now)).toBe("2. Small jobs get a two-line plan and go straight to a pull request.");
  // Other words, a test's string and a sentence that is gone are never guessed.
  expect(xray.agreed(P({ how: "copy" }), B, now)).toBeNull();
  expect(xray.agreed(P({ how: "check" }), B, now)).toBeNull();
  expect(xray.agreed(P({}), B, "Bigger jobs need a plan the person has read.")).toBeNull();
  const head = { id: 0, kind: "heading", from: 0, to: 0, text: "## Before you stop" };
  expect(xray.agreed(P({ how: "link", text: "See `desk:wrap-up` § Before you stop." }), head, "## Last steps")).toBe("See `desk:wrap-up` § Last steps.");
});

test("xray: which sentence took another's place", () => {
  expect(xray.successor("One is here. Two is here. Three is here.", "One is here. Two moved. Three is here.", "Two is here.")).toBe("Two moved.");
  expect(xray.successor("One is here. Two is here.", "One is here.", "Two is here.")).toBeNull();
  expect(xray.successor("One is here. Two is here. Three is here.", "Now all is new. And short.", "Two is here.")).toBeNull();
});

test("xray: two lines can lean on one block elsewhere, and each settles its own part", () => {
  const s: any = { path: "me.md", blocks: [{ id: 0, kind: "item", from: 0, to: 0, text: "- Cats sleep all day here." }, { id: 1, kind: "item", from: 1, to: 1, text: "- Dogs bark at the door." }], places: [] };
  const both = "Cats sleep all day here. Dogs bark at the door.";
  s.places = [P({ id: 0, block: 0, text: both, quote: "Cats sleep all day here.", mine: "Cats sleep all day here." }), P({ id: 1, block: 1, text: both, quote: "Dogs bark at the door.", mine: "Dogs bark at the door." })];
  let edits = xray.withEdit(xray.withEdit(new Map(), "me.md", s.blocks[0], "- Cats sleep all night here."), "me.md", s.blocks[1], "- Dogs bark at the gate.");
  const settle = (p: any) => { edits = xray.withEdit(edits, p.path, p, xray.agreed(xray.standing(edits, p), s.blocks[p.block], edits.get(xray.key("me.md", p.block))!.now)!, p.id); };
  expect(xray.waiting(s, edits, new Set())).toHaveLength(2);
  settle(s.places[0]);
  expect(xray.waiting(s, edits, new Set()).map((p: any) => p.id)).toEqual([1]);
  settle(s.places[1]);
  expect(edits.get("o.md#3")!.now).toBe("Cats sleep all night here. Dogs bark at the gate.");
});

test("xray: Claude's answer takes the text's place only when it can", () => {
  const p = { text: "- No plan is needed when a job is small." };
  expect(xray.readReword("- A small job needs a short plan.\n", p)).toBe("- A small job needs a short plan.");
  expect(xray.readReword("```md\n- A small job needs a short plan.\n```", p)).toBe("- A small job needs a short plan.");
  expect(xray.readReword("A small job needs a short plan.", p)).toBe("- A small job needs a short plan.");
  for (const bad of ["", "Sure!\n\n- A small job needs a plan.", "x".repeat(2000), "a\u202eb"]) expect(xray.readReword(bad, p)).toBeNull();
  // `@file` would pull a file into the prompt.
  expect(xray.rewordInput({ text: "see @secrets.md" }, { text: "a" }, "b")).not.toContain("@");
  expect(xray.REWORD_ARGV.slice(0, 2)).toEqual(["claude", "-p"]);
  expect(xray.REWORD_ARGV[xray.REWORD_ARGV.indexOf("--tools") + 1]).toBe("");
});

test("xray: a save fits only the text it was made for, and keeps the file's line ends", () => {
  const edits = [{ from: 1, to: 2, was: "b\nc", now: "B" }, { from: 4, to: 4, was: "e", now: "E\nE2" }];
  expect(xray.applied("a\r\nb\r\nc\r\nd\r\ne\r\n", edits)).toEqual({ text: "a\r\nB\r\nd\r\nE\r\nE2\r\n" });
  expect(xray.applied("a\nb\nX\nd\ne", edits).stale).toEqual(edits[0]);
});

// ---- the pane, on the real project ----

const THEME = { name: "t", background: "#111111", surface: "#222222", raised: "#2a2a2a", selected: "#333344", foreground: "#eeeeee", dim: "#888888", muted: "#999999", border: "#333333", hover: "#222222", accent: "#4488ff", blocked: "#ff8888", done: "#88ff88", working: "#8888ff", solid: "#ffffff", solid_foreground: "#000000" };
async function pane(claude: (stdin: string) => string = () => "", p: any = { skill: "wrap-up" }) {
  const source = (await inlineForkImports(await readFile(new URL("main.js", dir), "utf8"), dir)).replace(/^import .*;.*$/gm, "").replace(/^import \{[^}]*\} from "[^"]+";/gm, "").replace("export default class", "class");
  const seen: string[] = [], ids: string[] = [], clicks = new Map<string, any>(), ran: any[] = [], boxes: any[] = [];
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
  const cx: any = { notify() {}, spawn: (f: any) => { f(cx); }, timer: { every() {}, after() {} }, focus_handle: () => ({}), write_to_clipboard() {} };
  const exec = async (c: string, args: string[], o: any = {}) => {
    ran.push([c, args]);
    if (c === "claude") return { code: 0, stdout: claude(o.stdin), stderr: "" };
    if (c === "git") return { code: 128, stdout: "", stderr: "" };
    const q = Bun.spawn([c, ...args], { stdout: "pipe", stderr: "pipe" }), stdout = await new Response(q.stdout).text();
    return { code: await q.exited, stdout, stderr: "" };
  };
  const state = (o: any) => { let v = o.value ?? ""; const on: any = {}; const s = { value: () => v, set_value: (x: string) => { v = x; }, on: (e: string, f: any) => { on[e] = f; }, focus() {}, release() {}, set_auto_grow() {}, type: (x: string) => { v = x; on.change?.({}, cx); } }; boxes.push(s); return s; };
  const env: Record<string, unknown> = {
    ScrollHandle: { new: () => ({ scroll_to_item() {} }) }, InputState: { new: state }, TextareaState: { new: state }, Input: { new: el }, Textarea: { new: el },
    rowSpot: el, View: class {}, div: el, svg: el, v_flex: el, h_flex: el, checking: () => false, copyId: () => 1, nextCommand: () => new Promise(() => {}), exec, execStoppable: (c: string, a: string[], o: any) => Object.assign(exec(c, a, o), { cancel() {} }),
    focused: () => null, spaces: () => [], terminals: () => [], props: () => ({ folder: root, ...p }), settings: () => ({ zoom: 1, font_family: "Mono" }), shared: () => null, theme: () => THEME, run: (c: string, a: any) => { ran.push([c, a]); },
    readTextFile: async (f: string) => readFile(f, "utf8").catch(() => null), writeTextFile: async (f: string, t: string, was: any) => { if (await readFile(f, "utf8") !== was) throw new Error("stale"); await writeFile(f, t); },
  };
  const Pane = new Function(...Object.keys(env), `${source}; return SkillXray;`)(...Object.values(env));
  const view = new Pane();
  view.init({}, cx);
  const until = async (ok: () => boolean) => { for (let i = 0; i < 400 && !ok(); i++) await Bun.sleep(10); expect(ok()).toBe(true); };
  return { view, cx, seen, ids, clicks, ran, boxes, until, draw: () => { seen.length = 0; ids.length = 0; clicks.clear(); view.render(cx); } };
}
const press = (p: any, id: string) => { expect([...p.clicks.keys()]).toContain(id); p.clicks.get(id)({}, p.cx); p.draw(); };

test.skipIf(windows)("xray pane: edit a line, bring the others along, save them together", async () => {
  let asked: any = null;
  const p = await pane((stdin) => { asked = JSON.parse(stdin); return "Small jobs get a two-line plan, then go straight to a pull request.\n"; });
  await p.until(() => p.view.scan !== null);
  p.draw();
  // It opens on a line others copy.
  expect(p.seen).toContain("The same rule lives in 2 other places");
  const s = p.view.scan, line = block(s, "Small jobs"), [same, copy] = xray.placesOf(s, line.id);
  press(p, `xray-line-${line.id}`);
  p.boxes.at(-1).type(SMALL.replace("skip the plan and", "get a two-line plan, then"));
  p.draw();
  for (const w of ["2 places fell behind your edit", "Disagrees", "Out of date", "2 places still disagree with your edit.", "2 behind", "Update all 2", "Claude rewords 1 of them. You see each before Save."]) expect(p.seen).toContain(w);
  press(p, "xray-all");
  await p.until(() => xray.waiting(p.view.scan, p.view.edits, p.view.left).length === 0);
  p.draw();
  expect(p.seen).toContain("Everything agrees. 3 files to save.");
  expect(asked.other).toBe("No plan is needed when small jobs go straight to a pull request.");
  expect(p.ids).toContain(`xray-place-${same.id}-back`);
  // Nothing is on disk yet.
  expect(await readFile(join(root, SKILL), "utf8")).toContain("skip the plan");
  press(p, "xray-save");
  await p.until(() => p.view.edits.size === 0 && p.view.scan !== null);
  expect(await readFile(join(root, SKILL), "utf8")).toContain("Small jobs get a two-line plan, then go straight to a **pull request**.\nBigger jobs need");
  expect(await readFile(join(root, same.path), "utf8")).toContain("- Small jobs get a two-line plan, then go straight to a pull request.\n- A job that touches");
  expect(await readFile(join(root, copy.path), "utf8")).toContain("# Plan first\n\nSmall jobs get a two-line plan, then go straight to a pull request.\n\nThen see");
  p.draw();
  expect(p.seen).toContain("The same rule lives in 2 other places"); // scanned again: they agree word for word now
});

test.skipIf(windows)("xray pane: leave one, put one back, edit one by hand, and undo it all", async () => {
  const p = await pane();
  await p.until(() => p.view.scan !== null);
  p.draw();
  const line = block(p.view.scan, "- Never merge"), [same, check] = xray.placesOf(p.view.scan, line.id);
  press(p, `xray-line-${line.id}`);
  p.boxes.at(-1).type("- Never merge your own pull request unless it only changes docs."); p.draw();
  expect(p.seen).toContain("The check breaks");
  expect(p.ids).not.toContain(`xray-place-${check.id}-update`); // what a test should say is a decision
  press(p, `xray-place-${check.id}-left`);
  press(p, `xray-place-${same.id}-update`);
  expect(p.view.edits.get(xray.key(same.path, same.from)).now).toBe("Never merge your own pull request unless it only changes docs.");
  press(p, `xray-place-${same.id}-back`);
  expect(p.seen).toContain("1 place still disagrees with your edit.");
  press(p, `xray-place-${same.id}-hand`);
  p.boxes.at(-1).type("Never merge your own pull request, docs aside."); p.draw();
  expect(p.seen).toContain("Everything agrees. 2 files to save.");
  press(p, "xray-undo");
  expect([p.view.edits.size, p.ids.includes("xray-save")]).toEqual([0, false]);
});

test.skipIf(windows)("xray pane: a file that changed on disk stops the save before anything is written", async () => {
  const p = await pane();
  await p.until(() => p.view.scan !== null);
  p.draw();
  const line = block(p.view.scan, "- Never merge"), [same] = xray.placesOf(p.view.scan, line.id);
  press(p, `xray-line-${line.id}`);
  p.boxes.at(-1).type("- Never merge."); p.draw();
  p.view.put(same, "Never merge.", p.cx); p.draw();
  await writeFile(join(root, same.path), "# Someone else was here\n");
  press(p, "xray-save");
  await p.until(() => p.view.saves.state === "failed");
  p.draw();
  expect(p.seen).toContain(`${same.path} changed since this was opened. Nothing was saved. Undo, then open the skill again.`);
  expect(await readFile(join(root, SKILL), "utf8")).toContain("even a small one");
  expect(p.view.edits.size).toBe(2);
});

test.skipIf(windows)("xray pane: another skill can't be opened over unsaved edits, and a project without skills says so", async () => {
  const p = await pane();
  await p.until(() => p.view.scan !== null);
  p.draw(); press(p, "xray-pick");
  expect(p.ids).toContain("xray-skill-0");
  p.view.edits = xray.withEdit(new Map(), SKILL, p.view.scan.blocks[4], "x");
  press(p, "xray-skill-0");
  expect([p.view.skill.name, p.view.edits.size]).toEqual(["wrap-up", 1]);
  expect(p.seen).toContain("Save or undo this edit before you open plan-first.");
  const bare = await mkdtemp(join(tmpdir(), "xray-bare-"));
  const none = await pane(undefined, { folder: bare });
  await none.until(() => none.view.skills !== null);
  none.draw();
  expect(none.seen).toContain("No skills in this project.");
  await rm(bare, { recursive: true });
});
