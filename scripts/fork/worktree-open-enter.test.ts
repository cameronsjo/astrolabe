// FORK(worktree-open-enter): Enter in the Open worktree dialog's filter field
// opens the selected row and never runs `git worktree add` (Linear CAM-2404).
// The stock worktree mod runs against a stubbed host: every `exec` is recorded
// and answered from a canned git, and Enter is delivered the way the app
// delivers it from a focused single-line Input: the Input's "submit" handler
// fires and the key event also reaches the dialog's on_key_down.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";

const source = (await readFile(new URL("../../defaults/mods/worktree/main.js", import.meta.url), "utf8"))
  .replace(/^import .*;\n/gm, "").replace("export default class Worktree", "class Worktree");

// The tests never render; builders only need to chain.
function element() {
  const el: any = new Proxy({}, { get: () => () => el });
  return el;
}

const WORKTREES = [
  "worktree /repo", "HEAD 1111111111111111111111111111111111111111", "branch refs/heads/main", "",
  "worktree /home/user/.herdr/worktrees/repo/feature", "HEAD 2222222222222222222222222222222222222222", "branch refs/heads/feature", "",
].join("\n");

function dialog(action: "open" | "new") {
  const executions: string[][] = [];
  const writes: unknown[][] = [];
  const closed: string[] = [];
  const handlers: Record<string, (event: unknown, cx: unknown) => void> = {};
  let value = "";
  const globals = {
    View: class {}, div: element, v_flex: element, h_flex: element,
    Input: { new: element }, Scrollbar: { vertical: element }, theme: () => ({}),
    InputState: { new: () => ({ on: (name: string, fn: any) => { handlers[name] = fn; }, focus() {}, value: () => value }) },
    appHome: () => "/app", readTextFile: async () => null, home: () => "/home/user",
    spaces: () => [{ id: "s1", folder: "/repo", tabs: [{ id: "t1" }] }],
    panes: () => [{ tab: "t1", cwd: "/repo" }],
    terminals: () => [],
    props: () => ({ space: "s1", action, overlay: "dialog" }),
    closeOverlay: (id: string) => closed.push(id),
    run: (command: string, args: unknown) => writes.push([command, args]),
    exec: async (_command: string, args: string[]) => {
      executions.push(args);
      const reply = (stdout: string, code = 0) => ({ code, stdout, stderr: "" });
      if (args.includes("--show-toplevel")) return reply("/repo\n");
      if (args.includes("--git-common-dir")) return reply("/repo/.git\n");
      if (args[0] === "worktree" && args[1] === "list") return reply(WORKTREES);
      if (args[0] === "for-each-ref") return reply("main\t1700000000\nfeature\t1700000100\n");
      if (args[0] === "show-ref") return reply("", 1);
      return reply("");
    },
  };
  const Worktree = new Function(...Object.keys(globals), `${source}; return Worktree;`)(...Object.values(globals));
  const worktree = new Worktree();
  let pending: Promise<unknown> = Promise.resolve();
  const cx: any = {
    notify() {}, stop_propagation() {}, sleep: async () => {},
    timer: { after: (_ms: number, fn: () => void) => fn() },
    focus_handle: () => ({ focus() {} }),
    spawn: (task: (cx: unknown) => Promise<unknown>) => { pending = task(cx); return pending; },
  };
  worktree.init({}, cx);
  return {
    worktree, executions, writes, closed,
    ready: () => pending,
    type: (text: string) => { value = text; handlers.change?.({}, cx); },
    // A focused single-line Input emits PressEnter ("submit") and propagates
    // the key to the dialog root, so both listeners see one Enter.
    enter: async () => {
      handlers.submit?.({}, cx);
      worktree.key({ key: "enter" }, cx);
      await pending;
    },
    adds: () => executions.filter((args) => args[0] === "worktree" && args[1] === "add"),
  };
}

test("open: Enter with a filter that matches nothing runs no git worktree add and opens nothing", async () => {
  const d = dialog("open");
  await d.ready();
  expect(d.worktree.list.map((c: any) => c.branch)).toEqual(["main", "feature"]);
  d.type("no-such-branch");
  expect(d.worktree.shown()).toEqual([]);
  await d.enter();
  expect(d.adds()).toEqual([]);
  expect(d.writes).toEqual([]);
  expect(d.closed).toEqual([]);
});

test("open: Enter opens the selected matching row once and never creates", async () => {
  const d = dialog("open");
  await d.ready();
  d.type("feat");
  await d.enter();
  expect(d.adds()).toEqual([]);
  expect(d.writes).toEqual([["space.new", { folder: "/home/user/.herdr/worktrees/repo/feature", machine: "" }]]);
  expect(d.closed).toEqual(["dialog"]);
});

test("new: Enter in the branch field still creates the worktree", async () => {
  const d = dialog("new");
  await d.ready();
  d.type("topic");
  await d.enter();
  expect(d.adds()).toEqual([["worktree", "add", "-b", "topic", "/home/user/.herdr/worktrees/repo/topic", "HEAD"]]);
  expect(d.writes).toEqual([["space.new", { folder: "/home/user/.herdr/worktrees/repo/topic", machine: "", tab: undefined, argv: undefined }]]);
  expect(d.closed).toEqual(["dialog"]);
});
