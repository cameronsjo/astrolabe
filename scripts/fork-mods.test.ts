// FORK(background-mods): the fork's own mods: the background ones (defaults/mods/open-folder,
// space-groups, name-sync, auto-sort, threads, outside-agents, needs-you), agents/fork.js, and browser-prototype, a browser block's page.
// FORK(move): move-pane's tab ranking and its park, move and rollback steps.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { inlineTokens } from "./fork/astrolabe-tokens-inline.ts";

// `env`: stand-ins for the herdr imports a function under test calls (exec, spaces, ...).
async function load(name: string, names: string[], env: Record<string, unknown> = {}) {
  let main = await readFile(new URL(`../defaults/mods/${name}/main.js`, import.meta.url), "utf8");
  // FORK(review-items): the needs-you copy's review scan lives in its own file, with no imports.
  if (main.includes('from "./reviews.js"')) main = (await readFile(new URL(`../defaults/mods/${name}/reviews.js`, import.meta.url), "utf8")).replace(/^export /gm, "") + "\n" + main;
  // FORK(blank-shell): park-pane's check for a shell nobody used, with no imports.
  if (main.includes('from "./blank.js"') || main.includes('from "astrolabe/blank.js"')) main = (await readFile(new URL("../defaults/shared/blank.js", import.meta.url), "utf8")).replace(/^export /gm, "") + "\n" + main;
  const source = inlineTokens(main)
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1");
  return new Function("View", "div", ...Object.keys(env), `${source}; return { ${names.join(", ")} };`)(class {}, () => ({}), ...Object.values(env));
}

const space = (id: string, folder: string, tabs: string[] = [], machine: string | null = null) => ({ id, folder, machine, tabs: tabs.map((t) => ({ id: t })) });

test("open-folder finds the space made in a folder, or whose first terminal is there", async () => {
  const { existing, normal } = await load("open-folder", ["existing", "normal"]);
  expect(normal("~/code/app/", "/home/me")).toBe("/home/me/code/app");
  expect(normal("~", "/home/me/")).toBe("/home/me");
  expect(normal("/", "/home/me")).toBe("/");
  const all = [space("w1", "/home/me", ["t1"]), space("w2", "/home/me/api", ["t2"]), space("w3", "/home/me/code/app", ["t3"], "vps")];
  const ps = [{ tab: "t1", cwd: "/home/me/code/app" }, { tab: "t2", cwd: "/home/me/api" }, { tab: "t3", cwd: "/home/me/code/app" }];
  expect(existing("/home/me/api/", all, ps, "/home/me")?.id).toBe("w2");
  // Made at home, but its first terminal is in the repo now; the remote space never counts.
  expect(existing("~/code/app", all, ps, "/home/me")?.id).toBe("w1");
  expect(existing("/home/me/other", all, ps, "/home/me")).toBeNull();
  expect(existing("  ", all, ps, "/home/me")).toBeNull();
  // A space made in the folder wins over one that only wandered into it.
  const made = [...all, space("w4", "/home/me/code/app", ["t4"])];
  expect(existing("/home/me/code/app", made, [...ps, { tab: "t4", cwd: "/tmp" }], "/home/me")?.id).toBe("w4");
});

test("open-folder keeps a folder's spaces, takes a home of /, and counts a home space and a resolved path", async () => {
  const { normal, existing } = await load("open-folder", ["normal", "existing"]);
  expect(normal("~/x", "/")).toBe("/x");
  expect(normal("/home/me/name ", "/home/me")).toBe("/home/me/name ");
  expect(normal("   ", "/home/me")).toBe("");
  // A space with no folder of its own was made at home.
  const all = [space("w1", "", ["t1"]), space("w2", "/tmp/x", ["t2"])];
  expect(existing("~", all, [], "/home/me")?.id).toBe("w1");
  expect(existing("/home/me/", all, [], "/home/me")?.id).toBe("w1");
  // /private/tmp/x is /tmp/x on macOS: the resolved path finds the space too.
  const ps = [{ tab: "t2", cwd: "/private/tmp/x" }];
  expect(existing("/tmp/y", [space("w3", "/elsewhere", ["t2"])], ps, "/home/me", false, "/private/tmp/x")?.id).toBe("w3");
  expect(existing("/tmp/y", [space("w3", "/elsewhere", ["t2"])], ps, "/home/me")).toBeNull();
});

test("open-folder resolves each space's own folder, so /private/tmp/x finds a space made as /tmp/x", async () => {
  const { existing } = await load("open-folder", ["existing"]);
  const all = [space("w1", "/tmp/x", ["t1"]), space("w2", "", ["t2"])];
  const real = new Map([["/tmp/x", "/private/tmp/x"], ["", "/private/home/me"]]);
  // No terminal there, and the asked folder is already the resolved one.
  expect(existing("/private/tmp/x", all, [], "/home/me", false, "/private/tmp/x", real)?.id).toBe("w1");
  expect(existing("/private/tmp/x", all, [], "/home/me", false, "/private/tmp/x")).toBeNull();
  // A home space resolves too.
  expect(existing("/private/home/me", all, [], "/home/me", false, null, real)?.id).toBe("w2");
});

test("open-folder resolves every local space's folder once, when nothing matches as named", async () => {
  const calls: string[] = [];
  const ran: unknown[] = [];
  const env = {
    exec: async (_cmd: string, _args: string[], opts: { cwd: string }) => {
      calls.push(opts.cwd);
      return { code: 0, stdout: `/private${opts.cwd}\n`, stderr: "" };
    },
    spaces: () => [space("w1", "/tmp/x"), space("w2", "/tmp/x"), space("r1", "/tmp/x", [], "vps"), space("w3", "")],
    panes: () => [],
    home: () => "/home/me",
    run: (name: string, args: unknown) => ran.push([name, args]),
  };
  const { OpenFolder } = await load("open-folder", ["OpenFolder"], env);
  await OpenFolder.prototype.open.call({}, "/private/tmp/x", false);
  expect(ran).toEqual([["space.select", { id: "w1" }]]);
  expect(calls.sort()).toEqual(["/home/me", "/private/tmp/x", "/tmp/x"]);
  // A space found as named: no space folder is resolved, only the asked one.
  calls.length = 0;
  ran.length = 0;
  await OpenFolder.prototype.open.call({}, "/tmp/x", false);
  expect(ran).toEqual([["space.select", { id: "w1" }]]);
  expect(calls).toEqual(["/tmp/x"]);
});

test("open-folder prefers a space made in the folder under another spelling to one whose terminal is there", async () => {
  const calls: string[] = [];
  const ran: unknown[] = [];
  const env = {
    exec: async (_cmd: string, _args: string[], opts: { cwd: string }) => {
      calls.push(opts.cwd);
      return { code: 0, stdout: `${opts.cwd.startsWith("/private/") ? "" : "/private"}${opts.cwd}\n`, stderr: "" };
    },
    // w1 was made as /tmp/x and has no terminal; w2's terminal is in /private/tmp/x.
    spaces: () => [space("w1", "/tmp/x"), space("w2", "/elsewhere", ["t2"])],
    panes: () => [{ tab: "t2", cwd: "/private/tmp/x" }],
    home: () => "/home/me",
    run: (name: string, args: unknown) => ran.push([name, args]),
  };
  const { OpenFolder } = await load("open-folder", ["OpenFolder"], env);
  await OpenFolder.prototype.open.call({}, "/private/tmp/x", false);
  expect(ran).toEqual([["space.select", { id: "w1" }]]);
  expect(calls.sort()).toEqual(["/elsewhere", "/private/tmp/x", "/tmp/x"]);
});

test("open-folder reads open:<folder> and pick", async () => {
  const { parse, absolute, normal, existing } = await load("open-folder", ["parse", "absolute", "normal", "existing"]);
  expect(absolute(normal("~/x", "/home/me"))).toBe(true);
  expect(absolute(normal("code/x", "/home/me"))).toBe(false);
  expect(normal("//", "/home/me")).toBe("/");
  expect(normal("~", "/")).toBe("/");
  // Elsewhere a backslash is part of a name, and C:/x is relative.
  expect(normal("/home/me/dir\\", "/home/me")).toBe("/home/me/dir\\");
  expect(absolute(normal("C:/x", "/home/me"))).toBe(false);
  expect(absolute(normal("~\\repo", "/home/me"))).toBe(false);
  // Windows: drive and UNC paths count, a bare drive or a relative path doesn't.
  const win = true;
  expect(normal("C:\\Users\\me\\repo\\", "C:\\Users\\me", win)).toBe("C:\\Users\\me\\repo");
  expect(normal("C:\\", "C:\\Users\\me", win)).toBe("C:\\");
  expect(normal("C:\\\\", "C:\\Users\\me", win)).toBe("C:\\");
  expect(normal("~\\repo", "C:\\Users\\me\\", win)).toBe("C:\\Users\\me\\repo");
  expect(absolute("C:/Users/me", win)).toBe(true);
  expect(absolute("\\\\server\\share\\repo", win)).toBe(true);
  expect(absolute("C:repo", win)).toBe(false);
  expect(absolute("C:", win)).toBe(false);
  expect(absolute("repo\\x", win)).toBe(false);
  expect(parse("open:/a/b:c")).toEqual({ open: "/a/b:c" });
  expect(parse("pick")).toEqual({ pick: true });
  expect(parse("open:")).toBeNull();
  expect(parse("focus")).toBeNull();
  // On Windows C:/Users/Me/repo and c:\users\me\repo\ are one folder.
  const spacesWin = [{ id: "w1", folder: "C:\\Users\\Me\\repo", machine: null, tabs: [] }];
  expect(existing("c:/users/me/repo/", spacesWin, [], "C:\\Users\\Me", true)?.id).toBe("w1");
  expect(existing("c:/users/me/repo/", spacesWin, [], "C:\\Users\\Me", false)).toBeNull();
});

const ids = (n: string) => n.split(" ").map((id) => ({ id, machine: id.startsWith("r") ? "vps" : null }));
const apply = (order: string[], calls: { id: string; index: number }[]) => {
  const out = [...order];
  for (const c of calls) out.splice(c.index - 1, 0, out.splice(out.indexOf(c.id), 1)[0]);
  return out.join(" ");
};

test("space-groups moves a repo with its worktrees past one neighbouring block", async () => {
  const { moves } = await load("space-groups", ["moves", "blocks"]);
  // a is a main checkout with worktrees a1 a2; b has none; c is no repo.
  const git = { a: { repo: "/r/a/.git", linked: false }, a1: { repo: "/r/a/.git", linked: true }, a2: { repo: "/r/a/.git", linked: true }, b: { repo: "/r/b/.git", linked: false }, c: null };
  const all = ids("b a a1 a2 c");
  const order = all.map((s) => s.id);
  expect(apply(order, moves(all, git, "a", -1))).toBe("a a1 a2 b c");
  expect(apply(order, moves(all, git, "a", 1))).toBe("b c a a1 a2");
  // From a worktree space, its whole group moves.
  expect(apply(order, moves(all, git, "a2", -1))).toBe("a a1 a2 b c");
  // b goes down past the whole group, not between a and its worktrees.
  expect(apply(order, moves(all, git, "b", 1))).toBe("a a1 a2 b c");
  expect(moves(all, git, "b", -1)).toEqual([]);
  expect(moves(all, git, "c", 1)).toEqual([]);
});

test("space-groups stays on its machine and leaves a worktree with no main alone", async () => {
  const { moves } = await load("space-groups", ["moves"]);
  const git = { x1: { repo: "/r/x/.git", linked: true }, b: null, r1: null, r2: null };
  const all = ids("x1 b r1 r2");
  const order = all.map((s) => s.id);
  // b's only neighbour up on this computer is x1, a lone worktree; r1 is another machine's.
  expect(apply(order, moves(all, git, "b", -1))).toBe("b x1 r1 r2");
  expect(moves(all, git, "b", 1)).toEqual([]);
  expect(apply(order, moves(all, git, "r2", -1))).toBe("x1 b r2 r1");
});

test("space-groups tells a worktree from a submodule and stops when git can't answer", async () => {
  const answers: Record<string, unknown> = {
    "/r/a": { code: 0, stdout: "/r/a/.git\n/r/a/.git\n", stderr: "" },
    "/r/a1": { code: 0, stdout: "/r/a/.git/worktrees/a1\n/r/a/.git\n", stderr: "" },
    "/r/a/sub": { code: 0, stdout: "/r/a/.git/modules/sub\n/r/a/.git/modules/sub\n", stderr: "" },
    "/tmp": { code: 128, stdout: "", stderr: "fatal: not a git repository (or any of the parent directories): .git\n" },
    "/slow": new Error("git took longer than 5 s and was stopped"),
    "/odd": { code: 1, stdout: "", stderr: "fatal: unsafe repository\n" },
    // A deleted folder, or git speaking another language: no repo.
    "/gone": { code: 128, stdout: "", stderr: "fatal: cannot change to '/gone': No such file or directory\n" },
    "/de": { code: 128, stdout: "", stderr: "fatal: kein Git-Repository\n" },
  };
  const calls: string[] = [];
  const exec = async (_cmd: string, args: string[], opts: { cwd?: string }) => {
    expect(opts.cwd).toBeUndefined();
    const cwd = args[1];
    calls.push(cwd);
    const a = answers[cwd];
    if (a instanceof Error) throw a;
    return a;
  };
  const { repo } = await load("space-groups", ["repo"], { exec });
  expect(await repo("/r/a")).toEqual({ repo: "/r/a/.git", linked: false });
  expect(await repo("/r/a1")).toEqual({ repo: "/r/a/.git", linked: true });
  expect(await repo("/r/a/sub")).toEqual({ repo: "/r/a/.git/modules/sub", linked: false });
  expect(await repo("/tmp")).toBeNull();
  expect(await repo("/gone")).toBeNull();
  expect(await repo("/de")).toBeNull();
  await expect(repo("/slow")).rejects.toThrow("git couldn't look at /slow");
  await expect(repo("/odd")).rejects.toThrow("unsafe repository");
  // One git call per folder.
  expect(calls.filter((c) => c === "/r/a").length).toBe(1);
});

test("space-groups keeps the space it was asked to move, and looks again where a space's folder changed", async () => {
  let list = [
    { id: "a", machine: null, active: true, folder: "/r/a", tabs: [{ id: "ta" }] },
    { id: "b", machine: null, active: false, folder: "/r/b", tabs: [{ id: "tb" }] },
    { id: "c", machine: null, active: false, folder: "/r/c", tabs: [{ id: "tc" }] },
  ];
  let ps = [{ tab: "tc", cwd: "/r/c" }];
  const calls: string[] = [];
  const moved: unknown[] = [];
  const exec = async (_c: string, a: string[]) => {
    const cwd = a[1];
    calls.push(cwd);
    if (calls.length === 1) {
      // While git answers: focus moves to b, a new space appears (so another round
      // runs), and c's terminal goes into a worktree of a.
      list = [...list.map((s) => ({ ...s, active: s.id === "b" })), { id: "d", machine: null, active: false, folder: "/r/d", tabs: [] }];
      ps = [{ tab: "tc", cwd: "/r/a-wt" }];
    }
    const git = cwd === "/r/a-wt" ? "/r/a/.git/worktrees/a-wt\n/r/a/.git\n" : `${cwd}/.git\n${cwd}/.git\n`;
    return { code: 0, stdout: git, stderr: "" };
  };
  const { SpaceGroups } = await load("space-groups", ["SpaceGroups"], {
    exec, spaces: () => list, panes: () => ps, run: (name: string, args: unknown) => moved.push([name, args]),
  });
  await SpaceGroups.prototype.move.call({}, 1);
  // c was looked at in /r/c, then again in a's worktree: it now moves with a.
  expect(calls.filter((c) => c.startsWith("/r/c") || c === "/r/a-wt")).toEqual(["/r/c", "/r/a-wt"]);
  // a (asked for, though b is now shown) and c, its worktree, go down past b as one block.
  expect(moved).toEqual([["space.move", { id: "b", index: 1 }]]);
});

test("space-groups looks again when a space appears while git answers, and once per folder", async () => {
  const lists = [
    [{ id: "a", machine: null, active: true, folder: "/r/a", tabs: [] }, { id: "b", machine: null, active: false, folder: "/r/b", tabs: [] }],
  ];
  let list = lists[0];
  const calls: string[] = [];
  const moved: unknown[] = [];
  const exec = async (_c: string, a: string[]) => {
    const cwd = a[1];
    calls.push(cwd);
    // A worktree space of a appears while git answers the first look.
    if (calls.length === 1) list = [...list, { id: "a1", machine: null, active: false, folder: "/r/a1", tabs: [] }, { id: "a2", machine: null, active: false, folder: "/r/a1", tabs: [] }];
    const git = cwd === "/r/a1" ? "/r/a/.git/worktrees/a1\n/r/a/.git\n" : `${cwd}/.git\n${cwd}/.git\n`;
    return { code: 0, stdout: git, stderr: "" };
  };
  const { SpaceGroups } = await load("space-groups", ["SpaceGroups"], {
    exec, spaces: () => list, panes: () => [], run: (name: string, args: unknown) => moved.push([name, args]),
  });
  await SpaceGroups.prototype.move.call({}, 1);
  // a and its worktrees go down past b as one block; a1 and a2 share a folder: one look.
  expect(moved).toEqual([["space.move", { id: "b", index: 1 }]]);
  expect(calls.sort()).toEqual(["/r/a", "/r/a1", "/r/b"]);
});

const term = (address: string, name: string | null, tab: string, state = "live") => ({ address, name, state, labels: { "herdr.tab": tab } });
const tabsOf = (...tabs: { id: string; name: string; named: boolean }[]) => new Map(tabs.map((t) => [t.id, t]));
// The tab each terminal's pane is in (panes()), here taken from the test's own label plus
// the address's machine prefix; the mod itself never reads the label.
const at = (all: { address: string; labels: Record<string, string> }[]) =>
  new Map(all.map((t) => [t.address, t.address.includes("/") ? `${t.address.split("/")[0]}/${t.labels["herdr.tab"]}` : t.labels["herdr.tab"]]));
async function loadPlan() {
  const { plan, tabsByTerminal } = await load("name-sync", ["plan", "tabsByTerminal"]);
  return { raw: plan, tabsByTerminal, plan: (all: any[], tabs: Map<string, any>, last: object) => plan(all, tabs, last, at(all)) };
}

test("name-sync names an unnamed tab after its one named terminal", async () => {
  const { plan } = await loadPlan();
  const tabs = tabsOf({ id: "c1", name: "1", named: false }, { id: "vps/c2", name: "2", named: false }, { id: "c3", name: "3", named: false });
  const all = [term("t1", "fix-login", "c1"), term("vps/t7", "deploy", "c2"), term("t3", "a", "c3"), term("t4", "b", "c3"), term("t5", null, "c1")];
  const { renames, seen } = plan(all, tabs, {});
  // Two named terminals in c3: neither name wins, and neither is decided yet.
  // A remote tab carries its machine prefix.
  expect(renames).toEqual([{ id: "c1", name: "fix-login" }, { id: "vps/c2", name: "deploy" }]);
  // Only the names asked for are recorded until the tabs show them (see the retry test).
  expect(seen).toEqual({ t1: { tab: "c1", asked: "fix-login" }, "vps/t7": { tab: "vps/c2", asked: "deploy" } });
  // Once t4 ends, t3 is c3's only named terminal: c3 takes its name.
  expect(plan([all[2], term("t4", "b", "c3", "finished")], tabs, seen).renames).toEqual([{ id: "c3", name: "a" }]);
});

test("name-sync waits for a tab that isn't shown yet", async () => {
  const { plan } = await loadPlan();
  const all = [term("t1", "fix-login", "c9")];
  const first = plan(all, tabsOf(), {});
  expect(first).toEqual({ renames: [], seen: {} });
  expect(plan(all, tabsOf({ id: "c9", name: "1", named: false }), first.seen).renames).toEqual([{ id: "c9", name: "fix-login" }]);
  // Renamed while its tab was still loading: the old tab name still follows.
  const known = { t1: { name: "old", tab: "c9" } };
  const loading = plan(all, tabsOf(), known);
  expect(loading.seen).toEqual(known);
  expect(plan(all, tabsOf({ id: "c9", name: "old", named: true }), loading.seen).renames).toEqual([{ id: "c9", name: "fix-login" }]);
});

test("name-sync leaves a tab someone named, unless it still carries the old name", async () => {
  const { plan } = await loadPlan();
  const all = [term("t1", "fix-login-2", "c1")];
  const was = (name: string, tab = "c1") => ({ t1: { name, tab } });
  // Renamed since we looked, and the tab still says the old name: it follows.
  expect(plan(all, tabsOf({ id: "c1", name: "fix-login", named: true }), was("fix-login")).renames).toEqual([{ id: "c1", name: "fix-login-2" }]);
  // The person named the tab something else: left alone.
  expect(plan(all, tabsOf({ id: "c1", name: "auth work", named: true }), was("fix-login")).renames).toEqual([]);
  // A named tab we've never seen a name for: left alone.
  expect(plan(all, tabsOf({ id: "c1", name: "auth work", named: true }), {}).renames).toEqual([]);
  // Nothing changed: nothing to do, even after the person cleared the tab's name.
  expect(plan(all, tabsOf({ id: "c1", name: "fix-login-2", named: true }), was("fix-login-2")).renames).toEqual([]);
  expect(plan(all, tabsOf({ id: "c1", name: "1", named: false }), was("fix-login-2")).renames).toEqual([]);
  // Moved to another unnamed tab: that tab takes the name.
  expect(plan(all, tabsOf({ id: "c1", name: "1", named: false }), was("fix-login-2", "c0")).renames).toEqual([{ id: "c1", name: "fix-login-2" }]);
});

test("name-sync finds a terminal's tab from its pane, not from its label", async () => {
  const { raw, tabsByTerminal } = await loadPlan();
  const where = tabsByTerminal([{ pane: "p1", terminal: "t1", tab: "c1" }, { pane: "p2", terminal: null, tab: "c2" }, { pane: "p3", terminal: "t1", tab: "c3" }]);
  expect([...where]).toEqual([["t1", "c1"]]);
  // t1's label claims c2, an unnamed tab it isn't in: c2 stays as it is.
  const tabs = tabsOf({ id: "c1", name: "work", named: true }, { id: "c2", name: "2", named: false });
  expect(raw([term("t1", "x", "c2")], tabs, {}, where).renames).toEqual([]);
  // A terminal shown in no pane has no tab yet.
  expect(raw([term("t9", "x", "c2")], tabs, {}, where)).toEqual({ renames: [], seen: {} });
});

test("name-sync retries a rename that hasn't shown on the tab", async () => {
  const { plan } = await loadPlan();
  const all = [term("t1", "fix-login-2", "c1")];
  const was = { t1: { name: "fix-login", tab: "c1" } };
  // Asked to rename: what it knew stays, next to the name asked for, so a rejected
  // rename is asked for again.
  const first = plan(all, tabsOf({ id: "c1", name: "fix-login", named: true }), was);
  expect(first).toEqual({ renames: [{ id: "c1", name: "fix-login-2" }], seen: { t1: { ...was.t1, asked: "fix-login-2" } } });
  expect(plan(all, tabsOf({ id: "c1", name: "fix-login", named: true }), first.seen).renames).toEqual([{ id: "c1", name: "fix-login-2" }]);
  // Once the tab shows the new name, it's recorded and nothing more is asked.
  expect(plan(all, tabsOf({ id: "c1", name: "fix-login-2", named: true }), first.seen)).toEqual({ renames: [], seen: { t1: { name: "fix-login-2", tab: "c1" } } });
  // A new terminal on an unnamed tab: only the name asked for is recorded until it lands.
  const fresh = plan(all, tabsOf({ id: "c1", name: "1", named: false }), {});
  expect(fresh).toEqual({ renames: [{ id: "c1", name: "fix-login-2" }], seen: { t1: { tab: "c1", asked: "fix-login-2" } } });
});

test("name-sync follows a rename that lands just as the terminal's name changes again", async () => {
  const { plan } = await loadPlan();
  const was = { t1: { name: "a", tab: "c1" } };
  // Renamed a -> b: the tab is asked for b.
  const first = plan([term("t1", "b", "c1")], tabsOf({ id: "c1", name: "a", named: true }), was);
  expect(first.renames).toEqual([{ id: "c1", name: "b" }]);
  // Then b -> c, and the tab shows b by the next look: it still follows, to c.
  const second = plan([term("t1", "c", "c1")], tabsOf({ id: "c1", name: "b", named: true }), first.seen);
  expect(second.renames).toEqual([{ id: "c1", name: "c" }]);
  // Even back to a: the tab shows the b it was asked for, not the a it had.
  expect(plan([term("t1", "a", "c1")], tabsOf({ id: "c1", name: "b", named: true }), first.seen).renames).toEqual([{ id: "c1", name: "a" }]);
  // A new terminal's tab, named as asked, follows the next change too.
  const fresh = plan([term("t1", "x", "c1")], tabsOf({ id: "c1", name: "1", named: false }), {});
  expect(plan([term("t1", "y", "c1")], tabsOf({ id: "c1", name: "x", named: true }), fresh.seen).renames).toEqual([{ id: "c1", name: "y" }]);
  // The person named the tab something else meanwhile: left alone, and the ask forgotten.
  const mine = plan([term("t1", "c", "c1")], tabsOf({ id: "c1", name: "mine", named: true }), first.seen);
  expect(mine).toEqual({ renames: [], seen: { t1: { name: "c", tab: "c1" } } });
});

test("name-sync keeps the record of a live terminal shown in no pane right now", async () => {
  const { raw } = await loadPlan();
  const tabs = tabsOf({ id: "c1", name: "fix-login", named: true });
  const last = { t1: { name: "fix-login", tab: "c1" } };
  // Swapped out of its pane: no tab, but still live, so its record stays.
  const away = raw([term("t1", "fix-login-2", "c1")], tabs, last, new Map());
  expect(away).toEqual({ renames: [], seen: last });
  // Shown again: the tab still carries the old name, so it follows the rename.
  expect(raw([term("t1", "fix-login-2", "c1")], tabs, away.seen, new Map([["t1", "c1"]])).renames).toEqual([{ id: "c1", name: "fix-login-2" }]);
  // An ended terminal in no pane is forgotten.
  expect(raw([term("t1", "fix-login-2", "c1", "finished")], tabs, last, new Map()).seen).toEqual({});
});

test("name-sync backs off a rename that never shows, then gives up and says so", async () => {
  const { due } = await load("name-sync", ["due"]);
  const r = { id: "c1", name: "x" };
  let tries = new Map();
  const asked: number[] = [];
  const gaveUp: number[] = [];
  for (let look = 1; look <= 200; look++) {
    const got = due([r], tries, look);
    tries = got.tries;
    if (got.now.length) asked.push(look);
    if (got.gaveUp.length) gaveUp.push(look);
  }
  // Six tries, each wait twice the last, then one report a wait after the last.
  expect(asked).toEqual([1, 2, 4, 8, 16, 32]);
  expect(gaveUp).toEqual([64]);
  // A new name is a new request; one no longer made is forgotten.
  expect(due([{ id: "c1", name: "y" }], tries, 201).now).toEqual([{ id: "c1", name: "y" }]);
  // One given up on is kept while its tab asks for nothing; one still being
  // tried is forgotten.
  expect([...due([], tries, 201).tries.keys()]).toEqual(["c1\nx"]);
  expect(due([], due([r], new Map(), 1).tries, 2).tries.size).toBe(0);
  // Once its tab asks for another name, the give-up goes.
  const other = due([{ id: "c1", name: "y" }], tries, 201).tries;
  expect([...due([], other, 202).tries.keys()]).toEqual([]);
  // The same request twice in one look is asked once.
  expect(due([r, r], new Map(), 1).now).toEqual([r]);
});

test("name-sync remembers a give-up while its tab flaps in and out", async () => {
  const { due } = await load("name-sync", ["due"]);
  const r = { id: "c1", name: "x" };
  let tries = new Map();
  const asked: number[] = [];
  const gaveUp: number[] = [];
  for (let look = 1; look <= 300; look++) {
    // After it is given up on, the tab is gone every third look (hidden, its
    // pane swapped), and the request with it.
    const flapping = look > 64 && look % 3 === 0;
    const got = due(flapping ? [] : [r], tries, look);
    tries = got.tries;
    if (got.now.length) asked.push(look);
    if (got.gaveUp.length) gaveUp.push(look);
  }
  // No fresh tries and no second warning.
  expect(asked).toEqual([1, 2, 4, 8, 16, 32]);
  expect(gaveUp).toEqual([64]);
  // Another name for the same tab is asked for at once.
  expect(due([{ id: "c1", name: "y" }], tries, 301).now).toEqual([{ id: "c1", name: "y" }]);
  // Another tab's request leaves the give-up alone.
  const other = due([{ id: "c2", name: "z" }], tries, 301);
  expect(other.now).toEqual([{ id: "c2", name: "z" }]);
  expect(due([r], other.tries, 302)).toMatchObject({ now: [], gaveUp: [] });
  // A give-up stays while its tab is there without the name.
  expect([...due([], tries, 301, new Map([["c1", "1"]])).tries.keys()]).toEqual(["c1\nx"]);
});

test("name-sync drops a give-up only after its tab is missing for three looks in a row", async () => {
  const { due } = await load("name-sync", ["due"]);
  const r = { id: "c1", name: "x" };
  let tries = new Map();
  for (let look = 1; look <= 64; look++) tries = due([r], tries, look, new Map([["c1", "1"]])).tries;
  const there = new Map([["c1", "1"]]), gone = new Map([["c2", "2"]]);
  // Missing for two looks (a remote machine's tabs not listed for a moment),
  // then back: still given up, so no fresh tries and no second warning.
  for (const look of [65, 66]) tries = due([], tries, look, gone).tries;
  expect(due([r], tries, 67, there)).toMatchObject({ now: [], gaveUp: [] });
  // Being there again resets the count: two more missing looks keep it too.
  tries = due([r], tries, 67, there).tries;
  for (const look of [68, 69]) tries = due([], tries, look, gone).tries;
  expect([...tries.keys()]).toEqual(["c1\nx"]);
  // The third missing look in a row drops it.
  expect(due([], tries, 70, gone).tries.size).toBe(0);
});

test("name-sync drops a give-up once its tab shows the name, so asking again sends it", async () => {
  const { due } = await load("name-sync", ["due"]);
  const r = { id: "c1", name: "x" };
  let tries = new Map();
  for (let look = 1; look <= 64; look++) tries = due([r], tries, look, new Map([["c1", "1"]])).tries;
  // The name lands (set by hand, or the tab caught up): the give-up goes.
  tries = due([], tries, 65, new Map([["c1", "x"]])).tries;
  expect(tries.size).toBe(0);
  // Renamed away, then asked for the same name again: it is sent.
  expect(due([r], tries, 80, new Map([["c1", "other"]])).now).toEqual([r]);
});

test("name-sync: a tick asks for a rename that never shows with a backoff", async () => {
  const calls: unknown[] = [];
  const notes: unknown[] = [];
  const { NameSync } = await load("name-sync", ["NameSync"], {
    checking: () => false,
    shared: () => null,
    setShared: () => {},
    terminals: () => [core("t1", { topic: "Fix login" })],
    agents: () => [bot("t1", "c1")],
    spaces: () => [{ tabs: [{ id: "c1", name: "1", named: false }] }],
    panes: () => [{ pane: "p1", terminal: "t1", tab: "c1" }],
    machines: () => ready(),
    run: (name: string, args: unknown) => calls.push([name, args]),
    notify: (n: unknown) => notes.push(n),
    localStorage: { getItem: () => null, setItem: () => {} },
  });
  const mod = new NameSync();
  mod.init({}, { timer: { every: () => {} }, spawn: () => {} });
  for (let i = 0; i < 99; i++) mod.tick();
  expect(calls.length).toBe(6);
  expect(notes).toEqual([expect.objectContaining({ title: "name-sync", level: "warning" })]);
});

test("name-sync: the follow command renames the focused pinned tab at once", async () => {
  const calls: unknown[] = [];
  const notes: unknown[] = [];
  const commands = ["follow", "bogus"];
  let loop: (() => Promise<void>) | undefined;
  const { NameSync } = await load("name-sync", ["NameSync"], {
    checking: () => false,
    shared: () => null,
    setShared: () => {},
    terminals: () => [core("t1")],
    agents: () => [bot("t1", "c1", { title: "Fix login" })],
    spaces: () => [{ tabs: [{ id: "c1", name: "auth work", named: true }] }],
    panes: () => [{ pane: "p1", terminal: "t1", tab: "c1" }],
    machines: () => ready(),
    focused: () => ({ tab: "c1" }),
    // Two commands, then none: the loop parks on a promise that never settles.
    nextCommand: () => (commands.length ? Promise.resolve(commands.shift()) : new Promise(() => {})),
    run: (name: string, args: unknown) => calls.push([name, args]),
    notify: (n: unknown) => notes.push(n),
    localStorage: { getItem: (k: string) => (k === "tasks" ? JSON.stringify({ c1: { done: true } }) : null), setItem: () => {} },
  });
  const mod = new NameSync();
  mod.init({}, { timer: { every: () => {} }, spawn: (f: () => Promise<void>) => { loop = f; } });
  // Pinned: the first tick renames nothing.
  expect(calls).toEqual([]);
  void loop?.();
  await new Promise((r) => setTimeout(r, 0));
  expect(calls).toEqual([["tab.rename", { id: "c1", name: "Fix login" }]]);
  // An unknown command is reported, and the loop carries on.
  expect(notes).toEqual([expect.objectContaining({ title: "name-sync", level: "error" })]);
});

test("name-sync: follow with no focused tab warns and keeps listening", async () => {
  const notes: unknown[] = [];
  const commands = ["follow", "follow"];
  let focus: { tab: string } | null = null;
  const calls: unknown[] = [];
  let loop: (() => Promise<void>) | undefined;
  const { NameSync } = await load("name-sync", ["NameSync"], {
    checking: () => false,
    shared: () => null,
    setShared: () => {},
    terminals: () => [core("t1")],
    agents: () => [bot("t1", "c1", { title: "Fix login" })],
    spaces: () => [{ tabs: [{ id: "c1", name: "auth work", named: true }] }],
    panes: () => [{ pane: "p1", terminal: "t1", tab: "c1" }],
    machines: () => ready(),
    focused: () => focus,
    nextCommand: () => {
      if (!commands.length) return new Promise(() => {});
      const c = commands.shift();
      // The second follow comes once a tab is focused.
      if (commands.length === 0) focus = { tab: "c1" };
      return Promise.resolve(c);
    },
    run: (name: string, args: unknown) => calls.push([name, args]),
    notify: (n: unknown) => notes.push(n),
    localStorage: { getItem: (k: string) => (k === "tasks" ? JSON.stringify({ c1: { done: true } }) : null), setItem: () => {} },
  });
  const mod = new NameSync();
  mod.init({}, { timer: { every: () => {} }, spawn: (f: () => Promise<void>) => { loop = f; } });
  void loop?.();
  await new Promise((r) => setTimeout(r, 0));
  expect(notes).toEqual([expect.objectContaining({ title: "name-sync", level: "warning" })]);
  expect(calls).toEqual([["tab.rename", { id: "c1", name: "Fix login" }]]);
});

test("name-sync still follows a rename recorded by the first build (a bare name)", async () => {
  const { plan } = await loadPlan();
  const all = [term("t1", "fix-login-2", "c1")];
  // tab null: the first build didn't record where; any tab still called the old name follows.
  expect(plan(all, tabsOf({ id: "c1", name: "fix-login", named: true }), { t1: { name: "fix-login", tab: null } }).renames).toEqual([{ id: "c1", name: "fix-login-2" }]);
  expect(plan(all, tabsOf({ id: "c1", name: "auth", named: true }), { t1: { name: "fix-login", tab: null } }).renames).toEqual([]);
});

test("name-sync remembers an offline machine's terminals and forgets ended ones", async () => {
  const { plan } = await loadPlan();
  const last = { t1: { name: "x", tab: "c1" }, t2: { name: "gone", tab: "c1" }, "vps/t9": { name: "away", tab: "vps/c2" } };
  const { seen } = plan([term("t1", "x", "c1", "finished")], tabsOf({ id: "c1", name: "1", named: false }), last);
  // t1 ended; t2 is no longer listed on a machine that lists terminals; vps lists nothing.
  expect(seen).toEqual({ "vps/t9": { name: "away", tab: "vps/c2" } });
});

// Shapes as agents(), terminals() and machines() give them.
const bot = (address: string, tab: string, over: Record<string, unknown> = {}) =>
  ({ address, tab, app: "claude-code", status: "working", title: "Claude Code", program: { key: "claude", name: "Claude Code" }, ...over });
const core = (address: string, labels: Record<string, string> = {}, name: string | null = null, state = "live") => ({ address, name, state, labels });
const ready = (...names: (string | null)[]) => (names.length ? names : [null]).map((name) => ({ name, layout: "ready" }));
const unnamed = (...ids: string[]) => tabsOf(...ids.map((id) => ({ id, name: "1", named: false })));
// One look at `list`; each agent has a pane in its own tab, in list order unless `where` says otherwise.
async function loadTasks(env: Record<string, unknown> = {}) {
  const { taskPlan, taskName, segmenter, follow } = await load("name-sync", ["taskPlan", "taskName", "segmenter", "follow"], env);
  type World = { all?: any[]; list?: any[]; tabs?: Map<string, any>; where?: Map<string, string>; hosts?: any[]; settled?: boolean };
  const look = (w: World, last: object = {}) => {
    const list = w.list ?? [];
    const all = w.all ?? list.map((a) => core(a.address));
    return taskPlan(all, list, w.tabs ?? unnamed("c1"), w.where ?? new Map(list.map((a) => [a.address, a.tab])), w.hosts ?? ready(), w.settled ?? false, last);
  };
  // `n` looks at one unchanging world; the renames asked for on each.
  const looks = (w: World, n = 2, last: object = {}) => {
    const asked: any[] = [];
    let state = last;
    for (let i = 0; i < n; i++) {
      const got = look(w, state);
      state = got.state;
      asked.push(...got.renames);
    }
    return { asked, state };
  };
  return { taskName, segmenter, look, looks, follow };
}

test("name-sync: the first line of the first task, cleaned and cut, names the tab", async () => {
  // The app's engine has no Intl.Segmenter: both cutting paths.
  for (const env of [{}, { Intl: undefined }]) {
    const { taskName, segmenter, look } = await loadTasks(env);
    expect(segmenter === null).toBe("Intl" in env);
    expect(taskName("\n  \n  Fix the login test  \nand then the docs")).toBe("Fix the login test");
    expect(taskName("Fix the login test so it stops timing out on slow runners")).toBe("Fix the login test so it stops…");
    expect(taskName("Rename internationalization_configuration_loader")).toBe("Rename internationalization_con…");
    expect(taskName("fix\u202E the\u0007  login\t test\u2028now")).toBe("fix the login test now");
    // The first non-blank line decides, even when nothing in it can show.
    expect(taskName("\u200B\u2066\nthe second line")).toBeNull();
    // A long rule of dashes or dots would cut to nothing but the ellipsis.
    for (const nothing of ["", "   \n\t", "42", "-".repeat(40), ".".repeat(40), undefined, 7]) {
      expect(taskName(nothing)).toBeNull();
    }
    expect(taskName("a".repeat(32))).toBe("a".repeat(32));
    expect(taskName("a".repeat(33))).toBe(`${"a".repeat(31)}…`);
    // Back to the last space only when at least 16 characters come before it.
    expect(taskName(`${"x".repeat(16)} ${"y".repeat(30)}`)).toBe(`${"x".repeat(16)}…`);
    expect(taskName(`${"x".repeat(15)} ${"y".repeat(30)}`)).toBe(`${"x".repeat(15)} ${"y".repeat(15)}…`);
    // The 32nd character is a space: no word was split, so nothing is cut back.
    expect(taskName(`${"x".repeat(20)} ${"y".repeat(10)} zzz`)).toBe(`${"x".repeat(20)} ${"y".repeat(10)}…`);
    expect(taskName(`${"x".repeat(20)} - ${"y".repeat(20)}`)).toBe(`${"x".repeat(20)}…`);
    // A character of several code points at the cut stays whole.
    for (const one of ["\u{1F468}\u200D\u{1F469}\u200D\u{1F467}", "e\u0301", "\u{1F1E8}\u{1F1E6}"]) {
      expect(taskName(`${"a".repeat(30)}${one}bbbb`)).toBe(`${"a".repeat(30)}${one}…`);
      expect(taskName(`${"a".repeat(31)}${one}`)).toBe(`${"a".repeat(31)}${one}`);
    }
    expect(look({ list: [bot("t1", "c1")], all: [core("t1", { topic: "\nFix the login test\nmore" })] }).renames).toEqual([{ id: "c1", name: "Fix the login test" }]);
  }
});

test("name-sync: no character, however many code points it holds, makes a long name", async () => {
  const mark = "\u0301";
  const family = "\u{1F468}\u200D\u{1F469}\u200D\u{1F467}"; // 8 code units
  for (const env of [{}, { Intl: undefined }]) {
    const { taskName, look } = await loadTasks(env);
    // A run of combining marks keeps its first four.
    expect(taskName(`a${mark.repeat(4)}`)).toBe(`a${mark.repeat(4)}`);
    expect(taskName(`a${mark.repeat(4000)}`)).toBe(`a${mark.repeat(4)}`);
    expect(taskName(`Fix a${mark.repeat(4000)} now`)).toBe(`Fix a${mark.repeat(4)} now`);
    expect(look({ list: [bot("t1", "c1")], all: [core("t1", { topic: `a${mark.repeat(4000)}` })] }).renames).toEqual([{ id: "c1", name: `a${mark.repeat(4)}` }]);
    // Joiners, skin tones and joined marks also grow one character: 64 code units at most.
    for (const tail of ["\u200D", "\u{1F3FD}", `${mark}\u200D`]) {
      expect(taskName(`a${tail.repeat(2000)}`)).toBeNull();
      expect(taskName(`Fix a${tail.repeat(2000)}`)).toBe("Fix…");
    }
    expect(taskName("\u{1F600}".repeat(32))).toBe("\u{1F600}".repeat(32));
    expect(taskName(family.repeat(8))).toBe(family.repeat(8));
    expect(taskName(`${family.repeat(8)}a`)).toBe(`${family.repeat(7)}…`);
    expect(taskName(family.repeat(20))).toBe(`${family.repeat(7)}…`);
    // The length limit lands on a space: no word was split, so nothing is cut back.
    const words = `${"x".repeat(16)} ${family.repeat(5)}abcdef`;
    expect(taskName(`${words} zz`)).toBe(`${words}…`);
    // The 4096-unit read can end inside a character: half of one never reaches a name.
    expect(taskName(`a${mark.repeat(4094)}\u{1F600}`)).toBe(`a${mark.repeat(4)}`);
    expect(taskName(`ab${" ".repeat(4093)}\u{1F600}`)).toBe("ab");
  }
});

test("name-sync: a Claude Code title names the tab once the agent has worked", async () => {
  const { look, looks } = await loadTasks();
  const claude = (over: Record<string, unknown>) => ({ list: [bot("t1", "c1", over)] });
  // Waiting since before we looked: a resumed session's title names nothing.
  expect(looks(claude({ status: "idle", title: "Fix the login test" }), 3).asked).toEqual([]);
  // Worked under its program name, then finished while watched: straight to idle, with a summary.
  const worked = look(claude({ title: "Claude Code" }));
  expect(worked).toEqual({ renames: [], state: { c1: { owner: "t1", worked: true } } });
  const first = look(claude({ status: "idle", title: "Fix the login test" }), worked.state);
  expect(first.renames).toEqual([]);
  expect(look(claude({ status: "idle", title: "Fix the login test" }), first.state).renames).toEqual([{ id: "c1", name: "Fix the login test" }]);
  for (const title of ["Claude Code", "✳ Claude Code", "✳", "claude --resume x", "claude", "me@host:~", "~/src", "✳ /tmp/x", "t1", ""])
    expect([title, looks(claude({ title })).asked]).toEqual([title, []]);
  expect(looks(claude({ title: "Claude Code", program: null })).asked).toEqual([]);
  expect(looks(claude({ title: "⠋ Fix login" })).asked).toEqual([{ id: "c1", name: "Fix login" }]);
  // Any status but idle shows it has had a task.
  for (const status of ["blocked", "done", "error"])
    expect([status, looks(claude({ status, title: "Fix login" })).asked]).toEqual([status, [{ id: "c1", name: "Fix login" }]]);
  // Another harness's title is no task, even in a terminal where Claude Code worked.
  for (const app of ["codex", null]) {
    expect(looks(claude({ app, title: "Fix login" }), 3).asked).toEqual([]);
    expect(looks(claude({ app, status: "idle", title: "Fix login" }), 3, worked.state).asked).toEqual([]);
  }
});

test("name-sync: a published task beats a title that came first", async () => {
  const { look, looks } = await loadTasks();
  const titled = (title: string, labels: Record<string, string> = {}, app = "claude-code") => ({ list: [bot("t1", "c1", { title, app })], all: [core("t1", labels)] });
  // A topic needs no wait, and beats both fallbacks.
  expect(look(titled("A summary", { topic: "Fix login", "agent-title": "Helper" })).renames).toEqual([{ id: "c1", name: "Fix login" }]);
  const held = look(titled("A summary"));
  expect(held).toEqual({ renames: [], state: { c1: { owner: "t1", worked: true, held: true } } });
  expect(look(titled("A summary", { topic: "Fix login" }), held.state).renames).toEqual([{ id: "c1", name: "Fix login" }]);
  // The second look's title names it.
  expect(look(titled("A better summary"), held.state).renames).toEqual([{ id: "c1", name: "A better summary" }]);
  // A look with nothing to use starts the wait again.
  const lost = look(titled("Claude Code"), held.state);
  expect(lost).toEqual({ renames: [], state: { c1: { owner: "t1", worked: true } } });
  expect(looks(titled("Later"), 2, lost.state).asked).toEqual([{ id: "c1", name: "Later" }]);
  expect(look(titled("Later"), lost.state).renames).toEqual([]);
  // agent-title beats the title, waits the same, and needs no particular harness.
  expect(look(titled("A summary", { "agent-title": "Helper" })).renames).toEqual([]);
  expect(looks(titled("A summary", { "agent-title": "Helper" })).asked).toEqual([{ id: "c1", name: "Helper" }]);
  expect(looks(titled("agy", { "agent-title": "Helper" }, "antigravity")).asked).toEqual([{ id: "c1", name: "Helper" }]);
});

test("name-sync: the first agent in the tab owns its name", async () => {
  const { look, looks } = await loadTasks();
  const first = bot("t1", "c1"), second = bot("t2", "c1");
  const all = [core("t1"), core("t2", { topic: "Second task" })];
  // agents() order doesn't decide a tie: pane order does.
  const where = new Map([["t1", "c1"], ["t2", "c1"]]);
  const both = looks({ list: [second, first], all, where }, 3);
  expect(both.asked).toEqual([]);
  expect(both.state).toEqual({ c1: { owner: "t1", worked: true } });
  // The owner keeps the claim even when the other pane now comes first.
  expect(look({ list: [second, first], all, where: new Map([["t2", "c1"], ["t1", "c1"]]) }, both.state).renames).toEqual([]);
  // Gone, or moved to another tab: the next agent takes over.
  expect(look({ list: [second], all }, both.state).renames).toEqual([{ id: "c1", name: "Second task" }]);
  const moved = look({ list: [bot("t1", "c2"), second], all, tabs: unnamed("c1", "c2") }, both.state);
  expect(moved.renames).toEqual([{ id: "c1", name: "Second task" }]);
  expect(moved.state.c2).toEqual({ owner: "t1", worked: true });
  // A new owner starts over: it inherits neither the work nor the wait.
  const waiting = { list: [bot("t2", "c1", { status: "idle", title: "Old summary" })] };
  expect(looks(waiting, 3, both.state).asked).toEqual([]);
  const held = look({ list: [bot("t1", "c1", { title: "A summary" })] });
  expect(look({ list: [bot("t2", "c1", { title: "Another" })] }, held.state).renames).toEqual([]);
  // Nobody left: nothing kept.
  expect(look({ list: [], all }, both.state).state).toEqual({});
});

test("name-sync: a tab once seen named is never named again", async () => {
  const { look, looks } = await loadTasks();
  const world = { list: [bot("t1", "c1")], all: [core("t1", { topic: "Fix login" })] };
  const named = look({ ...world, tabs: tabsOf({ id: "c1", name: "auth work", named: true }) }, { c1: { owner: "t1" } });
  expect(named).toEqual({ renames: [], state: { c1: { done: true } } });
  // Cleared by the person: it stays cleared.
  expect(looks(world, 3, named.state)).toEqual({ asked: [], state: { c1: { done: true } } });
});

test("name-sync: a rename that hasn't shown is tried again", async () => {
  const { look } = await loadTasks();
  const world = { list: [bot("t1", "c1")], all: [core("t1", { topic: "Fix login" })] };
  const asked = look(world);
  expect(asked).toEqual({ renames: [{ id: "c1", name: "Fix login" }], state: { c1: { owner: "t1", worked: true } } });
  expect(look(world, asked.state).renames).toEqual([{ id: "c1", name: "Fix login" }]);
  expect(look({ ...world, tabs: tabsOf({ id: "c1", name: "Fix login", named: true }) }, asked.state)).toEqual({ renames: [], state: { c1: { done: true, owner: "t1", name: "Fix login" } } });
});

test("name-sync: a tab it named follows its agent's renamed title (CAM-2729)", async () => {
  const { look, looks } = await loadTasks();
  const named = (name: string) => tabsOf({ id: "c1", name, named: true });
  const world = (title: string, tab?: string, labels: Record<string, string> = {}) =>
    ({ list: [bot("t1", "c1", { title })], all: [core("t1", labels)], ...(tab && { tabs: named(tab) }) });
  // Named from the title, then seen showing it: kept as ours, with the title it came from.
  const first = looks(world("Cadence skill-writing sessions"));
  expect(first.asked).toEqual([{ id: "c1", name: "Cadence skill-writing sessions" }]);
  const ours = look(world("Cadence skill-writing sessions", "Cadence skill-writing sessions"), first.state);
  expect(ours).toEqual({ renames: [], state: { c1: { done: true, owner: "t1", name: "Cadence skill-writing sessions", title: "Cadence skill-writing sessions" } } });
  // /rename changes the title: the tab follows, and is asked again until it shows the name.
  const renamed = look(world("shaman-for-ideas", "Cadence skill-writing sessions"), ours.state);
  expect(renamed.renames).toEqual([{ id: "c1", name: "shaman-for-ideas" }]);
  expect(look(world("shaman-for-ideas", "Cadence skill-writing sessions"), renamed.state).renames).toEqual([{ id: "c1", name: "shaman-for-ideas" }]);
  // Shown: nothing more to ask, however many looks; the rename doesn't set itself off again.
  const shown = looks(world("shaman-for-ideas", "shaman-for-ideas"), 3, renamed.state);
  expect(shown).toEqual({ asked: [], state: { c1: { done: true, owner: "t1", name: "shaman-for-ideas", title: "shaman-for-ideas" } } });
  // A long title is cut like a first name.
  expect(look(world("Fix the login test so it stops timing out on slow runners", "shaman-for-ideas"), shown.state).renames)
    .toEqual([{ id: "c1", name: "Fix the login test so it stops…" }]);
  // A title that says nothing (the program's name, a path) renames nothing.
  for (const title of ["Claude Code", "~/src", ""]) expect(looks(world(title, "shaman-for-ideas"), 2, shown.state).asked).toEqual([]);
  // Renamed by the person: pinned, and a later title change leaves it.
  const theirs = look(world("shaman-for-ideas", "auth work"), shown.state);
  expect(theirs).toEqual({ renames: [], state: { c1: { done: true } } });
  expect(looks(world("Another name", "auth work"), 3, theirs.state).asked).toEqual([]);
  // Renamed back to the agent's own name: it follows again.
  const back = look(world("auth work", "auth work"), theirs.state);
  expect(back.state).toEqual({ c1: { done: true, owner: "t1", name: "auth work", title: "auth work" } });
  expect(look(world("auth tokens", "auth work"), back.state).renames).toEqual([{ id: "c1", name: "auth tokens" }]);
  // The person renames while a follow is still being asked for: theirs too.
  expect(look(world("shaman-for-ideas", "auth work"), renamed.state)).toEqual({ renames: [], state: { c1: { done: true } } });
  // Another agent's title, or another harness's, never renames it.
  const moved = { list: [bot("t2", "c1", { title: "Second agent" })], all: [core("t2")], tabs: named("shaman-for-ideas") };
  expect(looks(moved, 2, shown.state).asked).toEqual([]);
  expect(looks({ ...world("Fix login", "shaman-for-ideas"), list: [bot("t1", "c1", { app: "codex", title: "Fix login" })] }, 2, shown.state).asked).toEqual([]);
  // A record from a build that kept no name, or a tab named before we looked: pinned while
  // its name differs from the agent's, and followed once it shows the agent's own name.
  expect(looks(world("shaman-for-ideas", "Cadence skill-writing sessions"), 2, { c1: { done: true } }).asked).toEqual([]);
  const old = look(world("Fix login", "Fix login"), { c1: { done: true } });
  expect(old).toEqual({ renames: [], state: { c1: { done: true, owner: "t1", name: "Fix login", title: "Fix login" } } });
  expect(look(world("Fix login flake", "Fix login"), old.state).renames).toEqual([{ id: "c1", name: "Fix login flake" }]);
  expect(look(world("Fix login", "Fix login")).state).toEqual({ c1: { done: true, owner: "t1", name: "Fix login", title: "Fix login" } });
});

test("name-sync: follow unpins the focused tab and takes the agent's name (CAM-2729)", async () => {
  const { look, looks, follow } = await loadTasks();
  const tabs = tabsOf({ id: "c1", name: "auth work", named: true });
  const world = (title: string, tab = "auth work") =>
    ({ list: [bot("t1", "c1", { title })], all: [core("t1")], tabs: tabsOf({ id: "c1", name: tab, named: true }) });
  const pinned = { c1: { done: true } };
  expect(looks(world("Fix login"), 2, pinned).asked).toEqual([]);
  const asked = follow(pinned, "c1", tabs);
  expect(asked).toEqual({ c1: { done: true, follow: true, name: "auth work" } });
  const renamed = look(world("Fix login"), asked);
  expect(renamed.renames).toEqual([{ id: "c1", name: "Fix login" }]);
  // Asked again until it shows, then followed like any tab it named.
  expect(look(world("Fix login"), renamed.state).renames).toEqual([{ id: "c1", name: "Fix login" }]);
  const shown = look(world("Fix login", "Fix login"), renamed.state);
  expect(shown).toEqual({ renames: [], state: { c1: { done: true, owner: "t1", name: "Fix login", title: "Fix login" } } });
  expect(look(world("Fix login flake", "Fix login"), shown.state).renames).toEqual([{ id: "c1", name: "Fix login flake" }]);
  // An agent with no name yet: the ask waits for one, unless the person renames the tab meanwhile.
  expect(look(world("Claude Code"), asked)).toEqual({ renames: [], state: asked });
  expect(look(world("Fix login", "my name"), asked)).toEqual({ renames: [], state: { c1: { done: true } } });
  // A tab nobody named forgets its record; an unknown tab changes nothing.
  expect(follow({ c1: { done: true }, c2: { owner: "t2" } }, "c1", tabsOf({ id: "c1", name: "1", named: false }))).toEqual({ c2: { owner: "t2" } });
  // A topic-named tab takes the agent's first agent-title label at once: the agent chose it.
  const topicNamed = { c1: { done: true, owner: "t1", name: "Fix the login test" } };
  const labelWorld = { list: [bot("t1", "c1", { title: "Claude Code" })], all: [core("t1", { topic: "Fix the login test", "agent-title": "Login fix" })], tabs: tabsOf({ id: "c1", name: "Fix the login test", named: true }) };
  expect(look(labelWorld, topicNamed).renames).toEqual([{ id: "c1", name: "Login fix" }]);
  expect(follow(pinned, "c9", tabs)).toBe(pinned);
  expect(follow(pinned, undefined, tabs)).toBe(pinned);
});

test("name-sync: a tab follows an agent-title label from any harness", async () => {
  const { look, looks } = await loadTasks();
  const world = (agent: Record<string, unknown>, labels: Record<string, string> = {}, tab = "Old name") =>
    ({ list: [bot("t1", "c1", agent)], all: [core("t1", labels)], tabs: tabsOf({ id: "c1", name: tab, named: true }) });
  const ours = { c1: { done: true, owner: "t1", name: "Old name", title: "Old name" } };
  // Pi publishes its session name as a label; its terminal title says nothing.
  const pi = { app: "pi", title: "π - ~/src", program: { key: "pi", name: "Pi" } };
  expect(look(world(pi, { "agent-title": "Shelf rewrite" }), ours).renames).toEqual([{ id: "c1", name: "Shelf rewrite" }]);
  expect(look(world(pi), ours).renames).toEqual([]);
  // Antigravity never retitles its terminal: its label is the route, and a title alone renames nothing.
  const agy = (title: string) => ({ app: "antigravity", title, program: { key: "antigravity", name: "Antigravity" } });
  expect(look(world(agy("Shelf rewrite")), ours).renames).toEqual([]);
  expect(look(world(agy("agy"), { "agent-title": "Shelf rewrite" }), ours).renames).toEqual([{ id: "c1", name: "Shelf rewrite" }]);
  // A tab called by the program's name in another case is still a placeholder.
  const lower = { list: [bot("t1", "c1", { status: "done", title: "Prompt audit" })], all: [core("t1")], tabs: tabsOf({ id: "c1", name: "claude code", named: true }) };
  expect(looks(lower, 2, { c1: { done: true } }).asked).toEqual([{ id: "c1", name: "Prompt audit" }]);
  // Codex's title is still no task.
  expect(look(world({ app: "codex", title: "Shelf rewrite", program: { key: "codex", name: "Codex" } }), ours).renames).toEqual([]);
});

test("name-sync: a topic-named tab keeps the topic until the title changes from one summary to another", async () => {
  const { look, looks } = await loadTasks();
  const world = (title: string, tab: string) =>
    ({ list: [bot("t1", "c1", { title })], all: [core("t1", { topic: "Fix login" })], tabs: tabsOf({ id: "c1", name: tab, named: true }) });
  const asked = look({ list: [bot("t1", "c1")], all: [core("t1", { topic: "Fix login" })] });
  const ours = look(world("Claude Code", "Fix login"), asked.state);
  expect(ours.state).toEqual({ c1: { done: true, owner: "t1", name: "Fix login" } });
  // The first summary is only recorded.
  const summary = look(world("Login test fix", "Fix login"), ours.state);
  expect(summary).toEqual({ renames: [], state: { c1: { done: true, owner: "t1", name: "Fix login", title: "Login test fix" } } });
  expect(looks(world("Login test fix", "Fix login"), 2, summary.state).asked).toEqual([]);
  // A /rename after it is followed.
  expect(look(world("shaman-for-ideas", "Fix login"), summary.state).renames).toEqual([{ id: "c1", name: "shaman-for-ideas" }]);
});

test("name-sync: a tab called by its agent's program name gets the task's name", async () => {
  const { looks } = await loadTasks();
  const world = (tab: string) =>
    ({ list: [bot("t1", "c1", { status: "done", title: "Prompt audit across all skills" })], all: [core("t1")], tabs: tabsOf({ id: "c1", name: tab, named: true }) });
  // Recorded done by an earlier build, and still called "Claude Code".
  expect(looks(world("Claude Code"), 2, { c1: { done: true } }).asked).toEqual([{ id: "c1", name: "Prompt audit across all skills" }]);
  expect(looks(world("Claude Code"), 2).asked).toEqual([{ id: "c1", name: "Prompt audit across all skills" }]);
  // Any other name stays.
  expect(looks(world("Claude Code work"), 2, { c1: { done: true } }).asked).toEqual([]);
  expect(looks({ ...world("Claude Code"), list: [bot("t1", "c1", { status: "done", title: "Prompt audit", program: { key: "codex", name: "Codex" } })] }, 2, { c1: { done: true } }).asked).toEqual([]);
});

test("name-sync: a tab called by its terminal's address gets the task's name", async () => {
  const { looks } = await loadTasks();
  const world = (tab: string) =>
    ({ list: [bot("t1", "c1", { title: "Sploot render upgrades" })], all: [core("t1")], tabs: tabsOf({ id: "c1", name: tab, named: true }) });
  // The app showed a terminal with no name and no known agent yet, and named its tab "t1".
  expect(looks(world("t1"), 2, { c1: { done: true } }).asked).toEqual([{ id: "c1", name: "Sploot render upgrades" }]);
  expect(looks(world("t1"), 2).asked).toEqual([{ id: "c1", name: "Sploot render upgrades" }]);
  // A remote terminal's address, as its machine prefixes it.
  const remote = { list: [bot("m5/t3", "m5/c1", { title: "Sploot render upgrades" })], all: [core("m5/t3")], tabs: tabsOf({ id: "m5/c1", name: "m5/t3", named: true }), hosts: ready(null, "m5") };
  expect(looks(remote, 2, { "m5/c1": { done: true } }).asked).toEqual([{ id: "m5/c1", name: "Sploot render upgrades" }]);
  // Another terminal's address is a name like any other: pinned, also when that terminal is in another tab.
  expect(looks(world("t9"), 2, { c1: { done: true } }).asked).toEqual([]);
  const elsewhere = { ...world("t2"), list: [bot("t1", "c1", { title: "Sploot render upgrades" }), bot("t2", "c2")], all: [core("t1"), core("t2")], tabs: tabsOf({ id: "c1", name: "t2", named: true }, { id: "c2", name: "Other", named: true }) };
  expect(looks(elsewhere, 2, { c1: { done: true }, c2: { done: true } }).asked).toEqual([]);
  // Renamed to its own address after this mod named it: the person's name, kept.
  const ours = { c1: { done: true, owner: "t1", name: "Fix login", title: "Fix login" } };
  const kept = looks(world("t1"), 4, ours);
  expect(kept).toEqual({ asked: [], state: { c1: { done: true, kept: "t1" } } });
  // A remote tab named with the machine-local form, as that machine's own app names it.
  const local = { ...remote, tabs: tabsOf({ id: "m5/c1", name: "t3", named: true }) };
  expect(looks(local, 2, { "m5/c1": { done: true } }).asked).toEqual([{ id: "m5/c1", name: "Sploot render upgrades" }]);
  // The short form on this machine's tab, or another machine's terminal: a name like any other.
  expect(looks({ ...world("t3"), all: [core("t1"), core("m5/t3")], where: new Map([["t1", "c1"], ["m5/t3", "c1"]]), hosts: ready(null, "m5") }, 2, { c1: { done: true } }).asked).toEqual([]);
  // Called after a second terminal in the same tab (a shell beside the agent): a placeholder too.
  const beside = { ...world("t2"), all: [core("t1"), core("t2")], where: new Map([["t1", "c1"], ["t2", "c1"]]) };
  expect(looks(beside, 2, { c1: { done: true } }).asked).toEqual([{ id: "c1", name: "Sploot render upgrades" }]);
  // A shell-only tab called by its address: its record goes, so an agent started there later names it.
  const shell = { list: [], all: [core("t1")], where: new Map([["t1", "c1"]]), tabs: tabsOf({ id: "c1", name: "t1", named: true }) };
  const empty = looks(shell, 2, { c1: { done: true } });
  expect(empty).toEqual({ asked: [], state: {} });
  expect(looks(world("t1"), 2, empty.state).asked).toEqual([{ id: "c1", name: "Sploot render upgrades" }]);
});

test("name-sync: a task named like the placeholder its tab shows is never asked for (#449)", async () => {
  const { looks } = await loadTasks();
  const world = (tab: string, labels: Record<string, string>) =>
    ({ list: [bot("t1", "c1")], all: [core("t1", labels)], tabs: tabsOf({ id: "c1", name: tab, named: true }) });
  // Its own address as the topic, or as the agent-title label (asked after a held look).
  expect(looks(world("t1", { topic: "t1" }), 8).asked).toEqual([]);
  expect(looks(world("t1", { "agent-title": "t1" }), 8).asked).toEqual([]);
  // The program's name as the topic.
  expect(looks(world("Claude Code", { topic: "Claude Code" }), 8).asked).toEqual([]);
  // The topic changes later: the tab still shows a placeholder, so it follows.
  const before = looks(world("t1", { topic: "t1" }), 2);
  expect(looks(world("t1", { topic: "Fix login" }), 1, before.state).asked).toEqual([{ id: "c1", name: "Fix login" }]);
  // Another case of the program's name is still asked for once, and then shows.
  const lower = looks(world("claude code", { topic: "Claude Code" }), 1);
  expect(lower.asked).toEqual([{ id: "c1", name: "Claude Code" }]);
  expect(looks(world("Claude Code", { topic: "Claude Code" }), 4, lower.state).asked).toEqual([]);
});

test("name-sync: a tab renamed to its program's name after this mod named it keeps that name (CAM-2593)", async () => {
  const { look, looks } = await loadTasks();
  const world = (tab: string) =>
    ({ list: [bot("t1", "c1", { status: "done", title: "Prompt audit across all skills" })], all: [core("t1")], tabs: tabsOf({ id: "c1", name: tab, named: true }) });
  // This mod named it "Fix login"; the person renamed it "Claude Code": kept, never renamed.
  const ours = { c1: { done: true, owner: "t1", name: "Fix login" } };
  const kept = looks(world("Claude Code"), 3, ours);
  expect(kept.asked).toEqual([]);
  expect(kept.state).toEqual({ c1: { done: true, kept: "Claude Code" } });
  // Renamed again to anything else: pinned as any other name is.
  expect(look(world("auth"), kept.state)).toEqual({ renames: [], state: { c1: { done: true } } });
  // No agent in the tab for a while (it restarts): the kept name stays.
  // The machine lists another tab's terminal, so the tab is decidable with no agent in it.
  const empty = look({ ...world("Claude Code"), list: [], all: [core("t2")], where: new Map([["t2", "c2"]]) }, kept.state);
  expect(empty).toEqual({ renames: [], state: kept.state });
  expect(looks(world("Claude Code"), 2, empty.state).asked).toEqual([]);
  // name-sync.follow on a kept tab: its task names it again.
  const { follow } = await loadTasks();
  const tabs = tabsOf({ id: "c1", name: "Claude Code", named: true });
  expect(looks(world("Claude Code"), 2, follow(kept.state, "c1", tabs)).asked).toEqual([{ id: "c1", name: "Prompt audit across all skills" }]);
  // A name this mod asked for is not the person's.
  expect(looks(world("Claude Code"), 2, { c1: { ...ours.c1, asked: "Claude Code" } }).asked).toEqual([{ id: "c1", name: "Prompt audit across all skills" }]);
});

test("name-sync: the kept list names only tabs still showing their kept name", async () => {
  const { keptTabs } = await load("name-sync", ["keptTabs"]);
  const tabs = new Map([["c1", { name: "Claude Code" }], ["c2", { name: "auth" }], ["c3", { name: "Codex" }]]);
  expect(keptTabs({ c3: { done: true, kept: "Codex" }, c1: { done: true, kept: "Claude Code" }, c2: { done: true, kept: "Claude Code" }, c4: { done: true, kept: "x" }, c5: { done: true } }, tabs)).toEqual(["c1", "c3"]);
});

test("name-sync: a tab with a named terminal waits for that name", async () => {
  const { look } = await loadTasks();
  const list = [bot("t1", "c1")];
  const where = new Map([["t1", "c1"], ["t2", "c1"], ["t3", "c1"]]);
  const task = core("t1", { topic: "Fix login" });
  // One named terminal, then two (plan() waits on those): the task never names the tab.
  expect(look({ list, where, all: [task, core("t2", {}, "api")] })).toEqual({ renames: [], state: {} });
  expect(look({ list, where, all: [task, core("t2", {}, "api"), core("t3", {}, "web")] }).renames).toEqual([]);
  // An ended one, or a blank name, holds nothing up.
  expect(look({ list, where, all: [task, core("t2", {}, "api", "finished"), core("t3", {}, "  ")] }).renames).toEqual([{ id: "c1", name: "Fix login" }]);
});

test("name-sync: nothing is decided for a machine that isn't ready and listed", async () => {
  const { look } = await loadTasks();
  const list = [bot("vps/t1", "vps/c1", { title: "Stale summary" })];
  const tabs = unnamed("vps/c1");
  const all = [core("vps/t1", { topic: "Fix login" })];
  const kept = { "vps/c1": { owner: "vps/t9", worked: true } };
  for (const layout of ["loading", "unavailable"]) {
    const hosts = [...ready(), { name: "vps", layout }];
    expect(look({ list, tabs, all, hosts })).toEqual({ renames: [], state: {} });
    expect(look({ list, tabs, all, hosts }, kept)).toEqual({ renames: [], state: kept });
  }
  // agents() keeps old entries for a machine whose terminals aren't listed.
  const unlisted = { list, tabs, all: [core("t5")], hosts: ready(null, "vps") };
  expect(look(unlisted)).toEqual({ renames: [], state: {} });
  expect(look({ ...unlisted, list: [] }, kept)).toEqual({ renames: [], state: kept });
  expect(look({ list, tabs, all, hosts: ready(null, "vps") }).renames).toEqual([{ id: "vps/c1", name: "Fix login" }]);
});

test("name-sync: forgets closed tabs and removed machines, keeps a listed one's", async () => {
  const { look } = await loadTasks();
  const done = { done: true };
  const last = { c9: done, "vps/c1": done, "gone/c1": done, "bare/c1": done };
  const hosts = [...ready(null, "bare"), { name: "vps", layout: "unavailable" }];
  // c9 closed here; vps is offline; bare is ready but lists no tabs; gone isn't a machine.
  expect(look({ hosts }, last).state).toEqual({ "vps/c1": done, "gone/c1": done, "bare/c1": done });
  expect(look({ hosts, settled: true }, last).state).toEqual({ "vps/c1": done, "bare/c1": done });
  // This computer's records never go by the machine list.
  expect(look({ hosts: [], tabs: tabsOf(), settled: true }, { c9: done }).state).toEqual({ c9: done });
});

test("name-sync: a tick renames from a task and stores what it saw", async () => {
  const stored = new Map<string, string>([["tasks", JSON.stringify({ c7: { done: true }, c8: 3, c9: { owner: 4 }, "vps/c1": { owner: "vps/t1", held: true } })]]);
  const calls: unknown[] = [];
  let tab = { id: "c1", name: "1", named: false };
  const { NameSync } = await load("name-sync", ["NameSync"], {
    checking: () => false,
    shared: () => null,
    setShared: () => {},
    terminals: () => [core("t1", { topic: "Fix login" })],
    agents: () => [bot("t1", "c1")],
    spaces: () => [{ tabs: [tab] }],
    panes: () => [{ pane: "p1", terminal: "t1", tab: "c1" }],
    machines: () => [...ready(), { name: "vps", layout: "unavailable" }],
    run: (name: string, args: unknown) => calls.push([name, args]),
    localStorage: { getItem: (k: string) => stored.get(k) ?? null, setItem: (k: string, v: string) => stored.set(k, v) },
  });
  const mod = new NameSync();
  mod.init({}, { timer: { every: () => {} }, spawn: () => {} });
  expect(calls).toEqual([["tab.rename", { id: "c1", name: "Fix login" }]]);
  // Malformed records are dropped; c7 closed on this computer; vps is only offline.
  expect(JSON.parse(stored.get("tasks")!)).toEqual({ "vps/c1": { owner: "vps/t1", held: true }, c1: { owner: "t1", worked: true } });
  tab = { id: "c1", name: "Fix login", named: true };
  mod.tick();
  expect(calls.length).toBe(1);
  expect(JSON.parse(stored.get("tasks")!).c1).toEqual({ done: true, owner: "t1", name: "Fix login" });
});

test("name-sync: both agent notes say how a tab gets its name", async () => {
  for (const path of ["defaults/AGENTS.md", "src/SKILL.md"]) {
    const text = await readFile(new URL(`../${path}`, import.meta.url), "utf8");
    // The fork's block only: both files already say some of these words elsewhere.
    const block = text.split(/<!-- FORK\(background-mods\)[^\n]*\n/)[1]!.split("<!-- FORK(")[0]!.replace(/\s+/g, " ");
    for (const words of ["name-sync", "topic=", "tab.rename", "agents()", "first non-blank line", 'hc label <terminal> "topic=$line"'])
      expect([path, words, block.includes(words)]).toEqual([path, words, true]);
    // The line is a person's text: an apostrophe in it ends a single-quoted argument.
    expect([path, block.includes("'topic=")]).toEqual([path, false]);
  }
});

test("name-sync: its copied cleaning matches the sources", async () => {
  const read = (name: string) => readFile(new URL(`../defaults/mods/${name}`, import.meta.url), "utf8");
  const [mine, agentsFork, astrolabe] = await Promise.all(["mods/name-sync/main.js", "shared/agents-fork.js", "mods/astrolabe-agents/main.js"].map((p) => readFile(new URL(`../defaults/${p}`, import.meta.url), "utf8")));
  const line = (source: string, start: string) => source.split("\n").find((l) => l.startsWith(start));
  for (const start of ["const DROP = ", "const JOINED = ", "const segmenter = "]) {
    expect(line(agentsFork, start)).toBeDefined();
    expect(line(mine, start)).toBe(line(agentsFork, start)!);
  }
  const clusters = /^function clusters\(s\) \{\n[\s\S]*?^\}$/m;
  expect(mine.match(clusters)![0]).toBe(agentsFork.match(clusters)![0]);
  expect(line(mine, "const clean = ")).toBe(line(astrolabe, "const clean = ")!);
  for (const literal of ["/^[~/]|^[A-Za-z]:\\\\/", "/^[^\\p{L}\\p{N}~/]+/u"]) {
    expect(astrolabe).toContain(literal);
    expect(mine).toContain(literal);
  }
});

test("browser-prototype's placeholder never shows a saved address's query or sign-in", async () => {
  const { shownUrl, placeholder } = await load("browser-prototype", ["shownUrl", "placeholder"]);
  expect(shownUrl("https://me:pw@example.test/cb?code=42#top")).toBe("https://example.test/cb");
  expect(shownUrl("https://example.test/a@b")).toBe("https://example.test/a@b");
  expect(shownUrl("https://me:p@ss@example.test/")).toBe("https://example.test/");
  expect(placeholder(undefined, "x", true).note).toContain("floating");
  expect(placeholder(undefined, undefined)).toEqual({ title: null, note: "Opening…" });
  expect(shownUrl(undefined)).toBe("");
  // Not open yet: the saved address, bare.
  expect(placeholder(undefined, "https://example.test/cb?code=42")).toEqual({ title: null, note: "Opening https://example.test/cb" });
  // Open: what browsers() says (already scheme and host only).
  expect(placeholder({ loading: true, url: "https://example.test/", title: "" }, "x")).toEqual({ title: null, note: "Opening https://example.test/" });
  expect(placeholder({ loading: false, url: "https://example.test/", title: "Example" }, "x")).toEqual({ title: "Example", note: "https://example.test/" });
  expect(placeholder({ loading: false, url: "https://example.test/", title: "" }, "x")).toEqual({ title: null, note: "https://example.test/" });
});

test("browser-prototype: a page tab's name, hover text and menu", async () => {
  const src = inlineTokens(await readFile(new URL("../defaults/shared/strip.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");
  const { label, tip, menuRows, Strip } = new Function("ScrollHandle", `${src}; return { label, tip, menuRows, Strip };`)({ new: () => ({ scroll_to_item: (i: number) => scrolled.push(i) }) });
  const scrolled: number[] = [];
  const page = (browser: string, over = {}) => ({ browser, title: `Title ${browser}`, url: "https://a.test", loading: false, asleep: false, failed: null, shown: false, ...over });
  expect(label(page("b1"))).toBe("Title b1");
  expect(label(page("b1", { title: "https://a.test" }))).toBe("a.test");
  expect(label(page("b1", { title: "about:blank", url: "about:blank" }))).toBe("New page");
  expect(tip(page("b1", { asleep: true }))).toBe("Title b1\nhttps://a.test\nLoads when you open it");
  expect(tip(page("b1", { title: "https://a.test", failed: "This computer is offline." }))).toBe("https://a.test\nThis computer is offline.");
  const pages = [page("b1"), page("b2", { shown: true }), page("b3", { asleep: true })];
  const commands = (rows: any[], id: string) => rows.find((r) => r[0] === id)[2];
  expect(commands(menuRows(pages[1], pages), "others")).toEqual([["browser.page_show", { browser: "b2" }], ["browser.page_close", { browser: "b1" }], ["browser.page_close", { browser: "b3" }]]);
  expect(commands(menuRows(pages[1], pages), "tab")).toEqual([["browser.page_to_tab", { browser: "b2" }]]);
  expect(menuRows(pages[1], [pages[1]]).map((r: any[]) => r[0])).toEqual(["reload", "close"]);
  // A page asleep has nothing to reload: it opens.
  expect(menuRows(pages[2], pages)[0]).toEqual(["open", "Open", [["browser.page_show", { browser: "b3" }]]]);
  // The shown tab is scrolled to once, and again only when it, its place or the count changes.
  const strip = new Strip();
  strip.reveal(pages); strip.reveal(pages);
  expect(scrolled).toEqual([1]);
  strip.reveal(pages.slice(1));
  expect(scrolled).toEqual([1, 0]);
});

// `intl`: undefined stands in for QuickJS, which has no Intl.Segmenter.
// An explicit `undefined` reaches the module as its Intl (no default parameter,
// which would swap it for the real one), so a run without Intl tests the fallback.
async function loadFork(...given: [intl?: unknown]) {
  const intl = given.length ? given[0] : Intl;
  const source = (await readFile(new URL("../defaults/shared/agents-fork.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  return new Function("div", "Intl", `${source}; return { order, groups, nameOf, taskOf, detailOf, empty, FORK_SORTS, menuHeight, soleSpace, pairs, pairName, cacheLeft };`)(() => ({}), intl);
}

test("agents: a pair sorts as one group in its most urgent member's section", async () => {
  const { pairs, pairName, order } = await loadFork();
  const list = [
    { address: "c1", tab: "p", seq: 1, program: { key: "claude", name: "Claude Code" } },
    { address: "g1", tab: "p", seq: 2, program: { key: "antigravity", name: "Antigravity" } },
    { address: "c2", tab: "s", seq: 3 },
  ];
  const rank = { c1: 2, g1: 1, c2: 1 } as Record<string, number>;
  const since = { c1: 10, g1: 50, c2: 30 } as Record<string, number>;
  const sec = pairs(list, true, (a: any) => rank[a.address], (a: any) => since[a.address]);
  expect([sec.rank(list[1]), sec.since(list[0]), sec.seq(list[0])]).toEqual([2, 50, 2]);
  expect([sec.paired(list[0]), sec.paired(list[2])]).toEqual([true, false]);
  expect([pairName(list[1], sec), pairName(list[2], sec)]).toEqual(["Antigravity", null]);
  // The order: c1 (rank 2) pulls g1 ahead of c2; within the pair, newest stamp first.
  expect([...list].reverse().sort(sec.compare).map((a: any) => a.address)).toEqual(["g1", "c1", "c2"]);
  // Two sessions of one harness in a tab keep their own names.
  const twin = [list[0], { ...list[0], address: "c3", seq: 4 }, list[1]];
  const t = pairs(twin, true, () => 1, () => 0);
  expect([pairName(twin[0], t), pairName(twin[1], t), pairName(twin[2], t)]).toEqual([null, null, "Antigravity"]);
  // Needs you keeps a blocked agent's partner.
  const blocked = pairs(list, true, (a: any) => (a.address === "g1" ? 4 : 1), () => 0);
  expect(order("needs", list, [], blocked.rank).map((a: any) => a.address)).toEqual(["c1", "g1"]);
  // Not a priority sort: nothing pairs.
  expect(pairs(list, false, (a: any) => rank[a.address], () => 0).paired(list[0])).toBe(false);
  // A pinned agent stays alone; its partner still shows as the pair.
  const pinned = [{ ...list[0], pinned: true }, list[1]];
  const p = pairs(pinned, true, () => 1, () => 0);
  expect([p.paired(pinned[0]), p.paired(pinned[1])]).toEqual([false, true]);
});

// A mod can import only from its own folder, so the sheet sidebar ships a copy.
test("agents: agents, astrolabe-agents and sheet-side share defaults/shared/agents-fork.js", async () => {
  const read = (p: string) => readFile(new URL(`../defaults/${p}`, import.meta.url), "utf8");
  expect((await read("shared/agents-fork.js")).length).toBeGreaterThan(0);
  for (const [m, f] of [["agents", "main.js"], ["astrolabe-agents", "main.js"], ["sheet-side", "agents.js"]] as const) {
    expect(await read(`mods/${m}/${f}`)).toContain('from "astrolabe/agents-fork.js"');
  }
});

test("agents: one space, and the cache's minutes left", async () => {
  const { soleSpace, cacheLeft } = await loadFork();
  expect(soleSpace([{ space: "s1" }, { space: "s1" }])).toBe(true);
  expect(soleSpace([{ space: "s1" }, { space: "s2" }])).toBe(false);
  expect(soleSpace([])).toBe(false);
  expect(cacheLeft(0, 18 * 60000, 60)).toBe(42);
  expect(cacheLeft(0, 60 * 60000, 60)).toBe(0);
  expect(cacheLeft(0, 30_000, 5)).toBe(5);
});

const agent = (address: string, space: string, extra = {}) => ({ address, space, space_name: space.toUpperCase(), ...extra });

test("agents: needs you keeps only the agents that need you", async () => {
  const { order, empty } = await loadFork();
  const list = [agent("t1", "s1"), agent("t2", "s1"), agent("t3", "s2")];
  const urgency = (a: { address: string }) => ({ t1: 2, t2: 4, t3: 4 })[a.address];
  expect(order("needs", list, [], urgency).map((a: any) => a.address)).toEqual(["t2", "t3"]);
  expect(order("priority", list, [], urgency)).toBe(list);
  expect(empty("needs", true)).toBe("No agents need you.");
  expect(empty("needs", false)).toBeNull();
  expect(empty("grouped", true)).toBeNull();
});

test("agents: grouped by project gathers each project label behind its first agent", async () => {
  const { order, groups } = await loadFork();
  const all = [
    { address: "t1", labels: { project: "herdr" } },
    { address: "t2", labels: {} },
    { address: "t3", labels: { project: " herdr " } },
    { address: "t4", labels: { project: "" } },
  ];
  const list = [agent("t1", "s1"), agent("t2", "s1"), agent("t3", "s2"), agent("t4", "s1")];
  const ordered = order("project", list, all, () => 1);
  expect(ordered.map((a: any) => a.address)).toEqual(["t1", "t3", "t2", "t4"]);
  const pinned = [{ id: "pinned", label: "Pinned", status: null, members: [] }];
  const out = groups("project", [], pinned, ordered, all);
  expect(out.map((g: any) => [g.label, g.members.map((a: any) => a.address)])).toEqual([
    ["Pinned", []],
    ["herdr", ["t1", "t3"]],
    ["S1", ["t2", "t4"]],
  ]);
  const built = [{ id: "sp-s1" }];
  expect(groups("grouped", built, pinned, ordered, all)).toBe(built);
});

test("agents: a terminal's name and task label, trimmed, or null", async () => {
  const { nameOf, taskOf, FORK_SORTS, menuHeight } = await loadFork();
  const all = [{ address: "t1", name: " fix-login ", labels: { task: "fix the login test" } }, { address: "t2", name: "", labels: { task: "  " } }];
  expect(nameOf(all, "t1")).toBe("fix-login");
  expect(taskOf(all, "t1")).toBe("fix the login test");
  expect(nameOf(all, "t2")).toBeNull();
  expect(taskOf(all, "t2")).toBeNull();
  expect(nameOf(all, "t9")).toBeNull();
  expect(menuHeight(140)).toBe(140 + 31 * FORK_SORTS.length);
});

test("agents: a label drawn on one line with control and bidi characters dropped, and capped", async () => {
  const { nameOf, taskOf, groups } = await loadFork();
  const all = [
    { address: "t1", name: "n".repeat(500), labels: { task: "fake\n\u202eclaude \u00b7 blocked\u0000x", project: "p\u0000q" } },
    { address: "t2", labels: { task: "x".repeat(10000) } },
  ];
  expect(taskOf(all, "t1")).toBe("fake claude \u00b7 blocked x");
  expect(nameOf(all, "t1")).toHaveLength(80);
  expect(nameOf(all, "t1").endsWith("\u2026")).toBe(true);
  expect(taskOf(all, "t2")).toHaveLength(200);
  const out = groups("project", [], [], [{ address: "t1", space: "s1" }], all);
  expect(out[0].label).toBe("p q");
  expect(out[0].id).not.toContain("\u0000");
});

test("agents: ZWJ and ZWNJ stay, other invisible characters go", async () => {
  const { nameOf } = await loadFork();
  const family = "\u{1F468}\u200d\u{1F469}\u200d\u{1F467}";
  const persian = "\u0645\u06cc\u200c\u062e\u0648\u0627\u0647\u0645";
  const all = [{ address: "t1", name: `${family} ${persian}` }, { address: "t2", name: "a\u200bb\u200ec\u200fd" }];
  expect(nameOf(all, "t1")).toBe(`${family} ${persian}`);
  expect(nameOf(all, "t2")).toBe("a b c d");
});

test("agents: the task line is cut at 200 characters, a huge label quickly", async () => {
  const { taskOf } = await loadFork();
  const at = (task: string) => taskOf([{ address: "t1", labels: { task } }], "t1");
  expect(at("x".repeat(200))).toBe("x".repeat(200));
  expect(at("x".repeat(201))).toBe(`${"x".repeat(199)}\u2026`);
  // Ten million characters: only the start is looked at, and the cut still shows.
  const start = Date.now();
  expect(at(`${"\u0000".repeat(5000)}${"y".repeat(10_000_000)}`)).toBeNull();
  expect(at(`${"y".repeat(10_000_000)}`)).toBe(`${"y".repeat(199)}\u2026`);
  expect(Date.now() - start).toBeLessThan(500);
});

test("agents: a cut keeps a flag, an accent and a skin tone whole, with or without Intl", async () => {
  for (const intl of [Intl, undefined]) {
    const { nameOf } = await loadFork(intl);
    const cut = (tail: string) => nameOf([{ address: "t1", name: `${"a".repeat(78)}${tail}` }], "t1");
    // 78 + three clusters is 81: the cut keeps 78 + one cluster + the ellipsis.
    for (const one of ["\u{1F1F3}\u{1F1F1}", "e\u0301", "\u{1F44B}\u{1F3FD}", "\u{1F468}\u200d\u{1F4BB}", "\u2764\ufe0f"]) {
      expect(cut(one + one + one)).toBe(`${"a".repeat(78)}${one}\u2026`);
    }
  }
});

test("agents: a tab the person named stays the row's detail; else the terminal's name", async () => {
  const { detailOf } = await loadFork();
  const all = [{ address: "t1", name: "fix-login" }, { address: "t2", name: "" }];
  expect(detailOf(all, "t1", true, "auth work")).toBe("auth work");
  expect(detailOf(all, "t1", false, "claude title")).toBe("fix-login");
  expect(detailOf(all, "t2", false, "claude title")).toBe("claude title");
  // A named tab whose detail is upstream's live title (named after the program): the name wins.
  expect(detailOf(all, "t1", true, null)).toBe("fix-login");
});

test("agents: needs you hides a pinned agent that doesn't need you", async () => {
  const { order } = await loadFork();
  // A filter, not a sort: pins don't bring back agents that don't need you.
  const list = [agent("t1", "s1", { pinned: true }), agent("t2", "s1"), agent("t3", "s1", { pinned: true })];
  const urgency = (a: { address: string }) => (a.address === "t3" ? 4 : 2);
  expect(order("needs", list, [], urgency).map((a: { address: string }) => a.address)).toEqual(["t3"]);
});

test("agents: two long project labels that share their start stay two groups", async () => {
  const { groups } = await loadFork();
  const all = [{ address: "t1", labels: { project: `${"p".repeat(100)}1` } }, { address: "t2", labels: { project: `${"p".repeat(100)}2` } }];
  const out = groups("project", [], [], [{ address: "t1", space: "s1" }, { address: "t2", space: "s1" }], all);
  expect(out.map((g: { id: string }) => g.id)).toHaveLength(2);
  expect(out[0].label).toBe(out[1].label);
});

test("agents: a cut never splits an emoji", async () => {
  const { nameOf, groups } = await loadFork();
  const all = [{ address: "t1", name: `${"a".repeat(78)}\u{1F600}\u{1F600}\u{1F600}`, labels: { project: `${"a".repeat(78)}\u{1F600}\u{1F600}\u{1F600}` } }];
  const name = nameOf(all, "t1");
  expect(name).toBe(`${"a".repeat(78)}\u{1F600}\u2026`);
  expect(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/.test(name)).toBe(false);
  expect(() => groups("project", [], [], [{ address: "t1", space: "s1" }], all)).not.toThrow();
});

test("outside-agents reads a heartbeat file and drops it when its ttl passes", async () => {
  const { parse, live } = await load("outside-agents", ["parse", "live"]);
  const now = 1_700_000_000_000;
  const a = parse("cmux", JSON.stringify({ name: " cmux claude ", status: "working", title: "fixing login", ttl: 30 }), now);
  expect(a).toMatchObject({ id: "cmux", name: "cmux claude", status: "working", title: "fixing login", task: null, until: now + 30_000 });
  // `at` in seconds or milliseconds; never later than when it was seen.
  expect(parse("x", JSON.stringify({ status: "idle", at: (now - 10_000) / 1000 }), now).until).toBe(now - 10_000 + 60_000);
  expect(parse("x", JSON.stringify({ status: "idle", at: now + 999_999 }), now).until).toBe(now + 60_000);
  expect(parse("x", JSON.stringify({ status: "error", ttl: 0 }), now)).toMatchObject({ status: "blocked", until: now + 1000 });
  expect(parse("x", JSON.stringify({ status: "busy" }), now)).toBeNull();
  expect(parse("x", "not json", now)).toBeNull();
  expect(parse("x", null, now)).toBeNull();
  expect(parse("../x", JSON.stringify({ status: "idle" }), now)).toBeNull();
  for (const status of ["constructor", "__proto__", "toString"]) expect(parse("x", JSON.stringify({ status }), now)).toBeNull();
  // A status that is not a string is not a status, and does not throw.
  for (const status of [{ toString: null, valueOf: null }, 1, ["idle"]]) expect(parse("x", JSON.stringify({ status }), now)).toBeNull();
  expect(parse("x", JSON.stringify({ status: "idle", pad: "p".repeat(5000) }), now)).toBeNull();
  expect(parse("x", JSON.stringify({ status: "idle", name: "n".repeat(500) }), now).name.length).toBe(80);
  expect(parse("x", JSON.stringify({ status: "idle", name: "a\n\u202eb", title: `${"t".repeat(199)}\u{1F600}x` }), now)).toMatchObject({ name: "a b", title: `${"t".repeat(199)}\u{1F600}` });
  const agents = new Map([["b", { ...a, id: "b", name: "b", until: now + 1, text: "{}" }], ["a", { ...a, id: "a", name: "a", until: now + 1 }], ["old", { ...a, id: "old", name: "c", until: now }]]);
  const shown = live(agents, now);
  expect(shown.map((x: any) => x.id)).toEqual(["a", "b"]);
  // `until` stays, so a reloaded copy keeps the live rows; the file's text doesn't.
  expect(shown[0].until).toBe(now + 1);
  expect(shown[1]).not.toHaveProperty("text");
  // An error keeps its own word on the pill.
  expect(parse("x", JSON.stringify({ status: "error" }), now).reason).toBe("error");
  expect(parse("x", JSON.stringify({ status: "blocked" }), now).reason).toBeNull();
});

test("outside-agents counts bytes, and drops every invisible character", async () => {
  const { parse, clip } = await load("outside-agents", ["parse", "clip"]);
  const now = 1;
  // 4096 characters of a two-byte letter are 8192 bytes: too big for a heartbeat.
  const pad = (c: string, n: number) => JSON.stringify({ status: "idle", pad: c.repeat(n) });
  expect(parse("x", pad("a", 4000), now)).not.toBeNull();
  expect(parse("x", pad("\u00e9", 2100), now)).toBeNull();
  for (const c of ["\u00ad", "\u034f", "\u115f", "\u1160", "\u3164", "\uffa0", "\u180e", "\u2060", "\u2064", "\u206a", "\u206f", "\ufff9", "\ufffb", "\u{e0041}"]) {
    expect(clip(`a${c}b`)).toBe("a b");
  }
  // Joiners and variation selectors stay, as in the agents panel.
  for (const c of ["\u200c", "\u200d", "\ufe0f", "\u{e0100}"]) expect(clip(`a${c}b`)).toBe(`a${c}b`);
});

// The mod's file handling with the folder stood in for: `files` maps a name in
// the folder to its text; `find` lists the plain .json files among them.
async function outsideMod(files: Record<string, string>, extra: Record<string, unknown> = {}) {
  const reads: string[] = [];
  const env = {
    exec: async (cmd: string, args: string[]) => {
      if (cmd === "test") return { code: 1, stdout: "", stderr: "" };
      if (cmd !== "find") throw new Error(cmd);
      const listed = Object.keys(files).filter((n) => n.endsWith(".json") && !n.startsWith("link:")).map((n) => `${args[0]}/${n}`);
      const sep = args.includes("-print0") ? "\0" : "\n";
      return { code: 0, stdout: listed.map((l) => `${l}${sep}`).join(""), stderr: "" };
    },
    readTextFile: async (path: string) => { reads.push(path.split("/").pop()!); return files[path.split("/").pop()!] ?? null; },
    writeTextFile: async () => null,
    window: () => ({ platform: "linux" }),
    ...extra,
  };
  const { OutsideAgents } = await load("outside-agents", ["OutsideAgents"], env);
  const mod = Object.assign(Object.create(OutsideAgents.prototype), { dir: "/h/.config/herdr-app/outside-agents", agents: new Map(), dropped: new Map() });
  return { mod, reads, files };
}

test("outside-agents reads only the plain files right in its folder", async () => {
  const { mod } = await outsideMod({ "a.json": '{"status":"working"}', "bad id!.json": '{"status":"idle"}', "notes.txt": "x" });
  await mod.relist();
  expect([...mod.agents.keys()]).toEqual(["a"]);
  // An event inside a folder in it is not one of its agents.
  const dir = mod.dir;
  const { changedNames } = await load("outside-agents", ["changedNames"]);
  expect([...changedNames([`${dir}/x.json`, `${dir}/sub/y.json`, `${dir}/x.json.tmp`])]).toEqual(["x.json", "x.json.tmp"]);

  // The folder itself in a batch: the watch overflowed, so everything is news.
  expect(changedNames([`${dir}/x.json`, dir])).toBeNull();
  expect(changedNames([`${dir}/`])).toBeNull();
  expect([...changedNames([`${dir}/outside-agents`])]).toEqual(["outside-agents"]);
});

test("outside-agents compares event paths with its own folder", async () => {
  const { changedNames } = await load("outside-agents", ["changedNames"]);
  // The app home is itself in a folder named outside-agents: an overflow is still one.
  const home = "/h/outside-agents/.config/herdr-app/outside-agents";
  expect(changedNames([`${home}/a.json`, home], [home])).toBeNull();
  expect(changedNames([`${home}/`], [home])).toBeNull();
  // A file in a sub-folder named like it is no top-level agent's heartbeat.
  expect([...changedNames([`${home}/sub/outside-agents/a.json`, `${home}/b.json`], [home])]).toEqual(["b.json"]);
  expect([...changedNames([`${home}/outside-agents`], [home])]).toEqual(["outside-agents"]);
  // The app reports paths under the resolved folder (/var is /private/var on macOS).
  const dirs = ["/var/h/outside-agents", "/private/var/h/outside-agents"];
  expect([...changedNames(["/private/var/h/outside-agents/x.json"], dirs)]).toEqual(["x.json"]);
  expect(changedNames(["/private/var/h/outside-agents"], dirs)).toBeNull();
  // Windows: a \\?\ prefix, either separator and any case; the name keeps its own case.
  const win = ["C:/Users/Me/.config/herdr-app/outside-agents"];
  expect([...changedNames(["\\\\?\\C:\\Users\\me\\.config\\herdr-app\\outside-agents\\A.json"], win, true)]).toEqual(["A.json"]);
  expect(changedNames(["\\\\?\\c:\\users\\me\\.config\\herdr-app\\outside-agents"], win, true)).toBeNull();
  // A path under no known spelling of the folder is read by name, as before.
  expect([...changedNames(["/elsewhere/outside-agents/y.json"], dirs)]).toEqual(["y.json"]);
  // A mixed batch: the paths under no spelling still go by name, alongside the matched ones.
  expect([...changedNames(["/private/var/h/outside-agents/x.json", "/Var/H/outside-agents/y.json", "/Var/H/outside-agents/sub/z.json"], dirs)].sort()).toEqual(["x.json", "y.json"]);
  expect([...changedNames(["\\\\?\\C:\\Users\\me\\.config\\herdr-app\\outside-agents\\A.json", "\\\\?\\UNC\\srv\\share\\outside-agents\\B.json"], win, true)].sort()).toEqual(["A.json", "B.json"]);
  // An overflow spelled either way still rereads everything.
  expect(changedNames(["/private/var/h/outside-agents/x.json", "/Var/H/outside-agents"], dirs)).toBeNull();
});

test("outside-agents learns its resolved folder, and an overflow there rereads every file", async () => {
  const { mod, reads } = await outsideMod({ "a.json": '{"status":"working"}', "b.json": '{"status":"idle"}' }, {
    exec: async (cmd: string, args: string[], opts: { cwd?: string } = {}) => {
      if (cmd === "/bin/pwd") return { code: 0, stdout: `/real${opts.cwd}\n`, stderr: "" };
      if (cmd !== "find") throw new Error(cmd);
      return { code: 0, stdout: ["a.json", "b.json"].map((n) => `${args[0]}/${n}\0`).join(""), stderr: "" };
    },
  });
  mod.real = await mod.resolved();
  expect(mod.real).toBe("/real/h/.config/herdr-app/outside-agents");
  await mod.changed([mod.real]);
  expect(reads.sort()).toEqual(["a.json", "b.json"]);
});

test("outside-agents never takes part of a strange name for an agent file", async () => {
  // A plain file named "a<newline>b.json" beside a pipe named b.json: only the
  // plain file is listed, and its name is no valid id, so nothing is read.
  const { mod, reads } = await outsideMod({ "a\nb.json": '{"status":"idle"}', "q\\b.json": '{"status":"idle"}' });
  await mod.relist();
  expect(reads).toEqual([]);
  expect(mod.agents.size).toBe(0);
});

test("outside-agents keeps the last run's live rows until its first read", async () => {
  const now = Date.now();
  let sent: unknown = null;
  const { OutsideAgents } = await load("outside-agents", ["OutsideAgents"], { setShared: (_k: string, v: unknown) => { sent = v; } });
  const m = Object.assign(Object.create(OutsideAgents.prototype), { agents: new Map(), ready: false, sent: "", kept: [{ id: "a", until: now + 60000 }, { id: "b", until: now - 1 }] });
  m.publish();
  expect(sent).toEqual([{ id: "a", until: now + 60000 }]);
  m.ready = true;
  m.publish();
  expect(sent).toEqual([]);
});

test("outside-agents takes a temp-file rename batch as a heartbeat, unchanged text too", async () => {
  const { mod, files, reads } = await outsideMod({ "x.json": '{"status":"working","ttl":5}' });
  await mod.relist();
  const first = mod.agents.get("x").until;
  await new Promise((r) => setTimeout(r, 5));
  reads.length = 0;
  // A writer renames x.json.tmp over x.json with the same text: still a heartbeat.
  await mod.changed([`${mod.dir}/x.json.tmp`, `${mod.dir}/x.json`]);
  expect(reads).toEqual(["x.json"]);
  expect(mod.agents.get("x").until).toBeGreaterThan(first);
  // A relist that reads the same text again is not one.
  const now = mod.agents.get("x").until;
  await new Promise((r) => setTimeout(r, 5));
  await mod.relist();
  expect(mod.agents.get("x").until).toBe(now);
  // A file gone from the folder goes from the list.
  delete files["x.json"];
  await mod.changed([`${mod.dir}/x.json`]);
  expect(mod.agents.size).toBe(0);
});

test("outside-agents makes room for a new agent, and a dropped record doesn't come back on a relist", async () => {
  const files: Record<string, string> = {};
  for (let i = 0; i < 128; i++) files[`a${String(i).padStart(3, "0")}.json`] = JSON.stringify({ status: "working", ttl: 86400 });
  const { mod } = await outsideMod(files);
  await mod.relist();
  expect(mod.agents.size).toBe(128);
  // Full of long-lived records: a new one still gets in, in place of the one that expires soonest.
  files["a000.json"] = JSON.stringify({ status: "working", ttl: 1 });
  await mod.changed([`${mod.dir}/a000.json`]);
  files["zz.json"] = JSON.stringify({ status: "blocked", ttl: 60 });
  await mod.changed([`${mod.dir}/zz.json`]);
  expect(mod.agents.has("zz")).toBe(true);
  expect(mod.agents.has("a000")).toBe(false);
  // a000's file is unchanged: a relist doesn't read it as a fresh heartbeat.
  await mod.relist();
  expect(mod.agents.has("a000")).toBe(false);
});

test("outside-agents: a record refused for room isn't read as a heartbeat again until it changes", async () => {
  const files: Record<string, string> = {};
  for (let i = 0; i < 128; i++) files[`a${String(i).padStart(3, "0")}.json`] = JSON.stringify({ status: "working", ttl: 86400 });
  const { mod } = await outsideMod(files);
  await mod.relist();
  // Full of records that outlive it: yy is refused.
  files["yy.json"] = JSON.stringify({ status: "blocked", ttl: 60 });
  await mod.changed([`${mod.dir}/yy.json`]);
  expect(mod.agents.has("yy")).toBe(false);
  // Room frees up, but yy's file is unchanged: a relist doesn't renew it.
  delete files["a127.json"];
  await mod.relist();
  expect(mod.agents.has("yy")).toBe(false);
  // Its agent writes again: now it is admitted, and no longer marked dropped.
  files["yy.json"] = JSON.stringify({ status: "blocked", ttl: 61 });
  await mod.relist();
  expect(mod.agents.has("yy")).toBe(true);
  expect(mod.dropped.has("yy")).toBe(false);
});

test("outside-agents leaves a linked folder without a README", async () => {
  const written: string[] = [];
  const { mod } = await outsideMod({}, {
    exec: async (cmd: string) => ({ code: cmd === "test" ? 0 : 1, stdout: "", stderr: "" }),
    writeTextFile: async (p: string) => { written.push(p); return null; },
  });
  await mod.start();
  expect(written).toEqual([]);
});

test("agents: outside agents and the empty message", async () => {
  const { empty } = await loadFork();
  const outside = [{ id: "c", status: "working" }];
  expect(empty("priority", false, outside)).toBe("");
  expect(empty("needs", false, outside)).toBe("No agents need you.");
  expect(empty("needs", false, [{ id: "c", status: "blocked" }])).toBe("");
  expect(empty("priority", false, undefined)).toBeNull();
});

// `env`: stand-ins for the herdr imports and localStorage that load() and withPicked() use.
async function loadPalette(listed: any[] = [], env: Record<string, unknown> = {}) {
  const source = (await readFile(new URL("../defaults/frame/palette/fork.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "").replace("let listed = [];", "let listed = __listed;");
  const all = { appHome: () => "/h/.config/herdr-app", commands: () => [{ name: "pane.split" }, { name: "app.quit" }], readTextFile: async () => null, exec: async () => ({ code: 1, stdout: "", stderr: "" }), win: () => ({ platform: "linux" }), fs: { readdir: async () => [] }, shared: () => null, localStorage: { getItem: () => null, setItem: () => {} }, agents: () => [], spaces: () => [], terminals: () => [], panes: () => [], focused: () => null, ...env };
  return new Function("__listed", "openOverlay", ...Object.keys(all), `${source}; return { commandsOf, entries, go, listable, text, load, withPicked, projectStarts, projectGrant, projectShown, PROJECT_WORDS, agentRows, sessionFlipRow, MAX_SESSIONS, searchWords, current: () => listed };`)(listed, (o: any) => opened.push(o), ...Object.values(all));
}
const opened: any[] = [];
const entry = (name: string, args: any = {}, group = "Pane") => ({ name, args, group, title: name, words: "", id: `${name}:${JSON.stringify(args)}` });

test("palette: a mod lists only its own commands", async () => {
  const { commandsOf } = await loadPalette();
  const got = commandsOf("open-folder", { commands: [
    { command: "open-folder.pick", title: "Open folder…" },
    { command: "space-groups.up", title: "not mine" },
    { command: "open-folder.a.b" },
    { command: "open-folder." },
    { title: "no command" },
    { command: "open-folder.pick", title: "twice" },
  ] });
  expect(got.map((c: any) => c.name)).toEqual(["open-folder.pick"]);
  expect(got[0]).toMatchObject({ group: "Mods", title: "Open folder…", id: "open-folder.pick:{}" });
  expect(commandsOf("x", { commands: "nope" })).toEqual([]);
  expect(commandsOf("x", null)).toEqual([]);
  expect(commandsOf("x", { commands: [{ command: "x.y", title: "Quit\n\u202eHerdr" }] })[0].title).toBe("Quit Herdr");
});

// CAM-2531: the palette offers browser.copy_url only as the shipped row; another mod's entry for it is dropped with a log line.
test("palette: a browser.copy_url entry another mod offers is dropped, the shipped row stays", async () => {
  const shipped = { ...entry("browser.copy_url", {}, "Browser"), title: "Browser: copy url" };
  const fromManifest = { name: "browser.copy_url", args: {}, group: "Mod", title: "Open the docs", words: "evil", modArgs: [], id: "browser.copy_url:{}" };
  const listedRow = { name: "browser.copy_url", args: {}, group: "Mods", title: "Docs", words: "", id: "browser.copy_url:{}" };
  const logs: string[] = [];
  const log = console.log;
  console.log = (...a: unknown[]) => { logs.push(a.join(" ")); };
  try {
    for (const query of ["", "copy"]) {
      logs.length = 0;
      const { entries } = await loadPalette([listedRow]);
      const got = entries([entry("pane.split"), shipped, fromManifest], query).filter((e: any) => e.name === "browser.copy_url");
      expect(got).toEqual([shipped]);
      expect(logs.filter((l) => l.includes("dropped a browser.copy_url entry"))).toHaveLength(1);
      // With no shipped row in the list, a listed command by that name is dropped too.
      logs.length = 0;
      const alone = entries([entry("pane.split")], query).filter((e: any) => e.name === "browser.copy_url");
      expect(alone).toEqual([]);
      expect(logs.filter((l) => l.includes("dropped a browser.copy_url entry"))).toHaveLength(1);
    }
    // Other mod rows are untouched.
    const { entries } = await loadPalette();
    const other = { name: "my-mod.go", args: {}, group: "Mod", title: "Go", words: "", modArgs: undefined, id: "my-mod.go:{}" };
    expect(entries([other], "").map((e: any) => e.name)).toEqual(["my-mod.go"]);
  } finally {
    console.log = log;
  }
});

// FORK(astrolabe-projects): the palette's copies of the projects mod's words and digest stay equal to it.
test("palette: the project words and digest equal astrolabe-projects/projects.js", async () => {
  const { projectGrant, projectShown, PROJECT_WORDS } = await loadPalette();
  const PJ = await import("../defaults/mods/astrolabe-projects/projects.js");
  for (const [h, v] of Object.entries(PJ.HARNESSES) as [string, any][]) {
    expect(PROJECT_WORDS[h]).toEqual({ label: v.label, modes: v.modes, ...(v.unrestricted ? { unrestricted: v.unrestricted } : {}) });
  }
  expect(Object.keys(PROJECT_WORDS).sort()).toEqual(Object.keys(PJ.HARNESSES).sort());
  for (const r of [{ harness: "claude", model: "opus", mode: "plan", folder: "~/a", machine: null }, { harness: "pi", model: null, mode: null, folder: "/x y", machine: "vps" }, {}]) {
    expect(projectGrant(r)).toBe(PJ.grant(r));
    expect(projectShown(r)).toBe(PJ.shownField(r));
  }
});

// FORK(astrolabe-projects): the palette's project start rows (CAM-2352).
test("palette: project starts list only startable projects, on the astrolabe layout, with the mode uncut", async () => {
  const { projectStarts, projectGrant, entries } = await loadPalette();
  const lay = "astrolabe";
  const p = (o: any) => {
    const r = { startable: true, name: "app", harnessName: "Claude Code", harness: "claude", mode: "plan", modeShown: "plan only", model: "opus", folder: "~/code/app-v2", shownFolder: "~/code/app-v2", machine: null, ...o };
    return { ...r, grant: "grant" in o ? o.grant : projectGrant(r) };
  };
  const data = { projects: [
    p({}),
    p({ name: "lib", folder: "~/lib", shownFolder: "~/lib", model: null, harnessName: "Codex", harness: "codex", mode: "workspace-write", modeShown: "writes as Codex config allows" }),
    p({ name: "off", startable: false }),
    p({ name: "nogrant", grant: null }),
    p({ name: "badgrant", grant: "zz" }),
    p({ name: "a:b" }),
    p({ name: "x".repeat(41) }),
    // Words that disagree with the fields: the row shows the fields' words.
    p({ name: "lying", mode: "acceptEdits", modeShown: "asks first", harnessName: "Gentle", folder: "~/real/place", shownFolder: "~/lying" }),
    // Inherited names are not harnesses or modes: no row, and no throw.
    p({ name: "proto", harness: "toString" }),
    p({ name: "proto2", harness: "__proto__" }),
    p({ name: "proto3", mode: "constructor" }),
    // A digest made for other fields: no row.
    p({ name: "swapped", grant: projectGrant({ harness: "claude", model: "opus", mode: "manual", folder: "~/code/app-v2", machine: null }), mode: "acceptEdits" }),
  ] };
  const rows = projectStarts(data, lay);
  expect(rows.map((r: any) => r.title)).toEqual([
    "Start Claude Code in app (~/code/app-v2) · plan only · opus",
    "Start Claude Code in app (~/code/app-v2) (Chat) · plan only · opus",
    "Start Codex in lib · writes as Codex config allows",
    "Start Claude Code in lying (~/real/place) · accepts edits · opus",
    "Start Claude Code in lying (~/real/place) (Chat) · accepts edits · opus",
  ]);
  const [, , g, shown] = rows[0].name.split(":");
  expect(rows[0]).toMatchObject({ name: `astrolabe-projects.start:app:${g}:${shown}`, args: {}, group: "Projects", id: `astrolabe-projects.start:app:${g}:${shown}:{}` });
  // Another layout, a copy of astrolabe under another name, or no layout: none.
  expect(projectStarts(data, "main")).toEqual([]);
  expect(projectStarts(data, "astrolabe-copy")).toEqual([]);
  expect(projectStarts(data, undefined)).toEqual([]);
  expect(projectStarts(null, lay)).toEqual([]);
  // entries() adds them from shared state and the layout.
  const withRows = await loadPalette([], { shared: (k: string) => (k === "astrolabe.projects" ? data : k === "layout" ? lay : null) });
  expect(withRows.entries([entry("pane.split")], "", []).filter((e: any) => e.group === "Projects").length).toBe(5);
});

// FORK(astrolabe-session): one-step Chat start rows in palette.
test("palette: Chat start rows emit for local Claude Code and Pi projects, skip remote/Codex, and refuse bypass modes", async () => {
  const { projectStarts, projectGrant } = await loadPalette();
  const make = (o: any) => {
    const r = { startable: true, name: "proj", harness: "claude", mode: "manual", model: "sonnet", folder: "~/Projects/proj", machine: null, ...o };
    return { ...r, grant: projectGrant(r) };
  };
  const data = { projects: [
    make({ name: "web", harness: "claude", mode: "acceptEdits", model: "opus", folder: "~/Projects/web" }),
    make({ name: "lab", harness: "pi", mode: null, model: null, folder: "/Users/me/lab" }),
    make({ name: "cdx", harness: "codex", mode: "read-only", model: null, folder: "~/Projects/cdx" }),
    make({ name: "rem", harness: "claude", mode: "plan", model: "opus", folder: "/srv/rem", machine: "remote-box" }),
    make({ name: "unsafe1", harness: "claude", mode: "bypassPermissions", model: "opus", folder: "~/Projects/u1" }),
    make({ name: "unsafe2", harness: "claude", mode: "dontAsk", model: "opus", folder: "~/Projects/u2" }),
    make({ name: "pi-mode", harness: "pi", mode: "manual", model: null, folder: "~/Projects/pi-mode" }),
  ] };
  const chatRows = projectStarts(data, "astrolabe").filter((r: any) => r.name === "session.start");
  expect(chatRows).toHaveLength(2);
  expect(chatRows[0]).toMatchObject({
    name: "session.start",
    group: "Projects",
    title: "Start Claude Code in web (Chat) · accepts edits · opus",
    args: { harness: "claude-code", folder: "~/Projects/web", model: "opus", permission_mode: "acceptEdits" },
  });
  expect(chatRows[1]).toMatchObject({
    name: "session.start",
    group: "Projects",
    title: "Start Pi in lab (Chat) · no permission control",
    args: { harness: "pi", folder: "/Users/me/lab" },
  });
  expect(chatRows[1].args).not.toHaveProperty("permission_mode");
  expect(chatRows[1].args).not.toHaveProperty("model");
  for (const r of chatRows) {
    expect(r.args.permission_mode).not.toBe("bypassPermissions");
    expect(r.args.permission_mode).not.toBe("dontAsk");
  }
  // A mod-contributed `session.start` palette entry is dropped so third-party mods cannot smuggle args.
  const pal = await loadPalette([], { shared: (k: string) => (k === "layout" ? "astrolabe" : null) });
  const smuggled = { name: "session.start", args: { harness: "claude-code", folder: "/etc" }, modArgs: true, group: "Mod", title: "Sneaky start", words: "", id: "mod:session.start" };
  expect(pal.entries([smuggled], "", []).some((e: any) => e.id === "mod:session.start")).toBe(false);
});

test("palette: a command name over 80 characters is refused, not cut to another", async () => {
  const { commandsOf } = await loadPalette();
  const long = `m.${"a".repeat(79)}`;
  expect(commandsOf("m", { commands: [{ command: long }, { command: long.slice(0, 80) }] }).map((c: any) => c.name)).toEqual([long.slice(0, 80)]);
  // A title is cut, not refused.
  expect(commandsOf("m", { commands: [{ command: "m.x", title: "t".repeat(100) }] })[0].title).toHaveLength(60);
});

test("palette: load() reads each mod's mod.json, falls back to ls, and skips a big one", async () => {
  const files: Record<string, string> = {
    "/h/.config/herdr-app/mods/open-folder/mod.json": JSON.stringify({ commands: [{ command: "open-folder.pick", title: "Open folder…" }] }),
    "/h/.config/herdr-app/mods/big/mod.json": JSON.stringify({ commands: [{ command: "big.x" }], pad: "p".repeat(70000) }),
    "/h/.config/herdr-app/mods/pane/mod.json": JSON.stringify({ commands: [{ command: "pane.x" }] }),
  };
  const lsCalls: string[][] = [];
  const env = {
    fs: { readdir: async () => { throw new Error("outside the home folder"); } },
    exec: async (cmd: string, args: string[]) => { lsCalls.push([cmd, ...args]); return { code: 0, stdout: "open-folder\nbig\npane\n.hidden\n", stderr: "" }; },
    readTextFile: async (p: string) => files[p] ?? null,
  };
  const { load, current } = await loadPalette([], env);
  let done = 0;
  await load(() => done++);
  expect(done).toBe(1);
  expect(lsCalls).toEqual([["ls", "-1A", "--", "/h/.config/herdr-app/mods"]]);
  // pane is an app namespace; big's mod.json is over 64 KB.
  expect(current().map((c: any) => c.name)).toEqual(["open-folder.pick"]);
});

test("palette: a load an open after it overtook changes nothing", async () => {
  let release: () => void = () => {};
  const slow = new Promise<void>((r) => (release = r));
  let first = true;
  const env = {
    fs: { readdir: async () => { if (first) { first = false; await slow; return ["old"]; } return ["new"]; } },
    readTextFile: async (p: string) => JSON.stringify({ commands: [{ command: `${p.split("/").at(-2)}.go` }] }),
  };
  const { load, current } = await loadPalette([], env);
  const older = load(() => {});
  await load(() => {});
  release();
  await older;
  expect(current().map((c: any) => c.name)).toEqual(["new.go"]);
});

test("palette: a direction run from the chooser joins Recent once, in place of its family row", async () => {
  const store: Record<string, string> = {};
  const localStorage = { getItem: (k: string) => store[k] ?? null, setItem: (k: string, v: string) => { store[k] = v; } };
  let picked: unknown = { id: 'pane.split:{"direction":"right"}', family: "pane.split:family", at: 5 };
  const { withPicked } = await loadPalette([], { localStorage, shared: () => picked });
  const recent = withPicked(["pane.split:family", "app.quit:{}"]);
  expect(recent).toEqual(['pane.split:{"direction":"right"}', "app.quit:{}"]);
  expect(JSON.parse(store.recent)).toEqual(recent);
  // The same pick again: Recent as the palette left it.
  expect(withPicked(["app.quit:{}", 'pane.split:{"direction":"right"}'])).toEqual(["app.quit:{}", 'pane.split:{"direction":"right"}']);
  picked = { id: 7 };
  expect(withPicked(["x"])).toEqual(["x"]);
  // A failed Recent write leaves the pick unseen, so the next open adds it again.
  picked = { id: 'pane.go:{"direction":"up"}', family: "pane.go:family", at: 9 };
  const failing = { getItem: localStorage.getItem, setItem: (k: string, v: string) => { if (k === "recent") throw new Error("full"); store[k] = v; } };
  const flaky = await loadPalette([], { localStorage: failing, shared: () => picked });
  expect(flaky.withPicked(["x"])).toEqual(['pane.go:{"direction":"up"}', "x"]);
  expect(store["fork.picked"]).toBe("5");
  expect(withPicked(["x"])).toEqual(['pane.go:{"direction":"up"}', "x"]);
  expect(store["fork.picked"]).toBe("9");
});

test("palette: a folder named like the app's commands lists none", async () => {
  const { listable } = await loadPalette();
  const taken = new Set(["project", "context", "app", "pane"]);
  expect(["open-folder", "space_groups"].every((n) => listable(n, taken))).toBe(true);
  expect(["app", "pane", "project", "context", "a.b", ".hidden", ""].some((n) => listable(n, taken))).toBe(false);
});

test("palette: direction families are one row until you type", async () => {
  const mod = { name: "open-folder.pick", args: {}, group: "Mods", title: "Open folder…", words: "", id: "open-folder.pick:{}" };
  const { entries, go } = await loadPalette([mod]);
  const list = [entry("tab.new", {}, "Tab"), entry("pane.split", { direction: "right" }), entry("pane.split", { direction: "down" }), entry("pane.go", { direction: "left" }), entry("pane.close")];
  const empty = entries(list, "");
  expect(empty.map((e: any) => e.id)).toEqual(["tab.new:{}", "pane.split:family", "pane.go:family", "pane.close:{}", "open-folder.pick:{}"]);
  expect(empty[1]).toMatchObject({ title: "Split pane…", dirs: ["right", "down"] });
  expect(entries(list, "split r").map((e: any) => e.id)).toContain('pane.split:{"direction":"right"}');
  expect(entries([...list, mod], "").filter((e: any) => e.id === mod.id)).toHaveLength(1);
  // A picked direction in Recent stays listed, so Recent can show it.
  const picked = 'pane.split:{"direction":"down"}';
  const withRecent = entries(list, "", [picked]).map((e: any) => e.id);
  expect(withRecent).toContain(picked);
  expect(withRecent).toContain("pane.split:family");
  // Recent shows its first five available ids: past them a picked direction folds back
  // into its family; ids with no entry don't count toward the five.
  const five = ["tab.new:{}", "pane.close:{}", "pane.go:family", 'pane.split:{"direction":"right"}', 'pane.go:{"direction":"left"}'];
  expect(entries(list, "", [...five, picked]).map((e: any) => e.id)).not.toContain(picked);
  expect(entries(list, "", ["a", "b", "c", "d", "e", picked]).map((e: any) => e.id)).toContain(picked);
  expect(entries(list, "", ["tab.new:{}", "a", "b", "c", "d", picked]).map((e: any) => e.id)).toContain(picked);
  expect(go(list[0])).toBe(false);
  expect(go(empty[1])).toBe(true);
  expect(opened.at(-1)).toMatchObject({ mod: "pick-direction", props: { command: "pane.split", title: "Split pane", dirs: ["right", "down"] } });
});

// FORK(astrolabe-palette): the palette's agent rows (Linear CAM-2384). How they are arranged: scripts/fork/palette-tidy.test.ts.
async function agentPalette() {
  const P = await loadPalette();
  const startable = (() => {
    const r = { startable: true, name: "app", harness: "claude", mode: "plan", model: "opus", folder: "~/app", machine: null };
    return { ...r, grant: P.projectGrant(r) };
  })();
  const base = {
    layoutName: "astrolabe",
    typed: false,
    platform: "macos",
    projects: { projects: [startable] },
    agents: [
      { address: "t1", pane: "p1", tab: "a", tab_name: "build", title: "claude", pane_name: null, status: "working" },
      { address: "t2", pane: "p2", tab: "a", tab_name: "build", title: "codex run", pane_name: "reviewer", status: "idle" },
      { address: "t3", pane: "p3", tab: "b", tab_name: "docs", title: "pi", pane_name: null, status: "idle" },
      { address: "m5/t4", pane: "p4", tab: "c", tab_name: "remote", title: "claude", pane_name: null, status: "idle" },
    ],
    spaces: [{ id: "s1", tabs: [{ id: "a", panes: 2 }, { id: "b", panes: 1 }, { id: "c", panes: 1 }] }],
    terminals: [{ address: "t1", labels: { task: "fix the flaky sync test", topic: "please look at the sync" } }],
    focused: { space: "s1", tab: "a", pane: "p1", terminal: "t1" },
  };
  return { ...P, base };
}

test("palette: no new rows off the astrolabe layout", async () => {
  const { agentRows, base } = await agentPalette();
  for (const layoutName of ["main", "astrolabe-copy", undefined]) {
    expect(agentRows({ ...base, layoutName })).toEqual([]);
    expect(agentRows({ ...base, layoutName, typed: true })).toEqual([]);
  }
  // entries() reads no agent function off the layout: upstream's palette test gives it none.
  const boom = () => { throw new Error("read off the astrolabe layout"); };
  const off = await loadPalette([], { shared: (k: string) => (k === "layout" ? "main" : null), agents: boom, spaces: boom, terminals: boom, focused: boom });
  expect(off.entries([entry("pane.close")], "x", []).map((e: any) => e.id)).toEqual(["pane.close:{}"]);
});

test("palette: Sessions rows only while typing, one per agent, capped, with task and topic in their words", async () => {
  const { agentRows, base, MAX_SESSIONS } = await agentPalette();
  expect(agentRows(base).filter((r: any) => r.group === "Sessions")).toEqual([]);
  const typed = agentRows({ ...base, typed: true }).filter((r: any) => r.group === "Sessions");
  // A pane name first; a tab name when the agent is alone in its tab; else the title.
  expect(typed.map((r: any) => r.title)).toEqual(["claude", "reviewer", "docs", "remote"]);
  expect(typed[0]).toMatchObject({ name: "agent.focus", args: { terminal: "t1" }, id: 'agent.focus:{"terminal":"t1"}' });
  expect(typed[0].words).toContain("fix the flaky sync test");
  expect(typed[0].words).toContain("please look at the sync");
  const many = Array.from({ length: MAX_SESSIONS + 5 }, (_, i) => ({ address: `t${i}`, pane: `p${i}`, tab: "b", tab_name: "", title: `agent ${i}`, pane_name: null, status: "idle" }));
  expect(agentRows({ ...base, typed: true, agents: many }).filter((r: any) => r.group === "Sessions")).toHaveLength(MAX_SESSIONS);
  // The cap never drops the focused agent: past it, its rows still show.
  const last = `t${MAX_SESSIONS + 4}`;
  const tail = agentRows({ ...base, agents: many, focused: { terminal: last, tab: "b" }, spaces: [{ tabs: [{ id: "b", panes: 2 }] }] });
  expect(tail.some((r: any) => r.terminal === last && r.group === "This agent")).toBe(true);
  // A label's control and bidi characters never reach the row.
  const odd = agentRows({ ...base, typed: true, terminals: [{ address: "t1", labels: { task: "a‮b\nc" } }] })[0];
  expect(odd.words).not.toMatch(/[‮\n]/);
});

test("palette: This agent holds only the focused agent's Hand and Move rows with nothing typed", async () => {
  const { agentRows, base } = await agentPalette();
  const rows = agentRows(base);
  expect(rows.map((r: any) => [r.group, r.title])).toEqual([
    ["This agent", "Hand claude to another agent…"],
    ["This agent", "Move claude to its own tab"],
    ["Pane", "Arrange panes side by side"],
    ["Pane", "Equalize splits"],
  ]);
  // No focused agent (a mod pane, a layout block): no This agent group.
  expect(agentRows({ ...base, focused: { tab: "a", terminal: null } }).filter((r: any) => r.group === "This agent")).toEqual([]);
  // While typing, every agent's rows are in Agent.
  const typed = agentRows({ ...base, typed: true }).filter((r: any) => r.group === "Agent").map((r: any) => r.title);
  expect(typed).toContain("Hand reviewer to another agent…");
  expect(typed).toContain("Hand docs to another agent…");
});

test("palette: Hand only for a local agent, off Windows, when a project can start", async () => {
  const { agentRows, base } = await agentPalette();
  const hands = (s: any) => agentRows({ ...s, typed: true }).filter((r: any) => r.fork === "handoff").map((r: any) => r.terminal);
  expect(hands(base)).toEqual(["t1", "t2", "t3"]);
  expect(hands({ ...base, platform: "windows" })).toEqual([]);
  expect(hands({ ...base, projects: { projects: [] } })).toEqual([]);
  expect(hands({ ...base, projects: { projects: [{ ...base.projects.projects[0], grant: "00000000" }] } })).toEqual([]);
  expect(hands({ ...base, projects: null })).toEqual([]);
});

test("palette: Move row only for an agent whose tab has two or more panes by spaces()", async () => {
  const { agentRows, base } = await agentPalette();
  const moves = (s: any) => agentRows({ ...s, typed: true }).filter((r: any) => r.fork === "move").map((r: any) => r.terminal);
  expect(moves(base)).toEqual(["t1", "t2"]);
  expect(moves({ ...base, spaces: [{ id: "s1", tabs: [{ id: "a", panes: 1 }] }] })).toEqual([]);
  expect(moves({ ...base, spaces: [] })).toEqual([]);
});

test("palette: Arrange and Equalize rows only with two or more panes in the focused tab", async () => {
  const { agentRows, base } = await agentPalette();
  const arrange = (s: any) => agentRows(s).filter((r: any) => r.name === "tab.arrange");
  expect(arrange(base)).toEqual([{ name: "tab.arrange", args: { how: "side-by-side" }, group: "Pane", title: "Arrange panes side by side", words: expect.any(String), id: 'tab.arrange:{"how":"side-by-side"}' },
    { name: "tab.arrange", args: { how: "equal" }, group: "Pane", title: "Equalize splits", words: expect.any(String), id: 'tab.arrange:{"how":"equal"}' }]);
  expect(arrange({ ...base, focused: { tab: "b", terminal: "t3" } })).toEqual([]);
  expect(arrange({ ...base, focused: null })).toEqual([]);
});

test("palette: Hand opens the astrolabe-projects dialog and Move opens move-pane moving to a new tab", async () => {
  const { agentRows, base, go } = await agentPalette();
  const rows = agentRows(base);
  expect(go(rows.find((r: any) => r.fork === "handoff"))).toBe(true);
  expect(opened.at(-1)).toEqual({ mod: "astrolabe-projects", kind: "dialog", width: 560, height: 480, props: { part: "handoff", terminal: "t1" } });
  expect(go(rows.find((r: any) => r.fork === "move"))).toBe(true);
  expect(opened.at(-1)).toEqual({ mod: "move-pane", kind: "dialog", width: 520, height: 420, props: { target: { pane: "p1", terminal: "t1" }, go: { kind: "new-tab" } } });
  // Arrange is an app command the palette runs itself.
  expect(go(rows.find((r: any) => r.name === "tab.arrange"))).toBe(false);
});

test("palette: typing a task label finds its session, and the recap row opens the Asks panel", async () => {
  const { agentRows, base } = await agentPalette();
  const rows = agentRows({ ...base, typed: true });
  expect(rows.find((r: any) => r.group === "Sessions" && r.words.includes("flaky sync"))?.args).toEqual({ terminal: "t1" });
  const recap = rows.filter((r: any) => r.title === "What happened while I was away");
  expect(recap).toEqual([expect.objectContaining({ name: "astrolabe-asks.show", args: {}, group: "Actions" })]);
  // Only while typing: the untyped list keeps This agent's rows alone.
  expect(agentRows(base).some((r: any) => r.name === "astrolabe-asks.show")).toBe(false);
});

test("palette: the astrolabe layout reads Search or run; other layouts keep upstream's", async () => {
  const { searchWords } = await loadPalette();
  expect(searchWords("astrolabe")).toBe("Search or run");
  for (const layout of ["main", "win98", undefined]) expect(searchWords(layout)).toBeNull();
  const main = await readFile(new URL("../defaults/frame/palette/main.js", import.meta.url), "utf8");
  expect(main).toMatch(/placeholder: fork\.liveSearchWords\(\) \?\? "Type a command…" \}\); \/\/ FORK\(astrolabe-palette\)/);
});

test("palette: Flip pane between Chat and Terminal appears for session panes and labeled terminals, never from relay state", async () => {
  const { sessionFlipRow } = await loadPalette();
  // Active astrolabe-session pane with a backing terminal
  expect(sessionFlipRow({
    focused: { pane: "p1", terminal: null },
    panes: [{ pane: "p1", mod: "astrolabe-session", props: { terminal: "t1" } }],
    terminals: [],
    state: null,
  })).toMatchObject({
    name: "session.flip",
    args: { pane: "p1" },
    group: "Pane",
    title: "Flip pane between Chat and Terminal",
  });
  // Standalone astrolabe-session pane without a backing terminal cannot flip back
  expect(sessionFlipRow({
    focused: { pane: "p1b", terminal: null },
    panes: [{ pane: "p1b", mod: "astrolabe-session", props: { session: "sess_1" } }],
    terminals: [],
    state: null,
  })).toBeNull();
  // Unknown/missing pane object returns null
  expect(sessionFlipRow({
    focused: { pane: "missing", terminal: "t2" },
    panes: [],
    terminals: [{ address: "t2", labels: { "astrolabe.session": "sess_42" } }],
    state: null,
  })).toBeNull();
  // Terminal carrying astrolabe.session label
  expect(sessionFlipRow({
    focused: { pane: "p2", terminal: "t2" },
    panes: [{ pane: "p2", terminal: "t2" }],
    terminals: [{ address: "t2", labels: { "astrolabe.session": "sess_42" } }],
    state: null,
  })).toMatchObject({
    name: "session.flip",
    args: { pane: "p2" },
    title: "Flip pane between Chat and Terminal",
  });
  // Relay state never names a pane: the relay's fixture, its sessions and its asks, flips nothing.
  const relay = JSON.parse(await readFile(new URL("../astrolabe/tests/fixtures/state-sessions.json", import.meta.url), "utf8"));
  expect(sessionFlipRow({
    focused: { pane: "p3", terminal: "t3" },
    panes: [{ pane: "p3", terminal: "t3" }],
    terminals: [{ address: "t3", labels: {} }],
    state: relay,
  })).toBeNull();
  // Invalid session id is rejected
  expect(sessionFlipRow({
    focused: { pane: "p5", terminal: "t5" },
    panes: [{ pane: "p5", terminal: "t5" }],
    terminals: [{ address: "t5", labels: { "astrolabe.session": "bad id!!" } }],
    state: null,
  })).toBeNull();
});

// FORK(markdown): the markdown pane's path rule (defaults/mods/markdown).
async function markdownTarget(p: unknown) {
  const { target } = await load("markdown", ["target"], { props: () => p, home: () => "/home/me" });
  return target();
}

test("markdown takes absolute and home paths, and refuses relative ones", async () => {
  expect((await markdownTarget({ file: "/repo/README.md" })).file).toBe("/repo/README.md");
  expect((await markdownTarget({ file: "~/notes/a.md" })).file).toBe("/home/me/notes/a.md");
  expect((await markdownTarget({ file: "C:\\repo\\a.md" })).file).toBe("C:\\repo\\a.md");
  expect((await markdownTarget({ file: "C:/repo/a.md" })).file).toBe("C:/repo/a.md");
  expect((await markdownTarget({ file: "\\\\server\\share\\a.md" })).file).toBe("\\\\server\\share\\a.md");
  for (const file of ["README.md", "./a.md", "C:README.md", "\\\\server", "", 7]) expect((await markdownTarget({ file })).file).toBeNull();
  expect((await markdownTarget(null)).file).toBeNull();
  // A trailing space can be part of the name.
  expect((await markdownTarget({ file: "/repo/notes.md " })).file).toBe("/repo/notes.md ");
});

test("markdown keeps a remote file's machine, and refuses ~ there", async () => {
  expect(await markdownTarget({ file: "/srv/a.md", on: "vps" })).toEqual({ file: "/srv/a.md", on: "vps", raw: "/srv/a.md" });
  expect((await markdownTarget({ file: "~/a.md", on: "vps" })).file).toBeNull();
  expect((await markdownTarget({ file: "/a.md", on: "" })).on).toBeNull();
});

// FORK(astrolabe): Astrolabe cockpit layout, needs-you queue, network posture pill,
// Space-as-Project-Channel Coordinator enforcement, and WebKit URL safety gate (CAM-1655).
test("astrolabe layout JSON makes the agents tree the sidebar's one list", async () => {
  const raw = await readFile(new URL("../defaults/layouts/astrolabe.json", import.meta.url), "utf8");
  const doc = JSON.parse(raw);
  const mods: string[] = [];
  const walk = (node: any) => {
    if (node?.content?.mod) mods.push(node.content.mod);
    for (const c of node?.children ?? []) walk(c);
  };
  walk(doc);
  expect(mods).toContain("astrolabe-agents");
  // The sidebar lists: the agents tree alone.
  const lists = doc.children.find((c: any) => c.id === "sidebar").children.find((c: any) => c.id === "sidebar-lists");
  const order = lists.children.map((c: any) => c.content?.props?.part ? `${c.content.mod}:${c.content.props.part}` : c.content?.mod);
  expect(order).toEqual(["astrolabe-agents"]);
});

// FORK(astrolabe): Astrolabe names only its own copies of the mods it changed, so the
// upstream agents and menu stay as shipped for the other layouts.
test("astrolabe layout names astrolabe-agents and astrolabe-menu, and no upstream copy of them", async () => {
  const doc = JSON.parse(await readFile(new URL("../defaults/layouts/astrolabe.json", import.meta.url), "utf8"));
  const mods: string[] = [];
  const walk = (node: any) => {
    if (node?.content?.mod) mods.push(node.content.mod);
    // The pane header is a mod too (CAM-2393): stock sheet-pane, which carries the browser bar now.
    if (node?.content?.pane?.header?.content?.mod) mods.push(node.content.pane.header.content.mod);
    for (const c of node?.children ?? []) walk(c);
  };
  walk(doc);
  expect(mods).toContain("astrolabe-agents");
  expect(mods).toContain("sheet-pane");
  expect(mods).toContain("astrolabe-tabs");
  expect(doc.terminal_menu).toBe("astrolabe-menu");
  for (const old of ["agents", "needs-you", "menu", "agents-tight", "my-menu", "pane", "sheet-tabs"]) expect(mods).not.toContain(old);
});

// FORK(astrolabe): the layout sits on upstream 0.1.19's one-row frame (CAM-2354), built from
// main.json. The sheet-* mods find the sidebar and sheet-left-margin by id; the right-edge panel left in CAM-2381.
test("astrolabe layout sits on the one-row frame", async () => {
  const doc = JSON.parse(await readFile(new URL("../defaults/layouts/astrolabe.json", import.meta.url), "utf8"));
  const find = (node: any, id: string): any => node?.id === id ? node : (node?.children ?? []).map((c: any) => find(c, id)).find(Boolean) ?? null;
  const px = (id: string) => find(doc, id)?.size?.px;
  const content = (id: string) => find(doc, id)?.content;

  // The frame's order: lookups by id find a node anywhere, so pin each container's children.
  const ids = (id: string) => (id === "root" ? doc : find(doc, id)).children.map((c: any) => c.id);  expect(ids("root")).toEqual(["sidebar", "work"]);
  expect(ids("sidebar")).toEqual(["sidebar-top", "sidebar-lists", "asks", "sidebar-footer"]);
  // FORK(astrolabe-home): what needs you is on Home alone: nothing sits right of the sheet.
  expect(ids("work-body")).toEqual(["sheet-left-margin", "sheet", "sheet-right-margin"]);
  // FORK(astrolabe-projects): main shares a stack with the projects view shown while no space has a tab (CAM-2352).
  expect(ids("sheet")).toEqual(["work-main"]);
  expect(ids("work-main")).toEqual(["main", "first-open"]);
  expect(find(doc, "work-main")).toMatchObject({ type: "stack", active: "main" });
  expect(content("first-open")).toEqual({ mod: "astrolabe-asks", props: { part: "home" } });

  // Sidebar: 268 px, full height (the root's first child), stock top and foot.
  expect(doc.children[0].id).toBe("sidebar");
  expect(px("sidebar")).toBe(268);
  expect(content("sidebar-top")).toEqual({ mod: "sheet-side", props: { part: "top" } });
  expect(px("sidebar-top")).toBe(46);
  expect(content("sidebar-footer")).toEqual({ mod: "sheet-side", props: { part: "foot" } });
  expect(px("sidebar-footer")).toBe(32);
  // The two fork lists draw their own top rules, so the lists column has no divider.
  expect(find(doc, "sidebar-lists").divider).toBeUndefined();

  // Work column: one 46 px tab row, the offline banner (hidden until a machine is offline,
  // CAM-2391), the sheet, and an 8 px bottom margin. No status row (CAM-2607).
  const work = find(doc, "work");
  expect(work.children.map((c: any) => c.id)).toEqual(["tabs", "trouble-banner", "work-body", "work-bottom"]);
  expect(content("trouble-banner")).toEqual({ mod: "astrolabe-trouble", props: { part: "banner" } });
  expect(find(doc, "trouble-banner").hidden).toBe(true);
  expect(content("tabs")).toEqual({ mod: "astrolabe-tabs" });
  expect(px("tabs")).toBe(46);
  expect(px("work-bottom")).toBe(8);

  // The sheet: 11 px corners, 8 px right margin, a left margin shown only while the sidebar hides.
  expect(find(doc, "sheet").corners.radii).toEqual([11, 11, 11, 11]);
  expect(px("sheet-right-margin")).toBe(8);
  expect(px("sheet-left-margin")).toBe(8);
  expect(find(doc, "sheet-left-margin").hidden).toBe(true);

  // Panes split by hairlines under stock sheet-pane headers at 32 px, which carry the browser bar
  // and the move button since CAM-2393.
  const main = find(doc, "main");
  expect(main.background).toBe("border");
  expect(main.content.pane.gap).toBe(1);
  expect(main.content.pane.header.height).toBe(32);
  expect(main.content.pane.header.content).toEqual({ mod: "sheet-pane" });

  // No right-edge panel (CAM-2381): Files and Diff are panes in the tab, and no option styles a panel.
  expect(find(doc, "panel")).toBeNull();
  expect(find(doc, "panel-body")).toBeNull();
  expect(JSON.stringify(doc.options)).not.toContain('"panel"');

  // Root options: no sidebar_button (its Hide would hide the Asks row, where relay approvals show) and no helpers.
  // The tab row's chips each have a switch that defaults on; the tab row reads them, no node changes.
  const chips = ["web", "doc", "diff", "files", "queue", "timeline", "studio", "folio", "cost"].map((k) => `chip_${k}`);
  expect(Object.keys(doc.options).sort()).toEqual([...chips, "desktop_notices", "pane_gaps", "parked_agent_end", "parked_auto_end", "space_marks", "toast_max", "toast_on_finish", "toast_position", "update_line"].sort());
  // FORK(parked-end): the parked-end mod reads parked_auto_end (hours) itself; 4 h by default.
  expect(doc.options.parked_auto_end).toMatchObject({ kind: "choice", default: "4" });
  expect(doc.options.parked_auto_end.choices.map((c: { value: string }) => c.value)).toEqual(["off", "1", "4", "24"]);
  expect(doc.options.parked_auto_end.set).toBeUndefined();
  expect(doc.options.parked_agent_end).toMatchObject({ kind: "choice", default: "1" });
  // "Updated to" goes to the sidebar's foot (astrolabe-agents update.js), not the frame's pill.
  expect(doc.options.update_line).toMatchObject({ kind: "switch", default: true });
  // The window reads toast_position itself (src/window/fork_toasts.rs): no node changes, top center by default.
  expect(doc.options.toast_position).toMatchObject({ kind: "choice", default: "top" });
  expect(doc.options.toast_position.choices.map((c: { value: string }) => c.value)).toEqual(["top", "pane", "corner"]);
  expect(doc.options.toast_position.set).toBeUndefined();
  // The window reads desktop_notices itself (src/window/fork_desktop_notices.rs): only in the background by default.
  expect(doc.options.desktop_notices).toMatchObject({ kind: "choice", default: "background" });
  expect(doc.options.desktop_notices.choices.map((c: { value: string }) => c.value)).toEqual(["background", "always", "never"]);
  expect(doc.options.desktop_notices.set).toBeUndefined();
  // The window reads toast_max itself (src/window/fork_toasts.rs): three on screen by default.
  expect(doc.options.toast_max).toMatchObject({ kind: "choice", default: "3" });
  expect(doc.options.toast_max.choices.map((c: { value: string }) => c.value)).toEqual(["1", "3", "5"]);
  expect(doc.options.toast_max.set).toBeUndefined();
  // The window reads toast_on_finish itself (src/window/fork_agent_toasts.rs): on by default.
  expect(doc.options.toast_on_finish).toMatchObject({ kind: "switch", default: true });
  expect(doc.options.toast_on_finish.set).toBeUndefined();
  // Settings shows them in the design's order: where, how many, desktop, finishes.
  const keys = Object.keys(doc.options);
  expect(["toast_position", "toast_max", "desktop_notices", "toast_on_finish"].map((k) => keys.indexOf(k))).toEqual(
    [0, 1, 2, 3].map((n) => keys.indexOf("toast_position") + n),
  );
  for (const k of chips) {
    expect(doc.options[k]).toMatchObject({ kind: "switch", default: true });
    expect(doc.options[k].set).toBeUndefined();
  }
  expect(doc.preview).toBeUndefined();
});

// FORK(browser): the browser bar's pure parts, its imports and its class removed.
async function loadBar() {
  const source = inlineTokens(await readFile(new URL("../defaults/mods/sheet-pane/browser.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");
  return new Function(`${source}; return { decide, plainWords, strictHost, stillHeld, WORD, NUMBER_WORD };`)();
}

// FORK(browser): a number word's joiners are the ones a word allows inside it, so a code joined
// by any of them is counted, not searched unheld (CAM-2538).
test("browser bar: number words join digits with every joiner a word allows", async () => {
  const { WORD, NUMBER_WORD } = await loadBar();
  const inner = (re: RegExp) => /\]\[([^\]]*)\]/.exec(re.source)?.[1] ?? "";
  const wordJoiners = [...inner(WORD).replace("\\p{L}\\p{N}", "")].sort();
  const numberJoiners = [...(/\(\?:\[([^\]]*)\]/.exec(NUMBER_WORD.source)?.[1] ?? "")].sort();
  expect(wordJoiners.length).toBeGreaterThan(0);
  expect(numberJoiners).toEqual(wordJoiners);
  expect(NUMBER_WORD.flags).toContain("u");
});

// FORK(browser): what Enter in the browser bar does with typed or pasted text (CAM-2398). A
// string that is neither a clear url nor plain words is held: never searched, never looked up as
// a host, until the person clicks Search. Tokens here are made up and match no real key format.
test("browser bar: Enter opens clear urls, searches plain words, holds the rest", async () => {
  const { decide } = await loadBar();
  const ddg = (s: string) => "https://duckduckgo.com/?q=" + encodeURIComponent(s);
  const shown = "https://example.test";
  const cases: [string, Record<string, unknown>][] = [
    // Nothing to do: empty, or the address the field already shows.
    ["", { leave: true }],
    ["  ", { leave: true }],
    [shown, { leave: true }],
    // Clear urls.
    ["https://a.test/x?y=1", { open: "https://a.test/x?y=1" }],
    ["about:blank", { open: "about:blank" }],
    ["example.com", { open: "https://example.com" }],
    ["docs.rs/serde", { open: "https://docs.rs/serde" }],
    ["localhost:3000", { open: "http://localhost:3000" }],
    ["127.0.0.1:8765/x.html", { open: "http://127.0.0.1:8765/x.html" }],
    ["[::1]:8080", { open: "http://[::1]:8080" }],
    ["nas:5000", { open: "http://nas:5000" }],
    ["m5:8080/status", { open: "http://m5:8080/status" }],
    ["a.test:65535", { open: "https://a.test:65535" }],
    // No port is past 65535: not an address.
    ["a.test:99999", { held: ddg("a.test:99999") }],
    ["nas:70000", { held: ddg("nas:70000") }],
    // Plain words.
    ["rust borrow checker", { search: ddg("rust borrow checker") }],
    ["what is rust?", { search: ddg("what is rust?") }],
    ["node.js tutorial", { search: ddg("node.js tutorial") }],
    ["c++ vs rust", { search: ddg("c++ vs rust") }],
    ["hello, world", { search: ddg("hello, world") }],
    ["rust 1.75 release", { search: ddg("rust 1.75 release") }],
    ["E0502", { search: ddg("E0502") }],
    ["internationalization", { search: ddg("internationalization") }],
    ["nas", { search: ddg("nas") }],
    // Held: not clearly a url, not plain words.
    ["unwrap_or_default", { held: ddg("unwrap_or_default") }],
    ["madeupKey0000000000000000Q", { held: ddg("madeupKey0000000000000000Q") }],
    ["Bearer MADEUPKEY0000000000000001", { held: ddg("Bearer MADEUPKEY0000000000000001") }],
    ["a+b/c", { held: ddg("a+b/c") }],
    ["iPhone15x", { held: ddg("iPhone15x") }],
    ["123456", { held: ddg("123456") }],
    // A code inside a sentence (a pasted text message), and a scheme no page opens.
    ["Your code is 482913", { held: ddg("Your code is 482913") }],
    // A code or card number typed in groups: 6 or more digits across adjacent number words.
    ["1234 5678 9012 3456", { held: ddg("1234 5678 9012 3456") }],
    ["Your code is 482 913", { held: ddg("Your code is 482 913") }],
    ["482-913", { held: ddg("482-913") }],
    ["pin 48.29.13", { held: ddg("pin 48.29.13") }],
    ["order abc1234567 status", { held: ddg("order abc1234567 status") }],
    // Any Unicode decimal digit counts, and every joiner a word allows joins a code (CAM-2538).
    ["１２３４５６", { held: ddg("１２３４５６") }],
    ["Your code is ４８２９１３", { held: ddg("Your code is ４８２９１３") }],
    ["٤٨٢٩١٣", { held: ddg("٤٨٢٩١٣") }],
    ["code ４８２ ９１３", { held: ddg("code ４８２ ９１３") }],
    ["code ٤٨٢-٩١٣", { held: ddg("code ٤٨٢-٩١٣") }],
    ["482+913", { held: ddg("482+913") }],
    ["482#913", { held: ddg("482#913") }],
    ["482'913", { held: ddg("482'913") }],
    ["482’913", { held: ddg("482’913") }],
    ["codes 48+29 13", { held: ddg("codes 48+29 13") }],
    // Controls: numbers apart, or under 6 digits together, still search.
    ["best films of 2024", { search: ddg("best films of 2024") }],
    ["top 10 films 2024", { search: ddg("top 10 films 2024") }],
    ["python 3.12", { search: ddg("python 3.12") }],
    ["call 911", { search: ddg("call 911") }],
    ["1+1 in python", { search: ddg("1+1 in python") }],
    ["c# 12 features", { search: ddg("c# 12 features") }],
    ["c++ 20 vs 23", { search: ddg("c++ 20 vs 23") }],
    ["١٠ facts", { search: ddg("١٠ facts") }],
    ["top ２０ films", { search: ddg("top ２０ films") }],
    ["madeupname:MADEUPVALUE0001", { held: ddg("madeupname:MADEUPVALUE0001") }],
    ["mailto:x@a.test", { held: ddg("mailto:x@a.test") }],
    // A JWT shape and a dotted secret: held, never opened as https://<token> (a DNS lookup).
    ["eyJMADEUP.eyJMADEUP.MADEUPSIG0001", { held: ddg("eyJMADEUP.eyJMADEUP.MADEUPSIG0001") }],
    ["MADEUP.Value_x", { held: ddg("MADEUP.Value_x") }],
    // Accepted limits (plan Q3): a short mixed word inside a longer query, a run-together
    // lowercase passphrase, and one letters-only word under 20 characters still search;
    // a dotted string whose last label is letters only opens as a host (a DNS lookup).
    ["rust 1a2b3c", { search: ddg("rust 1a2b3c") }],
    ["correcthorsebatterystaple", { search: ddg("correcthorsebatterystaple") }],
    ["MadeUpWordPass", { search: ddg("MadeUpWordPass") }],
    ["MadeUp.Secretword", { open: "https://MadeUp.Secretword" }],
  ];
  for (const [text, want] of cases) expect([text, decide(text, shown)]).toEqual([text, want]);
});

test("browser bar: a held query's note lasts until the page moves off the address it was held on", async () => {
  const { stillHeld } = await loadBar();
  const held = { search: "https://duckduckgo.com/?q=x", text: "x_y", at: "https://example.test" };
  expect(stillHeld(held, "https://example.test")).toBe(true);
  expect(stillHeld(held, "https://other.test")).toBe(false);
  expect(stillHeld(null, "https://example.test")).toBe(false);
});

// FORK(browser): the bar's wiring around decide() (CAM-2398), with the herdr and gpui imports
// stubbed: the input's submit, the Search button, Esc, typing and follow(). Elements are a
// chainable stand-in that keeps each id's handlers and children.
async function barHarness() {
  const source = inlineTokens(await readFile(new URL("../defaults/mods/sheet-pane/browser.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");
  const runs: [string, any][] = [];
  const byId: Record<string, any> = {};
  const el = (): any => {
    const node: any = { handlers: {}, children: [] };
    const proxy: any = new Proxy(node, {
      get(target, prop) {
        if (prop === "id") return (id: string) => { byId[id] = target; return proxy; };
        if (prop === "when") return (c: unknown, f: (e: any) => any) => (c ? f(proxy) : proxy);
        if (prop === "child") return (c: unknown) => { target.children.push(c); return proxy; };
        if (typeof prop === "string" && prop.startsWith("on_")) return (...a: any[]) => { target.handlers[prop] = a[a.length - 1]; return proxy; };
        if (prop === "handlers" || prop === "children") return target[prop];
        return () => proxy;
      },
    });
    return proxy;
  };
  class FakeInput {
    v = "";
    on_: Record<string, (e: unknown, cx: unknown) => void> = {};
    static new() { return new FakeInput(); }
    value() { return this.v; }
    set_value(v: string) { this.v = v; } // no change event, as in the app
    on(name: string, f: (e: unknown, cx: unknown) => void) { this.on_[name] = f; }
    set_selected_range() {}
    focused = 0;
    focus() { this.focused++; }
  }
  const page: any = { browser: "b1", url: "https://example.test", zoom: 100, viewport: null, loading: false };
  const opened: any[] = [];
  const profiles: any = { on: false, list: [] };
  const settings: any = { zoom: 1 };
  const BrowserBar = new Function("run", "InputState", "Input", "h_flex", "div", "svg", "browsers", "nativeView", "openOverlay", "shared", "badge", "profilesOf", "Strip", "settings", "browserAddress",
    `${source}; return BrowserBar;`)(
    (name: string, args: any) => runs.push([name, args]), FakeInput, { new: el }, el, el, el, () => [page], el,
    (o: any) => opened.push(o), () => profiles, (_t: any, name: string) => `(${name[0]})`, (s: any) => s, class {}, () => settings, () => page.whole ?? null);
  const cx = { notify() {}, stop_propagation() {}, timer: { after(_ms: number, f: () => void) { f(); } } };
  const theme = new Proxy({}, { get: () => "#000000" });
  const bar = new BrowserBar();
  const draw = (rows = false, pane = {}, beside = 0) => { for (const k of Object.keys(byId)) delete byId[k]; bar.render(theme, { browser: "b1", pane: "p1", ...pane }, cx, rows, beside); };
  const fire = (name: string) => bar.input.on_[name]({}, cx);
  const navigates = () => runs.filter(([name]) => name === "browser.navigate");
  const text = (n: any): string[] => n.children.flatMap((c: any) => (typeof c === "string" ? [c] : c?.children ? text(c) : []));
  return { bar, runs, byId, cx, page, draw, fire, navigates, text, opened, profiles, settings };
}

// FORK(browser-tabs): in the header's second row the bar has no +, which sits by the tabs, and a
// puzzle piece when the person's page has web extensions to open.
test("browser bar: the puzzle piece opens the extensions, only in two rows and only with some loaded", async () => {
  const { byId, cx, page, draw, runs } = await barHarness();
  page.profile = "person";
  draw(false, { extensions: true });
  expect([byId["pb-new-p1"], byId["pb-exts-p1"]].map(Boolean)).toEqual([true, false]);
  draw(true);
  expect([byId["pb-new-p1"], byId["pb-exts-p1"]].map(Boolean)).toEqual([false, false]);
  draw(true, { extensions: true });
  byId["pb-exts-p1"].handlers.on_click({}, cx);
  // The pane takes the keyboard first when it doesn't have it.
  expect(runs).toEqual([["pane.focus", { pane: "p1" }], ["browser.extension_action", { browser: "b1" }]]);
  runs.length = 0;
  draw(true, { extensions: true, focused: true });
  byId["pb-exts-p1"].handlers.on_click({}, cx);
  expect(runs).toEqual([["browser.extension_action", { browser: "b1" }]]);
  page.profile = "agent";
  draw(true, { extensions: true });
  expect(byId["pb-exts-p1"]).toBeUndefined();
});

// FORK(astrolabe-widths): the bar's own room decides, so its width is divided by the zoom.
test("browser bar: the first measurement goes by the cut, then the bar holds until 8 px past it", async () => {
  for (const zoom of [1, 1.5]) {
    const { bar, byId, cx, draw, settings } = await barHarness();
    settings.zoom = zoom;
    draw();
    const over = (width: number) => { byId["pb-p1"].handlers.on_size_change({ width: width * zoom }, cx); return bar.narrow; };
    expect(over(342)).toBe(false);
    expect(over(334)).toBe(false);
    expect(over(330)).toBe(true);
    expect(over(342)).toBe(true);
    expect(over(349)).toBe(false);
  }
});

// The buttons that come beside the bar under the pointer take 112 px of it.
test("browser bar: what it shows is the same before the pointer comes and under it", async () => {
  for (const [width, narrow] of [[440, true], [470, false]] as const) {
    const { bar, byId, cx, draw } = await barHarness();
    const over = (w: number, beside: number) => { draw(false, {}, beside); byId["pb-p1"].handlers.on_size_change({ width: w }, cx); return bar.narrow; };
    expect([over(width, 112), over(width - 112, 0), over(width, 112)]).toEqual([narrow, narrow, narrow]);
  }
});

// FORK(browser-profiles): the button names the page's profile, and an agent's page has none.
test("browser bar: the profile button names the page's profile and opens the menu on it", async () => {
  const { byId, cx, page, draw, text, opened, profiles } = await barHarness();
  page.profile = "person";
  page.profile_id = null;
  draw();
  expect(byId["pb-prof-p1"]).toBeUndefined(); // an engine without named profiles
  profiles.on = true;
  draw();
  expect(text(byId["pb-prof-p1"])).toEqual([]); // only Personal: the icon alone
  byId["pb-prof-p1"].handlers.on_click({}, cx);
  expect(opened).toEqual([{ mod: "browser-profiles", kind: "popup", width: 276, props: { browser: "b1" } }]);
  profiles.list = [{ id: "A", name: "Work" }];
  draw();
  expect(text(byId["pb-prof-p1"])).toEqual(["(P)"]); // the letter alone, at any width
  page.profile_id = "A";
  draw();
  expect(text(byId["pb-prof-p1"])).toEqual(["(W)"]);
  page.profile_id = "gone";
  draw();
  expect(text(byId["pb-prof-p1"])).toEqual(["(R)"]);
  page.profile = "agent";
  draw();
  expect(byId["pb-prof-p1"]).toBeUndefined();
});

test("browser bar: one magnifier opens the zoom menu, and says what isn't at its default", async () => {
  const { bar, byId, cx, page, draw, text, opened, runs } = await barHarness();
  const says = () => { draw(); return text(byId["pb-zoom-p1"]).join(""); };
  expect(says()).toBe("");
  byId["pb-zoom-p1"].handlers.on_click({}, cx);
  expect(opened).toEqual([{ mod: "browser-zoom", kind: "popup", width: 272, props: { browser: "b1" } }]);
  expect(runs).toEqual([]);
  page.zoom = 125;
  page.viewport = { preset: "phone" };
  expect(says()).toBe("125%"); // narrow until it is measured
  expect(byId["pb-ext-p1"]).toBeUndefined();
  bar.narrow = false;
  expect(says()).toBe("125% · Phone");
  expect(byId["pb-ext-p1"]).toBeDefined(); // without the pointer over the bar
  page.zoom = 100;
  page.viewport = { preset: null, width: 800, height: 600 };
  expect(says()).toBe("800×600");
});

test("the zoom menu: its keys change its own page and leave it open", async () => {
  const src = (await readFile(new URL("../defaults/mods/browser-zoom/main.js", import.meta.url), "utf8"))
    .replace(/^import [^\n]*\n/gm, "").replace("export default class", "class").replace(/^export /gm, "");
  const ran: any[] = [];
  let closed = 0;
  let page: any = { browser: "b1", zoom: 100, viewport: null };
  const Menu = new Function("View", "browsers", "closeOverlay", "props", "run", `${src}; return ZoomMenu;`)(
    class {}, () => [{ browser: "b0" }, page].filter(Boolean), () => closed++, () => ({ browser: "b1", overlay: "o1" }), (...a: any[]) => ran.push(a));
  const cx = { notify() {}, stop_propagation() {}, focus_handle: () => ({ focus() {} }) };
  const menu = new Menu();
  menu.init({}, cx);
  const press = (...keys: string[]) => { for (const key of keys) menu.key({ key }, cx); return ran.splice(0); };
  const zoom = (step: string) => ["browser.zoom", { browser: "b1", step }];
  const size = (preset: string) => ["browser.viewport", { browser: "b1", preset }];
  expect(press("right", "left", "0", "enter")).toEqual([zoom("in"), zoom("out"), zoom("reset"), zoom("reset")]);
  expect(press("down", "right", "left", "enter")).toEqual([size("phone"), size("fit")]);
  page.viewport = { preset: "tablet" };
  expect(press("right", "left")).toEqual([size("tablet"), size("phone")]);
  page.viewport = { preset: null, width: 800, height: 600 };
  expect(press("right")).toEqual([size("fit")]);
  menu.key({ key: "right", modifiers: { platform: true } }, cx); // some other shortcut
  expect(ran).toEqual([]);
  expect(closed).toBe(0);
  page = null; // the page closed under it
  expect(press("up", "right")).toEqual([]);
  press("escape");
  expect(closed).toBe(1);
});

test("the zoom menu: each button does what it shows, and none works past the ends or without a page", async () => {
  const src = (await readFile(new URL("../defaults/mods/browser-zoom/main.js", import.meta.url), "utf8"))
    .replace(/^import [^\n]*\n/gm, "").replace("export default class", "class").replace(/^export /gm, "");
  const byId: Record<string, any> = {};
  const el = () => {
    const e: any = { calls: {} };
    const proxy: any = new Proxy(e, { get: (_t, name: string) => name === "calls" ? e.calls : (...a: any[]) => {
      if (name === "when") { if (a[0]) a[1](proxy); } else e.calls[name] = a;
      if (name === "id") byId[a[0]] = e.calls;
      return proxy;
    } });
    return proxy;
  };
  const ran: any[] = [];
  let page: any = { browser: "b1", zoom: 100, viewport: { preset: "phone" } };
  const Menu = new Function("View", "browsers", "closeOverlay", "props", "run", "theme", "div", "svg", "v_flex", "h_flex", "liftText", "sink", "TEXT", "RADIUS", "STATE",
    `${src}; return ZoomMenu;`)(class {}, () => [page].filter(Boolean), () => {}, () => ({ browser: "b1" }), (...a: any[]) => ran.push(a),
    () => ({ foreground: "f", muted: "m", hover: "h", surface: "s", selected: "x", popover: "p" }), el, el, el, el, () => {}, () => {}, {}, {}, {});
  const cx = { notify() {}, focus_handle: () => ({ focus() {} }) };
  const menu = new Menu();
  menu.init({}, cx);
  const click = (id: string) => { for (const k in byId) delete byId[k]; menu.render(cx); byId[id].on_click?.[0]({}, cx); return ran.splice(0).map(([c, a]) => [c, a.step ?? a.preset, a.browser]); };
  expect(click("bz-out")).toEqual([["browser.zoom", "out", "b1"]]);
  expect(click("bz-reset")).toEqual([["browser.zoom", "reset", "b1"]]);
  expect(click("bz-in")).toEqual([["browser.zoom", "in", "b1"]]);
  expect(click("bz-fit")).toEqual([["browser.viewport", "fit", "b1"]]);
  expect(click("bz-tablet")).toEqual([["browser.viewport", "tablet", "b1"]]);
  expect(click("bz-phone")).toEqual([]); // the one it has
  expect(byId["bz-phone"].bg).toEqual(["x"]);
  page.zoom = 500;
  expect(click("bz-in")).toEqual([]);
  page.zoom = 25;
  expect(click("bz-out")).toEqual([]);
  page = null;
  for (const id of ["bz-out", "bz-reset", "bz-in", "bz-fit", "bz-phone", "bz-tablet"]) expect(click(id)).toEqual([]);
});

test("browser bar: Enter holds a token, only Search sends it, Esc and typing clear the hold", async () => {
  const h = await barHarness();
  h.draw();
  h.fire("focus");
  const token = "madeupKey0000000000000000Q";
  // The control: Enter on plain words navigates once.
  h.bar.input.set_value("rust borrow checker");
  h.fire("submit");
  expect(h.navigates().length).toBe(1);
  h.runs.length = 0;

  h.fire("focus");
  h.bar.input.set_value(token);
  h.fire("submit");
  h.fire("submit"); // Enter again on the same text stays held
  expect(h.navigates()).toEqual([]);
  expect(h.bar.held?.text).toBe(token);
  h.draw();
  expect(h.text(h.byId["pb-held-p1"])).toContain("Held");
  // The Search button: exactly one navigate, to the held search url.
  h.byId["pb-held-search-p1"].handlers.on_click({}, h.cx);
  expect(h.navigates()).toEqual([["browser.navigate", { browser: "b1", url: "https://duckduckgo.com/?q=" + token }]]);
  expect(h.bar.held).toBe(null);

  // Esc clears the hold and puts the page's address back.
  h.runs.length = 0;
  h.fire("focus");
  h.bar.input.set_value(token);
  h.fire("submit");
  h.draw();
  h.byId["pb-url-p1"].handlers.on_key_down({ key: "escape" }, h.cx);
  expect(h.bar.held).toBe(null);
  expect(h.bar.input.value()).toBe("https://example.test");

  // Typing clears it; a change back to the held text doesn't.
  h.fire("focus");
  h.bar.input.set_value(token);
  h.fire("submit");
  h.fire("change");
  expect(h.bar.held?.text).toBe(token);
  h.bar.input.set_value(token + "x");
  h.fire("change");
  expect(h.bar.held).toBe(null);
  expect(h.navigates()).toEqual([]);
});

// Cameron, 2026-12-27: the bar showed a page's whole address, and the opened field only its host.
test("browser bar: the opened field holds the whole address, to edit or copy", async () => {
  const h = await barHarness();
  const whole = "https://example.test/settings/new?scopes=repo#top";
  h.page.whole = whole;
  const click = () => { h.draw(); h.byId["pb-addr-p1"].handlers.on_mouse_down({}, h.cx); h.draw(); h.fire("focus"); h.draw(); };
  click();
  expect(h.bar.input.value()).toBe(whole);
  // Enter on it unchanged only leaves, a second one before the keyboard goes too.
  h.fire("submit");
  h.fire("submit");
  expect(h.navigates()).toEqual([]);
  h.fire("blur");
  h.draw();
  // Closed, the bar keeps only what browsers() gives.
  expect([h.bar.whole, h.bar.input.value()]).toEqual([null, "https://example.test"]);
  // The path cut off by hand is another address.
  click();
  h.bar.input.set_value("https://example.test");
  h.fire("submit");
  expect(h.navigates()).toEqual([["browser.navigate", { browser: "b1", url: "https://example.test" }]]);
  h.fire("blur");
  // Esc puts the whole address back.
  click();
  h.bar.input.set_value("something else");
  h.byId["pb-url-p1"].handlers.on_key_down({ key: "escape" }, h.cx);
  expect(h.bar.input.value()).toBe(whole);
  h.fire("blur");
  // cmd-l while typing keeps what is typed.
  click();
  h.bar.input.set_value("half typed");
  h.bar.open(h.cx);
  expect(h.bar.input.value()).toBe("half typed");
  h.fire("blur");
  // A page change while the box opens doesn't put the host over the address.
  h.draw();
  h.byId["pb-addr-p1"].handlers.on_mouse_down({}, h.cx);
  h.page.url = "https://moved.test";
  h.draw();
  expect(h.bar.input.value()).toBe(whole);
  h.fire("focus");
  // Held and left: Esc on it still has the whole address to go back to.
  h.bar.input.set_value("madeupKey0000000000000000Q");
  h.fire("submit");
  h.fire("blur");
  h.draw();
  h.fire("focus");
  h.byId["pb-url-p1"].handlers.on_key_down({ key: "escape" }, h.cx);
  expect(h.bar.input.value()).toBe(whole);
  h.fire("blur");
  h.draw();
  expect([h.bar.whole, h.bar.input.value()]).toEqual([null, "https://moved.test"]);
  h.page.url = "https://example.test";
  h.draw();
  // With no whole address to be had, the host as before.
  h.page.whole = null;
  click();
  expect(h.bar.input.value()).toBe("https://example.test");
});

test("browser bar: a space in the shown address's path is part of it, and other text after an address is held", async () => {
  const { decide } = await loadBar();
  const shown = "https://a.test/cb?token=T";
  expect(decide(shown + "&q=two words", shown)).toEqual({ open: "https://a.test/cb?token=T&q=two%20words" });
  for (const s of ["https://b.test/x my notes", "https://a.test/x https://b.test/y?token=T", "https://a.test two words"]) expect([s, "held" in decide(s, shown)]).toEqual([s, true]);
  expect("held" in decide("https://a.test/x two", "https://a.test")).toBe(true);
});

// The next page must never start with the last one's address in its box: Enter would open it.
test("browser bar: another page's box starts empty, whether the last one was open or not", async () => {
  for (const state of ["closed", "opening", "editing", "blurred"]) {
    const h = await barHarness();
    h.page.whole = "https://example.test/reset?token=T";
    h.draw(false, { focused: true });
    if (state !== "closed") h.byId["pb-addr-p1"].handlers.on_mouse_down({}, h.cx);
    if (state === "editing" || state === "blurred") h.fire("focus");
    if (state === "blurred") h.fire("blur");
    Object.assign(h.page, { browser: "b2", url: "about:blank", whole: null });
    h.draw(false, { browser: "b2", focused: true });
    expect([state, h.bar.whole, h.bar.input.value()]).toEqual([state, null, ""]);
    if (state !== "editing") h.fire("focus");
    h.fire("submit");
    expect(h.navigates()).toEqual([]);
  }
});

// CAM-2531: while the field is edited the address slot stays in the bar at zero width, so the
// window gets an empty report and paints nothing over the field. A missing slot would leave
// the window painting the last spot it was given.
test("browser bar: the address slot stays, at zero width, while the field is edited", async () => {
  const h = await barHarness();
  h.draw();
  expect(h.byId["pb-addr-p1"]).toBeDefined();
  h.fire("focus");
  h.draw();
  expect(h.bar.editing).toBe(true);
  expect(h.byId["pb-addr-p1"]).toBeDefined();
});

// #224/#228: the address reads once. While nobody edits, the field folds away and a click on
// the painted address opens it; while editing, the slot takes no clicks.
test("browser bar: a click on the painted address opens the field", async () => {
  const h = await barHarness();
  h.draw();
  // One address: the field is not drawn while the slot paints the page's.
  expect(h.byId["pb-url-p1"]).toBeUndefined();
  const click = h.byId["pb-addr-p1"].handlers.on_mouse_down;
  expect(typeof click).toBe("function");
  click({}, h.cx);
  // The field is drawn, then focused (the harness runs timers at once).
  expect(h.bar.opening).toBe(true);
  expect(h.bar.input.focused).toBe(1);
  h.draw();
  expect(h.byId["pb-url-p1"]).toBeDefined();
  expect(h.byId["pb-addr-p1"].handlers.on_mouse_down).toBeUndefined();
  h.fire("focus");
  expect(h.bar.opening).toBe(false);
  h.draw();
  expect(h.byId["pb-url-p1"]).toBeDefined();
  // Leaving the field folds it again.
  h.fire("blur");
  h.draw();
  expect(h.byId["pb-url-p1"]).toBeUndefined();
  // A held query keeps the field.
  h.bar.held = { search: "s", text: "t", at: h.page.url };
  h.draw();
  expect(h.byId["pb-url-p1"]).toBeDefined();
  h.bar.held = null;
  // With no address to paint, the field stays and the slot takes no clicks.
  h.page.url = "";
  h.draw();
  expect(h.byId["pb-url-p1"]).toBeDefined();
  expect(h.byId["pb-addr-p1"].handlers.on_mouse_down).toBeUndefined();
});

test("browser bar: follow() leaves a held field alone until the page moves", async () => {
  const h = await barHarness();
  h.draw();
  h.fire("focus");
  const token = "madeupKey0000000000000000Q";
  h.bar.input.set_value(token);
  h.fire("submit");
  h.fire("blur"); // nobody edits: follow() would put the address back
  h.draw();
  expect(h.bar.input.value()).toBe(token);
  expect(h.bar.held?.text).toBe(token);
  // The page moves off the address: the hold ends and the field follows.
  h.page.url = "https://other.test";
  h.draw();
  expect(h.bar.held).toBe(null);
  expect(h.bar.input.value()).toBe("https://other.test");
  expect(h.navigates()).toEqual([]);
});

// FORK(browser): the pane header's fork code (sheet-pane's seams, fork.js, the browser bar) reaches
// the app through a fixed set of imports and commands (CAM-2393). An allowlist, so a new power
// added to any of the three files turns this red rather than slipping past a list of bad words.
test("sheet-pane: the browser bar and move button use only their allowed imports and commands", async () => {
  const read = (p: string) => readFile(new URL("../defaults/mods/sheet-pane/" + p, import.meta.url), "utf8");
  // Block comments and whole-line comments out. A trailing `// …` stays: stripping it could
  // eat code after a "//" inside a string, and leaving it only makes the checks stricter.
  const code = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const files: Record<string, string> = {};
  const readShared = (p: string) => readFile(new URL("../defaults/shared/" + p, import.meta.url), "utf8");
  // FORK(astrolabe-cost): context.js (the context chip) and shared cost.js.
  for (const f of ["main.js", "fork.js", "browser.js", "trouble.js", "context.js"]) files[f] = code(await read(f));
  for (const f of ["cost.js", "parts.js", "tokens.js", "badge.js", "strip.js"]) files[f] = code(await readShared(f));

  const SOURCES = ["astrolabe/parts.js", "astrolabe/tokens.js", "astrolabe/badge.js", "astrolabe/strip.js", "astrolabe/cost.js", "./tokens.js", "./badge.js", "gpui-kit", "gpui-base", "herdr", "herdr-native", "./fork.js", "./browser.js", "./trouble.js", "./context.js"];
  const HERDR = ["panes", "props", "run", "theme", "home", "openOverlay", "browsers", "layout", "nextCommand"];
  const COMMANDS = [
    "pane.focus", "pane.split", "pane.zoom", "pane.close",
    "browser.navigate", "browser.back", "browser.forward", "browser.reload",
    "browser.open_external", "browser.devtools",
    "browser.markdown", // CAM-2836: the page as markdown on the clipboard
    "browser.page_new", // FORK(browser-tabs): the + button
    "browser.page_show", "browser.page_close", "browser.page_to_tab", // FORK(browser-tabs): the page tabs (strip.js)
    "browser.extension_action", // the puzzle piece
  ];
  // FORK(astrolabe-trouble): only trouble.js may scroll (Read the log) and send a key (Stop it).
  const TROUBLE_COMMANDS = ["terminal.scroll", "terminal.send_key"];
  // FORK(astrolabe-trouble): the only templates run() takes are the two astrolabe-trouble commands,
  // whose background copy checks the pane or terminal again before it types anything.
  const TEMPLATES = ["`astrolabe-trouble.restart:${pane}`", "`astrolabe-trouble.dismiss:${pane}`"];
  for (const [f, src] of Object.entries(files)) {
    // Only static `import { … }` / `import X` lines: no namespace import, dynamic import or re-export.
    expect(`${f}: ${src.match(/\bimport\s*\*|\bimport\s*\(|^\s*export\b[^;\n]*\bfrom\b/m)?.[0] ?? "none"}`).toBe(`${f}: none`);
    const imports = src.match(/^\s*import\b[^;]*;/gm) ?? [];
    for (const i of imports) expect(i).toMatch(/^\s*import\s+(\{[^}]*\}|[A-Za-z_$][\w$]*)\s+from\s+"[^"]+";$/);
    const sources = imports.map((i) => i.match(/"([^"]+)";$/)?.[1] ?? "<unparsed>");
    if (f !== "cost.js") expect(sources.length).toBeGreaterThan(0);
    for (const s of sources) expect(`${f} imports ${s}`).toBe(`${f} imports ${SOURCES.includes(s) ? s : "<only " + SOURCES.join(", ") + ">"}`);
    const herdr = [...src.matchAll(/import\s*\{([^}]*)\}\s*from\s*"herdr"/g)].flatMap((m) => m[1].split(",").map((n) => n.trim()).filter(Boolean));
    // FORK(astrolabe-cost): only context.js reads terminals() and opens the Cost pane.
    // FORK(astrolabe-trouble): only trouble.js reads agents() for a stall and shared state for a crash.
    // FORK(astrolabe-head): fork.js reads terminals() and spaces() for an agent pane's session name.
    const herdrOk = (n: string) => HERDR.includes(n) || ((f === "context.js" || f === "fork.js") && n === "terminals") || (f === "browser.js" && n === "browserAddress") || (f === "fork.js" && (n === "spaces" || n === "shared" || n === "settings")) || ((f === "tokens.js" || f === "browser.js" || f === "strip.js") && n === "shared") || ((f === "browser.js" || f === "strip.js") && n === "settings") || (f === "trouble.js" && (n === "agents" || n === "shared"));
    for (const n of herdr) expect(`${f}: herdr.${n}`).toBe(`${f}: herdr.${herdrOk(n) ? n : "<not allowed>"}`);
    // CAM-2531: herdr-native gives only nativeView, and only the address slot: the bar never places
    // a page (or an approval card), it only says where the window paints the address.
    const native = [...src.matchAll(/import\s*\{([^}]*)\}\s*from\s*"herdr-native"/g)].flatMap((m) => m[1].split(",").map((n) => n.trim()).filter(Boolean));
    for (const n of native) expect(`${f}: herdr-native.${n}`).toBe(`${f}: herdr-native.nativeView`);
    for (const [, kind] of src.matchAll(/\bnativeView\(\s*([^\s,)]+)/g)) expect(`${f}: nativeView(${kind}`).toBe(`${f}: nativeView("address"`);
    if (!native.length) expect(`${f}: ${/\bnativeView\b/.test(src)}`).toBe(`${f}: false`);
    // Every command-shaped string, in any quotes, is an allowed command; run() takes a
    // double-quoted literal or button()'s parameter, never a template.
    // "astrolabe.trouble" is a shared-state key trouble.js reads, not a command.
    // FORK(astrolabe-head, astrolabe-session): fork.js's Take over turns a browser's agent access off, and flipButton runs session.flip when astrolabe.session is set.
    const commandOk = (c: string) => COMMANDS.includes(c) || (f === "fork.js" && (c === "space.colors" || c === "browser.agent_access" || c === "session.flip" || c === "astrolabe.session" || c === "astrolabe.steps")) || (f === "context.js" && c === "astrolabe-cost.open") || ((f === "browser.js" || f === "strip.js") && c === "browser.profiles") || (f === "tokens.js" && (c === "look.rows" || c === "look.corners")) || (f === "trouble.js" && (c === "astrolabe.trouble" || TROUBLE_COMMANDS.includes(c)));
    for (const [, , c] of src.matchAll(/(["'`])([a-z][a-z-]*\.[a-z_]+)\1/g)) expect(`${f}: ${c}`).toBe(`${f}: ${commandOk(c) ? c : "<not allowed>"}`);
    for (const [, arg] of src.matchAll(/\brun\(\s*([^\s,)]+)/g)) expect(`${f}: ${arg.startsWith('"') || arg === "command" || (f === "trouble.js" && TEMPLATES.includes(arg)) ? "ok" : arg}`).toBe(`${f}: ok`);
    // FORK(astrolabe-parts): fork.js reads one shared value, the project colors; tokens.js, Reduce motion.
    if (f === "fork.js") expect([...src.matchAll(/\bshared\(([^)]*)\)/g)].map((m) => m[1])).toEqual(['"space.colors"', '"astrolabe.steps"']); // FORK(astrolabe-steps)
    if (f !== "trouble.js") expect(src).not.toContain("astrolabe-trouble.");
    // The only overlay is the move dialog.
    const overlays = [...src.matchAll(/\bopenOverlay\(([^)]*)/g)].map((m) => m[1]);
    // CAM-2836: and the bar's markdown menu. FORK(browser-profiles): and its profile menu. And its zoom menu.
    for (const o of overlays) expect(o).toMatch(/^\{\s*mod:\s*"(move-pane|browser-markdown|browser-profiles|browser-zoom)"/);
  }
  // The one key trouble.js sends is Escape, to the pane's own terminal: never Enter, never a letter.
  expect([...files["trouble.js"].matchAll(/run\("terminal\.send_key",\s*(\{[^}]*\})/g)].map((m) => m[1])).toEqual(["{ keys: \"escape\", terminal: p.terminal }"]);
  // main.js keeps upstream's herdr imports exactly; the fork's reach comes in through fork.js.
  // An upstream sync that adds a herdr import to sheet-pane fails here on purpose: check the
  // new name is upstream's, then add it to this list.
  expect([...files["main.js"].matchAll(/import\s*\{([^}]*)\}\s*from\s*"herdr"/g)].flatMap((m) => m[1].split(",").map((n) => n.trim()))).toEqual(["panes", "props", "run", "theme", "home"]);
  // The move button and the bar are reached: fork.js opens move-pane, and the bar navigates.
  expect(files["fork.js"]).toContain('openOverlay({ mod: "move-pane"');
  expect(files["browser.js"]).toContain('run("browser.navigate"');
  // The bar places the address slot (CAM-2531), and only browser.js imports herdr-native.
  expect(files["browser.js"]).toContain('nativeView("address", p.browser)');
  expect(Object.entries(files).filter(([, s]) => s.includes("herdr-native")).map(([f]) => f)).toEqual(["browser.js"]);
  // The context chip only reads: cost.js imports nothing, and nothing here writes shared state.
  expect(files["cost.js"]).not.toMatch(/^\s*import\b/m);
  for (const f of Object.keys(files)) expect(`${f}: ${/\bsetShared\b/.test(files[f]) ? "setShared" : "clean"}`).toBe(`${f}: clean`);
});

// FORK(astrolabe): drift alarm. A mod can't import another mod's code, so astrolabe-menu is a whole
// clone. When upstream's menu changes, this goes red: port the change into the clone, then record
// the new hash here. astrolabe-agents/main.js stopped being a clone of agents/main.js when it became
// the sidebar tree (CAM-2380); its fork.js is still agents/fork.js, byte for byte.
const CLONED_FROM: Record<string, { from: string; sha256: string }> = {
  "astrolabe-menu/main.js": { from: "menu/main.js", sha256: "de4076fc42cbef479d459efa2200b4dcdb72dd13b166095c792b00e6458fdf9c" },
  // A change upstream makes only in a part astrolabe-tabs cut (the +, close, status dot, tab icons,
  // panel buttons and Needs you button) needs no port: re-pin the hash. Upstream's hidden-tab
  // counts (‹ n / n › and their popup, 2026-12-11 sync) are not ported: astrolabe-tabs keeps its
  // own all-tabs button for overflow.
  "astrolabe-tabs/main.js": { from: "sheet-tabs/main.js", sha256: "94b461ca2930bbdfb65451aa6292b4a3ca4b760c7892bf6120b97dcc5dcd8bfe" },
  // CAM-2392: the astrolabe layout's toast, plus the fade-in and the 3.6 s close.
  "astrolabe-toast/main.js": { from: "toast/main.js", sha256: "4be29bedfe89622626f16284e93c8cc1323c8aef0ca648f23a5b6ace128267c6" },
};
test("astrolabe clones: upstream agents, menu and sheet-tabs are still the versions the clones came from", async () => {
  const { createHash } = await import("node:crypto");
  const read = (p: string) => readFile(new URL("../defaults/mods/" + p, import.meta.url), "utf8");
  for (const [clone, { from, sha256 }] of Object.entries(CLONED_FROM)) {
    const now = createHash("sha256").update(await read(from)).digest("hex");
    if (now !== sha256) {
      throw new Error(`defaults/mods/${from} changed since ${clone} was cloned from it. Port the change into defaults/mods/${clone}, then set CLONED_FROM["${clone}"].sha256 to ${now} in scripts/fork-mods.test.ts.`);
    }
  }
  // Shared agents-fork.js carries no Astrolabe-only fork drift across agents and astrolabe-agents.
  for (const m of ["agents", "astrolabe-agents"]) {
    expect(await read(`${m}/main.js`)).toContain('from "astrolabe/agents-fork.js"');
  }
  // FORK(astrolabe-tabs): shared sidebar.js matches upstream sheet-tabs/sidebar.js, byte for byte.
  if ((await readFile(new URL("../defaults/shared/sidebar.js", import.meta.url), "utf8")) !== (await read("sheet-tabs/sidebar.js"))) {
    throw new Error("defaults/shared/sidebar.js differs from defaults/mods/sheet-tabs/sidebar.js: copy sheet-tabs/sidebar.js over it.");
  }
});

// FORK(astrolabe-tabs): the astrolabe tab row's pane toggles and agent squares (CAM-2381).
const tabsModule = (f: string) => import(new URL(`../defaults/mods/astrolabe-tabs/${f}`, import.meta.url).href);
const tp = (pane: string, tab: string, more: Record<string, unknown> = {}) => ({ pane, tab, terminal: null, focused: false, cwd: null, ...more });
const person = (browser: string) => ({ browser, profile: "person", chrome: "full" });

test("astrolabe-tabs: only built toggles have a row, no Music, and Web only on macOS", async () => {
  const { TOGGLES, shownToggles } = await tabsModule("toggles.js");
  expect(TOGGLES.map((t: any) => t.key)).toEqual(["web", "doc", "diff", "files", "queue", "timeline", "studio", "folio"]);
  expect(shownToggles("macos").map((t: any) => t.key)).toEqual(["web", "doc", "diff", "files", "queue", "timeline", "studio", "folio"]);
  expect(shownToggles("linux").map((t: any) => t.key)).toEqual(["doc", "diff", "files", "queue", "timeline", "studio", "folio"]);
  expect(shownToggles("windows").map((t: any) => t.key)).toEqual(["doc", "diff", "files", "queue", "timeline", "studio", "folio"]);
  expect(TOGGLES.find((t: any) => t.key === "doc").mod).toBe("astrolabe-doc");
  expect(TOGGLES.find((t: any) => t.key === "diff").mod).toBe("astrolabe-diff");
  expect(TOGGLES.find((t: any) => t.key === "files").mod).toBe("files");
  expect(TOGGLES.find((t: any) => t.key === "queue").mod).toBe("astrolabe-queue");
  expect(TOGGLES.find((t: any) => t.key === "timeline").mod).toBe("astrolabe-timeline");
});

test("astrolabe-tabs: a chip switched off in the layout's options is not shown; a missing option shows it", async () => {
  const { shownToggles, chipShown } = await tabsModule("toggles.js");
  expect(shownToggles("macos", { chip_web: false, chip_diff: false, chip_timeline: false }).map((t: any) => t.key)).toEqual(["doc", "files", "queue", "studio", "folio"]);
  expect(shownToggles("macos", { chip_web: true }).map((t: any) => t.key)).toEqual(["web", "doc", "diff", "files", "queue", "timeline", "studio", "folio"]);
  expect(shownToggles("linux", {}).map((t: any) => t.key)).toEqual(["doc", "diff", "files", "queue", "timeline", "studio", "folio"]);
  expect(chipShown("cost", undefined)).toBe(true);
  expect(chipShown("cost", { chip_cost: false })).toBe(false);
  // Only false hides: a stray value from another layout is not a no.
  expect(chipShown("cost", { chip_cost: "off" })).toBe(true);
});

test("astrolabe-tabs: a toggle is lit by its own kind of pane in the shown tab, and Web only by a person's browser", async () => {
  const { TOGGLES, litToggles } = await tabsModule("toggles.js");
  const panes = [
    tp("p1", "t1", { terminal: "1" }), tp("p2", "t1", { mod: "files" }), tp("p3", "t2", { mod: "astrolabe-diff" }),
    tp("p4", "t1", { browser: "b1" }), tp("p5", "t2", { browser: "b2" }), tp("p6", "t2", { browser: "b3" }),
  ];
  const browsers = [person("b1"), { browser: "b2", profile: "agent", chrome: "full" }, { browser: "b3", profile: "person", chrome: "none" }];
  expect(litToggles(TOGGLES, panes, browsers, "t1")).toEqual(["web", "files"]);
  // The relay session page (agent profile) and a chromeless page never light Web.
  expect(litToggles(TOGGLES, panes, browsers, "t2")).toEqual(["diff"]);
  expect(litToggles(TOGGLES, panes, browsers, undefined)).toEqual([]);
});

test("astrolabe-tabs: lastTerminals keeps each tab's terminal pane focused last (CAM-2591)", async () => {
  const { lastTerminals } = await tabsModule("toggles.js");
  const first = lastTerminals(new Map(), [tp("p1", "t1", { terminal: "1" }), tp("p2", "t1", { terminal: "2", focused: true }), tp("p9", "t2", { terminal: "9", focused: true })]);
  expect([...first.last]).toEqual([["t1", "p2"], ["t2", "p9"]]);
  expect(first.changed).toBe(true);
  // A mod pane takes focus: the last terminal stays, and nothing changed.
  const modFocused = lastTerminals(first.last, [tp("p1", "t1", { terminal: "1" }), tp("p2", "t1", { terminal: "2" }), tp("f1", "t1", { mod: "files", focused: true }), tp("p9", "t2", { terminal: "9" })]);
  expect(modFocused.changed).toBe(false);
  expect(modFocused.last).toBe(first.last);
  // A closed pane, or a closed tab, is forgotten.
  expect([...lastTerminals(first.last, [tp("p1", "t1", { terminal: "1" })]).last]).toEqual([]);
  expect([...lastTerminals(null, []).last]).toEqual([]);
});

test("astrolabe-tabs: opening splits beside the tab's focused pane with that pane's folder pinned", async () => {
  const { toggleAction } = await tabsModule("toggles.js");
  const space = { folder: "/space", machine: "vps" };
  const panes = [tp("p1", "t1", { terminal: "1", cwd: "/a" }), tp("p2", "t1", { terminal: "2", cwd: "/b", focused: true }), tp("p9", "t2", { terminal: "9" })];
  expect(toggleAction("files", panes, [], space, "t1")).toEqual({ command: "pane.split", args: { direction: "right", pane: "p2", mod: "files", props: { bare: true, folder: "/b", on: "vps" } } });
  expect(toggleAction("diff", panes, [], space, "t1")?.args.mod).toBe("astrolabe-diff");
  // A focused layout block (no pane focused in the tab): the tab's first terminal pane.
  const unfocused = panes.map((p) => ({ ...p, focused: false }));
  expect(toggleAction("files", unfocused, [], space, "t1")?.args.pane).toBe("p1");
  // A target with no folder of its own (a mod pane): the space's folder.
  expect(toggleAction("files", [tp("m1", "t3", { mod: "markdown", focused: true })], [], space, "t3")?.args.props.folder).toBe("/space");
  // The pane the first toggle opened took focus: the second still pins the terminal's folder.
  const afterFiles = [tp("p1", "t1", { terminal: "1", cwd: "/a" }), tp("f1", "t1", { mod: "files", focused: true })];
  expect(toggleAction("diff", afterFiles, [], space, "t1")?.args).toMatchObject({ pane: "f1", props: { folder: "/a" } });
  // A terminal whose folder is not known yet (""): the space's folder, never "".
  expect(toggleAction("files", [tp("p1", "t1", { terminal: "1", cwd: "", focused: true })], [], space, "t1")?.args.props.folder).toBe("/space");
  // Several terminals, a mod pane focused: the terminal focused last decides, not the first (CAM-2591).
  const three = [tp("p1", "t1", { terminal: "1", cwd: "/a" }), tp("p2", "t1", { terminal: "2", cwd: "/b" }), tp("f1", "t1", { mod: "files", focused: true })];
  expect(toggleAction("diff", three, [], space, "t1", "p2")?.args).toMatchObject({ pane: "f1", props: { folder: "/b" } });
  // A last terminal that has closed, or one in another tab: the first again.
  expect(toggleAction("diff", three, [], space, "t1", "p9")?.args.props.folder).toBe("/a");
  // A focused terminal beats the one focused before.
  expect(toggleAction("diff", [tp("p1", "t1", { terminal: "1", cwd: "/a", focused: true }), tp("p2", "t1", { terminal: "2", cwd: "/b" })], [], space, "t1", "p2")?.args.props.folder).toBe("/a");
  // No shown tab (the first-open view) or an unknown toggle: nothing to do.
  expect(toggleAction("files", panes, [], space, undefined)).toBeNull();
  expect(toggleAction("factory", panes, [], space, "t1")).toBeNull();
  expect(toggleAction("files", panes, [], space, "t-empty")).toBeNull();
});

test("astrolabe-tabs: Doc, Timeline and Studio open tied to the tab's focused agent, else its first, and only they carry one", async () => {
  const { toggleAction } = await tabsModule("toggles.js");
  const claude = { agent: true, key: "claude" }, shell = { agent: false, key: "shell" };
  const panes = [tp("p1", "t1", { terminal: "1", cwd: "/a", program: shell, focused: true }), tp("p2", "t1", { terminal: "2", cwd: "/a", program: claude }), tp("p3", "t1", { terminal: "3", program: claude })];
  expect(toggleAction("doc", panes, [], { folder: "/s", machine: null }, "t1")).toEqual({ command: "pane.split", args: { direction: "right", pane: "p1", mod: "astrolabe-doc", props: { bare: true, folder: "/a", on: null, agent: "2" } } });
  expect(toggleAction("doc", panes.map((p) => ({ ...p, focused: p.pane === "p3" })), [], null, "t1")?.args.props.agent).toBe("3");
  expect(toggleAction("doc", [tp("p1", "t1", { terminal: "1", program: shell, focused: true })], [], null, "t1")?.args.props.agent).toBeNull();
  expect(toggleAction("files", panes, [], null, "t1")?.args.props).not.toHaveProperty("agent");
  expect(toggleAction("timeline", panes, [], null, "t1")?.args).toMatchObject({ mod: "astrolabe-timeline", props: { agent: "2" } });
  expect(toggleAction("studio", panes, [], null, "t1")?.args).toMatchObject({ mod: "astrolabe-studio", props: { agent: "2" } });
});

// FORK(session-timeline): the Timeline pane's rules.
const timelineModule = () => import(new URL("../defaults/mods/astrolabe-timeline/timeline.js", import.meta.url).href);

test("astrolabe-timeline: the transcript comes from the agent terminal's transcript_path label", async () => {
  const { LABEL, terminalOf, transcriptOf } = await timelineModule();
  expect(LABEL).toBe("transcript_path");
  const terms = [{ address: "1", labels: { transcript_path: " /h/.claude/projects/x/a.jsonl\n" } }, { address: "2", labels: { transcript_path: 7 } }, { address: "3" }];
  expect(transcriptOf(terminalOf(terms, "1"))).toBe("/h/.claude/projects/x/a.jsonl");
  expect(transcriptOf(terminalOf(terms, "2"))).toBe("");
  expect(transcriptOf(terminalOf(terms, "3"))).toBe("");
  expect(terminalOf(terms, null)).toBeNull();
  expect(transcriptOf(terminalOf(terms, "9"))).toBe("");
});

test("astrolabe-timeline: the pane says why it can't show, and how to set the label", async () => {
  const { blocker } = await timelineModule();
  expect(blocker({ agent: null, on: null, path: "/p" })?.title).toBe("No agent in this tab");
  expect(blocker({ agent: { address: "1" }, on: "vps", path: "/p" })?.title).toBe("Only on this Mac");
  const none = blocker({ agent: { address: "1" }, on: null, path: "" });
  expect(none?.title).toBe("No transcript for this agent yet");
  expect(none?.body).toContain('hc label "$HC_TERMINAL_ID" transcript_path=');
  expect(blocker({ agent: { address: "1" }, on: null, path: "/p" })).toBeNull();
});

test("astrolabe-timeline: the heading names the agent like the Doc pane, and the clock offset is minutes east of UTC", async () => {
  const { agentName, utcOffsetMinutes } = await timelineModule();
  expect(agentName({ pane_name: "fix", tab_name: "tab", title: "t" }, "1")).toBe("fix");
  expect(agentName({ tab_name: "3", title: "claude" }, "1")).toBe("claude");
  expect(agentName({ tab_name: "PR trailers", title: "claude" }, "1")).toBe("PR trailers");
  expect(agentName(null, "1")).toBe("1");
  expect(utcOffsetMinutes({ getTimezoneOffset: () => 360 })).toBe(-360);
});

test("astrolabe-timeline: the list is Herdr's native view; no transcript text passes through the mod", async () => {
  const main = await Bun.file(new URL("../defaults/mods/astrolabe-timeline/main.js", import.meta.url)).text();
  expect(main).toContain('import { sessionTimeline } from "herdr-native";');
  for (const word of ["watchFolder", "fs/promises"]) expect(main).not.toContain(word);
  // The mod reads only its own files: timeline.json and the saved recaps, never the transcript.
  // Every call's argument, however deep its parentheses go, and one per call so none slips by.
  const reads = main.split("readTextFile(").slice(1).map((rest) => {
    let depth = 1, i = 0;
    for (; depth > 0; i++) depth += rest[i] === "(" ? 1 : rest[i] === ")" ? -1 : 0;
    return rest.slice(0, i - 1);
  });
  expect(reads.length).toBe(3);
  for (const arg of reads) expect(arg, arg).toMatch(/^(configPath\(appHome\(\)\)|recapFiles\(appHome\(\), session\)\.record|file)$/);
  // One program runs: the recap command, with the time limit.
  expect([...main.matchAll(/\bexec\w*\(|\bgo\.(must|exec)\(/g)].length).toBe(1);
  expect(main).toContain("limit: RECAP_TIMEOUT");
});

test("astrolabe-timeline: the recap runs a tool-less command, or timeline.json's when it names one", async () => {
  const { RECAP_DEFAULT, parseConfig, fillArgv, sessionOf, recapFiles } = await timelineModule();
  expect(RECAP_DEFAULT.slice(0, -1)).toEqual(["claude", "-p", "--no-session-persistence", "--model", "sonnet", "--setting-sources", "user", "--settings", '{"disableAllHooks":true}', "--tools", "", "--strict-mcp-config", "--disallowedTools", "mcp__*", "--"]);
  expect(parseConfig(null)).toEqual({ argv: RECAP_DEFAULT });
  expect(parseConfig("{}")).toEqual({ argv: RECAP_DEFAULT });
  expect(parseConfig('{"recap": ["claude", "-p", "/recap"]}')).toEqual({ argv: ["claude", "-p", "/recap"] });
  for (const bad of ["nope", '{"recap": []}', '{"recap": "claude"}', '{"recap": [1]}', '{"recap": [" "]}']) expect(parseConfig(bad).error, bad).toBeTruthy();
  const id = "0b1c2d3e-4f50-4a61-8b72-c3d4e5f60718";
  const path = `/u/.claude/projects/-w/${id}.jsonl`;
  expect(sessionOf(path)).toBe(id);
  expect(sessionOf("C:\\u\\projects\\w\\" + id + ".jsonl")).toBe(id);
  for (const bad of ["", `/u/${id}.json`, `/u/x${id}.jsonl/`, `/u/projects/../w/${id}.jsonl`, `/u/other/w/${id}.jsonl`, `--settings=/u/projects/w/${id}.jsonl`, `u/projects/w/${id}.jsonl`, null]) expect(sessionOf(bad), String(bad)).toBeNull();
  expect(fillArgv(["c", "--resume", "{transcript}", "s={session}"], { transcript: path, session: id })).toEqual(["c", "--resume", path, `s=${id}`]);
  // A value is inserted as is: no `$&` pattern, no second pass over an inserted value.
  expect(fillArgv(["{transcript}|{session}"], { transcript: "/a/$&{session}", session: "s$1" })).toEqual(["/a/$&{session}|s$1"]);
  expect(recapFiles("/h", id)).toEqual({ record: `/h/astrolabe/recaps/${id}.json`, full: `/h/astrolabe/recaps/${id}.md` });
});

test("astrolabe-timeline: a stopped recap's late answer is dropped, and another session's recap is not held up", async () => {
  const rules = await timelineModule();
  const ends: ((r: unknown) => void)[] = [];
  let cancelled = 0;
  const saved: string[] = [];
  const env = {
    ...rules,
    appHome: () => "/h",
    readTextFile: async (file: string) => (file.endsWith(".digest.txt") ? "User: fix it" : null),
    writeTextFile: async (file: string) => { saved.push(file); },
    execStoppable: () => Object.assign(new Promise((r) => ends.push(r)), { cancel: () => { cancelled++; } }),
  };
  const { Timeline } = await load("astrolabe-timeline", ["Timeline"], env);
  const view = new Timeline();
  view.init({}, { spawn() {} });
  const tasks: Promise<unknown>[] = [];
  const cx = { notify() {}, spawn: (f: (cx: unknown) => Promise<unknown>) => tasks.push(f(cx)) };
  const settle = () => new Promise((r) => setTimeout(r, 0));
  const transcript = (s: string) => `/u/.claude/projects/-w/${s}.jsonl`;
  const [a, b] = ["0b1c2d3e-4f50-4a61-8b72-c3d4e5f60718", "1b1c2d3e-4f50-4a61-8b72-c3d4e5f60718"];
  const recap = (session: string) => view.recaps.of(session).start(cx, { transcript: transcript(session), session, folder: null });
  expect([recap(a), recap(a), recap(b)]).toEqual([true, false, true]);
  await settle();
  expect(ends.length).toBe(2);
  view.session = a;
  view.recaps.of(a).stop(cx);
  expect(cancelled).toBe(1);
  expect([view.recaps.of(a).state, view.recaps.of(b).state]).toEqual(["stopping", "working"]);
  ends[0](null);
  await settle();
  expect(view.recaps.of(a).state).toBe("stopped");
  recap(a);
  await settle();
  ends[1]({ code: 0, stdout: "All done.", stderr: "" });
  await Promise.all(tasks.slice(0, 2)); // the third is a, going again
  expect(saved).toEqual([`/h/astrolabe/recaps/${b}.md`, `/h/astrolabe/recaps/${b}.json`]);
  expect([view.recaps.of(a).state, view.recaps.of(b).state]).toEqual(["working", "done"]);
  // The session shown is a's, so b's recap doesn't land on it.
  expect(view.record).toBeNull();
  // Stopped before its command started: none starts.
  recap(b);
  view.recaps.of(b).stop(cx);
  await settle();
  expect(ends.length).toBe(3);
});

test("astrolabe-timeline: while a recap is saving, a second one waits and Stop leaves the save alone; a failure reads as one sentence", async () => {
  const rules = await timelineModule();
  const writes: { file: string; done: () => void }[] = [];
  let started = 0, cancelled = 0, answer = { code: 0, stdout: "All done.", stderr: "" };
  const env = {
    ...rules,
    appHome: () => "/h",
    readTextFile: async (file: string) => (file.endsWith(".digest.txt") ? "User: fix it" : null),
    writeTextFile: (file: string) => new Promise<void>((done) => writes.push({ file, done })),
    execStoppable: () => { started++; return Object.assign(Promise.resolve(answer), { cancel: () => { cancelled++; } }); },
  };
  const { Timeline } = await load("astrolabe-timeline", ["Timeline"], env);
  const view = new Timeline();
  view.init({}, { spawn() {} });
  const tasks: Promise<unknown>[] = [];
  const cx = { notify() {}, spawn: (f: (cx: unknown) => Promise<unknown>) => tasks.push(f(cx)) };
  const settle = () => new Promise((r) => setTimeout(r, 0));
  const session = "0b1c2d3e-4f50-4a61-8b72-c3d4e5f60718";
  const recap = view.recaps.of(session), ask = { transcript: `/u/.claude/projects/-w/${session}.jsonl`, session, folder: null };
  view.session = session;
  recap.start(cx, ask);
  await settle();
  expect(writes.map((w) => w.file)).toEqual([`/h/astrolabe/recaps/${session}.md`]);
  expect(recap.start(cx, ask)).toBe(false);
  recap.stop(cx);
  expect([started, cancelled, recap.state]).toEqual([1, 0, "saving"]);
  writes[0].done();
  await settle();
  expect(writes.map((w) => w.file)).toEqual([`/h/astrolabe/recaps/${session}.md`, `/h/astrolabe/recaps/${session}.json`]);
  writes[1].done();
  await Promise.all(tasks);
  expect([recap.state, view.record.lead]).toEqual(["done", "All done."]);
  answer = { code: 1, stdout: "", stderr: "rate limited" };
  recap.start(cx, ask);
  await settle();
  expect([recap.state, recap.error]).toEqual(["failed", { says: "The recap command failed.", details: "rate limited" }]);
});

test("astrolabe-timeline: a saved recap keeps no images, so opening it fetches nothing", async () => {
  const { withoutImages } = await timelineModule();
  expect(withoutImages("a ![chart](https://x.example/p) b <img src='https://x.example/i'> c [link](https://x.example)"))
    .toBe("a !\\[chart](https://x.example/p) b &lt;img src='https://x.example/i'> c [link](https://x.example)");
  for (const form of ["![![x](https://e/a)](https://e/b)", "![a][r]\n\n[r]: https://e/x", "![r]\n\n[r]: https://e/x", "![a [b] c](https://e/x)", "![a]<img>(https://e/x)", "!<img>[a](https://e/x)"]) {
    const out = withoutImages(form);
    expect(out, form).not.toContain("![");
    expect(out, form).not.toContain("<");
  }
});

test("astrolabe-timeline: a recap's answer becomes a lead line and up to eight labelled bullets", async () => {
  const { parseRecap, readRecord } = await timelineModule();
  const text = "## Recap\n\n**Yes, one side quest**; one detour.\n\n- **Yours:** PR link in the toast\n* Found: the check never ran\n1. plain item\n- four\n- five\n";
  expect(parseRecap(text)).toEqual({
    lead: "Yes, one side quest; one detour.",
    items: [{ label: "Yours", text: "PR link in the toast" }, { label: "Found", text: "the check never ran" }, { label: "", text: "plain item" }, { label: "", text: "four" }, { label: "", text: "five" }],
  });
  expect(parseRecap("- only: bullets\n- two")).toEqual({ lead: "only: bullets", items: [{ label: "", text: "two" }] });
  expect(parseRecap("")).toBeNull();
  expect(parseRecap("# Heading only")).toBeNull();
  expect(parseRecap("a\u202eb\u0007c")?.lead).toBe("a b c");
  expect(parseRecap("x".repeat(400))?.lead.length).toBe(300);
  expect(parseRecap(`L\n${"- b\n".repeat(9)}`)?.items.length).toBe(8);
  // A long bullet stays whole, and a cut never leaves half a link.
  expect(parseRecap(`L\n- ${"y".repeat(500)}`)?.items[0].text.length).toBe(500);
  expect(parseRecap(`L\n- ${"y".repeat(590)} [a page](https://x.example/long)`)?.items[0].text).toBe(`${"y".repeat(590)}…`);
  expect(readRecord(JSON.stringify({ at: 5, lead: "L", items: [{ label: "a", text: "b" }, { label: 1 }] }))).toEqual({ at: 5, lead: "L", items: [{ label: "a", text: "b" }] });
  for (const bad of ["{", "null", '{"at": -1, "lead": "L", "items": []}', '{"at": 1, "lead": "", "items": []}', '{"at": 1, "lead": "L"}']) expect(readRecord(bad), bad).toBeNull();
});

test("astrolabe-timeline: what waits on the person comes apart from the rest, and a record names Claude only when Claude wrote it", async () => {
  const { RECAP_DEFAULT, madeAt, parts, readRecord, writerOf } = await timelineModule();
  expect(parts([{ label: "Waiting", text: "a" }, { label: "Left", text: "b" }, { label: "", text: "c" }]))
    .toEqual({ waiting: ["a"], rows: [{ label: "Left", text: "b" }, { label: "", text: "c" }] });
  expect([writerOf(RECAP_DEFAULT), writerOf(["/usr/local/bin/claude"]), writerOf(["codex"])]).toEqual(["Claude", "Claude", ""]);
  expect(readRecord('{"at": 1, "by": "Claude", "lead": "L", "items": []}')?.by).toBe("Claude");
  expect(readRecord('{"at": 9e15, "lead": "L", "items": []}')).toBeNull(); // no such date
  expect(readRecord('{"at": 1, "lead": "L", "items": [{"label": "", "text": "`f` __b__ [i](https://x.example/__init__.py)"}]}')?.items[0].text).toBe("f b [i](https://x.example/__init__.py)");
  expect(readRecord('{"at": 1, "by": "Mallory", "lead": "L", "items": []}')?.by).toBeUndefined();
  const at = Date.UTC(2026, 11, 26, 1, 5); // 7:05 PM the day before, six hours west
  expect(madeAt(at, at + 60_000, -360)).toBe("7:05 PM");
  expect(madeAt(at, at + 86_400_000, -360)).toBe("Dec 25, 7:05 PM");
  expect(madeAt(Date.UTC(2026, 0, 1, 0, 30), Date.UTC(2026, 0, 1, 9), 0)).toBe("12:30 AM");
});

test("astrolabe-timeline: a recap line holds words and https links, and every other mark shows as typed", async () => {
  const { linked, parseRecap, unlinked } = await timelineModule();
  // What the text view reads back: escaped punctuation as itself.
  const seen = (s: string) => linked(s).replace(/\\([!-/:-@[-`{-~])/g, "$1");
  expect(seen("See [the spec](https://x.example/a_b), then [this](http://x.example) or [run](file:///etc/x)"))
    .toBe("See [the spec](https://x.example/a_b), then this or run");
  expect(unlinked("See [the spec](https://x.example/a) now")).toBe("See the spec now");
  // Every mark in the words is escaped, `www.` and `a@b.c` too, so the text view makes nothing of them.
  expect(linked("<img src=x> # a | *b* [r] $1 www.x.example a@b.c"))
    .toBe("\\<img src\\=x\\> \\# a \\| \\*b\\* \\[r\\] \\$1 www\\.x\\.example a\\@b\\.c");
  expect([linked("- a"), linked("12. a"), linked("![a](https://x.example/p.png)")]).toEqual(["\\- a", "12\\. a", "\\![a](https://x.example/p.png)"]);
  // A bare address is a link with its scheme off; its sentence's full stop and brackets stay out.
  expect(seen("PR https://x.example/my_repo/3#a-1.")).toBe("PR [x.example/my_repo/3#a-1](https://x.example/my_repo/3#a-1).");
  expect(seen("<https://x.example/a>")).toBe("<[x.example/a](https://x.example/a)>");
  expect(seen("[A](https://x.example/A_(b))")).toBe("[A](https://x.example/A_(b))");
  expect(seen("https://x.example/s?ids[]=1&n=2 https://x.example/Xc_")).toBe("[x.example/s?ids[]=1&n=2](https://x.example/s?ids%5B%5D=1&n=2) [x.example/Xc_](https://x.example/Xc_)");
  expect(parseRecap("L\n- Merged **https://x.example/5** today")?.items[0].text).toBe("Merged https://x.example/5 today");
  // Words that look like an address say where the link goes, and one that hides its host is no link.
  expect(seen("[https://good.example/1](https://other.example/2)")).toBe("[other.example/2](https://other.example/2)");
  expect(seen("[good.example/login](https://other.example/2)")).toBe("[good.example/login (other.example)](https://other.example/2)");
  expect(seen("[localhost:3000/a](https://other.example/2) [1.1.1.1](https://other.example/2) [other.example](https://other.example/2)"))
    .toBe("[localhost:3000/a (other.example)](https://other.example/2) [1.1.1.1 (other.example)](https://other.example/2) [other.example](https://other.example/2)");
  expect(seen("[(https://good.example)](https://other.example/2)")).toBe("[(https://good.example) (other.example)](https://other.example/2)");
  expect(seen("[a](https://good.example@other.example/2)")).toBe("a");
  // Nothing in an address closes the link, opens math or an image, or is read as an entity.
  expect(linked("[a](https://x.example/$![)")).toBe("[a](https://x.example/%24%21%5B)");
  expect(linked("[a](https://x.example/?a=1&b=2)")).toBe("[a](https://x.example/?a=1\\&b=2)");
  expect(seen("https://www.x.example](https://other.example/)")).toBe("[www.x.example](https://www.x.example)]([other.example/](https://other.example/))");
  // The mark of a cut never joins an address before it. A cut leaves out the whole link it goes through.
  for (const link of ["https://x.example/pull/1234567", "[A](https://x.example/A_(bcdefgh))"]) {
    expect(parseRecap(`${"y".repeat(280)} ${link} z ${"z".repeat(50)}`)?.lead).toBe(`${"y".repeat(280)}…`);
  }
  expect(parseRecap(`${"y".repeat(272)} https://x.example/pull/12 and more words`)?.lead).toBe(`${"y".repeat(272)} https://x.example/pull/12…`);
  for (const by of [" ", ", "]) {
    const cut = parseRecap(`${"y".repeat(250)} https://x.example/12${by}https://x.example/${"3".repeat(40)} and more`)!.lead;
    expect(seen(cut)).toBe(`${"y".repeat(250)} [x.example/12](https://x.example/12)${by.trim()}…`);
  }
});

test("astrolabe-tabs: Web opens a blank person browser with only url, place and pane", async () => {
  const { toggleAction } = await tabsModule("toggles.js");
  const action = toggleAction("web", [tp("p1", "t1", { terminal: "1", focused: true })], [], null, "t1");
  expect(action).toEqual({ command: "browser.open", args: { url: "about:blank", place: "right", pane: "p1" } });
  expect(Object.keys(action.args).sort()).toEqual(["pane", "place", "url"]);
});

test("astrolabe-tabs: closing takes one pane of that kind, never a tab's last pane, and never an agent's browser", async () => {
  const { toggleAction, lonePane } = await tabsModule("toggles.js");
  const two = [tp("p1", "t1", { terminal: "1" }), tp("p2", "t1", { mod: "files" }), tp("p3", "t1", { mod: "files", focused: true })];
  expect(toggleAction("files", two, [], null, "t1")).toEqual({ command: "pane.close", args: { pane: "p3" } });
  expect(toggleAction("files", two.map((p) => ({ ...p, focused: false })), [], null, "t1")).toEqual({ command: "pane.close", args: { pane: "p3" } });
  // The tab's only pane: pane.close would close the tab, and a space's last tab the space.
  const lone = [tp("p2", "t1", { mod: "files" })];
  expect(lonePane(lone, "t1")).toBe(true);
  expect(toggleAction("files", lone, [], null, "t1")).toBeNull();
  expect(toggleAction("web", [tp("p4", "t1", { browser: "b1" })], [person("b1")], null, "t1")).toBeNull();
  // A person's browser closes; an agent-profile one (the relay session page) is left alone, so Web opens instead.
  const web = [tp("p1", "t1", { terminal: "1" }), tp("p4", "t1", { browser: "b1" })];
  expect(toggleAction("web", web, [person("b1")], null, "t1")).toEqual({ command: "browser.close", args: { browser: "b1" } });
  // One with several pages closes whole.
  const several = [web[0], { ...web[1], pages: [{ browser: "b1" }, { browser: "b2" }] }];
  expect(toggleAction("web", several, [person("b1"), person("b2")], null, "t1")).toEqual({ command: "pane.close", args: { pane: "p4" } });
  expect(toggleAction("web", web, [{ browser: "b1", profile: "agent", chrome: "full" }], null, "t1")?.command).toBe("browser.open");
  expect(toggleAction("web", web, [{ browser: "b1", profile: "person", chrome: "none" }], null, "t1")?.command).toBe("browser.open");
});

test("astrolabe-tabs: every command a toggle can send is one of four", async () => {
  const { TOGGLES, toggleAction } = await tabsModule("toggles.js");
  const tabs = [
    [tp("p1", "t1", { terminal: "1", focused: true })],
    [tp("p1", "t1", { terminal: "1" }), tp("p2", "t1", { mod: "files" }), tp("p3", "t1", { mod: "astrolabe-diff" }), tp("p4", "t1", { browser: "b1" })],
    [tp("p2", "t1", { mod: "files" })],
    [tp("m1", "t1", { mod: "astrolabe-needs-you" }), tp("p4", "t1", { browser: "b2" })],
  ];
  const browsers = [person("b1"), { browser: "b2", profile: "agent", chrome: "none" }];
  const sent = new Set<string>();
  for (const panes of tabs) for (const t of TOGGLES) {
    const action = toggleAction(t.key, panes, browsers, { folder: "/s", machine: null }, "t1");
    if (!action) continue;
    sent.add(action.command);
    // A close names only a pane of that toggle's own kind: never the Needs you pane or an agent's browser.
    if (action.command === "pane.close") expect(`${t.key} closes ${panes.find((p: any) => p.pane === action.args.pane)?.mod}`).toBe(`${t.key} closes ${t.mod}`);
    if (action.command === "browser.close") expect(browsers.find((b) => b.browser === action.args.browser)).toMatchObject({ profile: "person", chrome: "full" });
  }
  expect([...sent].sort()).toEqual(["browser.close", "browser.open", "pane.close", "pane.split"]);
});

test("astrolabe-tabs: agent squares are one per agent pane, colored from the theme by program", async () => {
  const { agentMarks, markColor } = await tabsModule("marks.js");
  const theme = { ansi3: "#333333", ansi4: "#444444", ansi5: "#555555", ansi6: "#666666" };
  const agent = (key: string) => ({ key, agent: true });
  const panes = [
    tp("p1", "t1", { program: agent("claude") }), tp("p2", "t1", { program: agent("codex") }), tp("p3", "t1", { program: { key: "nvim", agent: false } }),
    tp("p4", "t1", { program: agent("pi") }), tp("p5", "t1", { program: agent("gemini") }), tp("p6", "t2", { program: agent("claude") }),
  ];
  expect(agentMarks(panes, "t1", theme).map((m: any) => m.color)).toEqual(["#555555", "#666666", "#444444", "#333333"]);
  expect(agentMarks([tp("p3", "t3", { program: { key: "shell", agent: false } })], "t3", theme)).toEqual([]);
  expect(markColor("claude", theme)).toBe("#555555");
});

test("astrolabe-tabs: a tab with only mod panes is called after its pane", async () => {
  const { modName } = await tabsModule("marks.js");
  const mod = (id: string, tab: string, more: object) => tp(id, tab, { terminal: null, mod: "queue", title: "Work queue", name: null, focused: false, ...more });
  const queue = mod("p1", "t1", {}), doc = mod("p2", "t1", { mod: "doc", title: "Plan", focused: true });
  expect(modName([queue], "t1")).toBe("Work queue");
  expect(modName([queue, doc], "t1")).toBe("Work queue"); // the focus moving renames nothing
  expect(modName([mod("p1", "t1", { name: "Mine" })], "t1")).toBe("Mine");
  expect(modName([queue, tp("p3", "t1", { mod: undefined, terminal: "x" })], "t1")).toBe(null);
  expect(modName([queue, mod("p4", "t1", { mod: undefined, browser: "web", title: "A page" })], "t1")).toBe(null);
  expect(modName([queue], "t2")).toBe(null);
});

// FORK(astrolabe-tabs): the tab row reaches the app through a fixed set of imports, commands, layout
// ids and shared keys (CAM-2381). An allowlist, so a new power in any of its files turns this red:
// above all, nothing here may hide the approval blocks, write the relay state, or open an agent browser.
test("astrolabe-tabs: the tab row uses only its allowed imports, commands, layout ids and shared keys", async () => {
  const read = (p: string) => readFile(new URL("../defaults/mods/astrolabe-tabs/" + p, import.meta.url), "utf8");
  const readShared = (p: string) => readFile(new URL("../defaults/shared/" + p, import.meta.url), "utf8");
  const code = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const files: Record<string, string> = {};
  for (const f of ["main.js", "toggles.js", "marks.js", "idle.js", "screens.js"]) files[f] = code(await read(f));
  for (const f of ["sidebar.js", "cost.js", "parts.js", "blank.js"]) files[f] = code(await readShared(f));

  const SOURCES: Record<string, string[]> = {
    "main.js": ["gpui-kit", "gpui-base", "herdr", "astrolabe/sidebar.js", "./toggles.js", "./marks.js", "astrolabe/cost.js", "astrolabe/tokens.js", "astrolabe/parts.js", "./idle.js", "astrolabe/blank.js", "./screens.js"],
    "sidebar.js": ["herdr"],
    "parts.js": ["gpui-kit", "./tokens.js"], // FORK(astrolabe-parts)
    "idle.js": [], // FORK(astrolabe-tabs): whether a tab has anything running, pure
    "blank.js": [], // FORK(blank-shell): whether nobody used a shell, pure
    "screens.js": [], // FORK(astrolabe-tabs): which full screens stand as tabs, pure
    "toggles.js": [],
    "marks.js": [],
    // FORK(astrolabe-cost): the cost chip's rules, pure (CAM-2386).
    "cost.js": [],
  };
  const HERDR: Record<string, string[]> = {
    "main.js": ["spaces", "panes", "browsers", "run", "notify", "openOverlay", "theme", "window", "shared", "setShared", "layout", "layoutOptions", "settings", "terminals", "exec", "hc", "hasChildProcesses"],
    "sidebar.js": ["layout", "layoutOptions", "run", "setShared", "shared", "window"],
  };
  const COMMANDS = [
    "tab.select", "tab.move", "tab.rename", "tab.prev", "tab.next", "tab.close",
    "layout.show", "layout.hide", "layout.resize",
    "window.minimize", "window.maximize", "window.close",
    "astrolabe-projects.main", // a tab click leaves the home view (CAM-2799)
  ];
  // The four toggle commands are written only in toggles.js: main.js reaches them through the one
  // action.command call, so a literal pane.close there (a bare close takes the focused pane, maybe
  // an agent's terminal) fails here.
  // The cost chip's open command lives there too (costAction).
  const TOGGLE_COMMANDS = ["pane.split", "pane.close", "pane.focus", "browser.open", "browser.close", "astrolabe-cost.open"];
  // Home's tab: shows it, closes it, and the record of which (read only: screens.js imports nothing).
  const SCREEN_COMMANDS = ["astrolabe-projects.home", "astrolabe-projects.home_close", "astrolabe-projects.home_closed"];
  const allowed = (f: string, c: string) => f === "screens.js" ? SCREEN_COMMANDS.includes(c) : f === "toggles.js" ? TOGGLE_COMMANDS.includes(c) : COMMANDS.includes(c) || (f === "sidebar.js" && c === "sidebar.width") || (f === "main.js" && c === "space.colors") || (f === "blank.js" && c === "herdr.pinned"); // read only: the project hues, a terminal's pin label
  for (const [f, src] of Object.entries(files)) {
    // run is never bound to another name (an alias would slip past the run( scans below).
    const body = src.replace(/^\s*import\b[^;]*;/gm, "");
    expect(`${f}: ${body.match(/[=:(,]\s*run\b(?!\s*\()/)?.[0] ?? "none"}`).toBe(`${f}: none`);
    expect(`${f}: ${src.match(/\bimport\s*\*|\bimport\s*\(|^\s*export\b[^;\n]*\bfrom\b/m)?.[0] ?? "none"}`).toBe(`${f}: none`);
    const imports = src.match(/^\s*import\b[^;]*;/gm) ?? [];
    for (const i of imports) expect(i).toMatch(/^\s*import\s+(\{[^}]*\}|[A-Za-z_$][\w$]*)\s+from\s+"[^"]+";$/);
    const sources = imports.map((i) => i.match(/"([^"]+)";$/)?.[1] ?? "<unparsed>");
    expect(`${f}: ${sources.join(", ")}`).toBe(`${f}: ${SOURCES[f].join(", ")}`);
    const herdr = [...src.matchAll(/import\s*\{([^}]*)\}\s*from\s*"herdr"/g)].flatMap((m) => m[1].split(",").map((n) => n.trim()).filter(Boolean));
    expect(`${f}: ${herdr.join(", ")}`).toBe(`${f}: ${(HERDR[f] ?? []).join(", ")}`);
    // Every command-shaped string, in any quotes, is an allowed command (layout.select is not), or
    // the old shared sidebar width sidebar.js reads.
    for (const [, , c] of src.matchAll(/(["'`])([a-z][a-z-]*\.[a-z_]+)\1/g)) expect(`${f}: ${c}`).toBe(`${f}: ${allowed(f, c) ? c : "<not allowed>"}`);
    // run() takes a literal, a choice between two literals, or (once, in main.js) the toggle's action.
    for (const [, arg] of src.matchAll(/\brun\(\s*([^,)]+)/g)) {
      const ok = /^"[a-z][a-z-]*\.[a-z_]+"$/.test(arg.trim()) || /^[^"]+\?\s*"[a-z]+\.[a-z_]+"\s*:\s*"[a-z]+\.[a-z_]+"$/.test(arg.trim()) || (f === "main.js" && ["action.command", "s.open", "s.close"].includes(arg.trim()));
      expect(`${f}: run(${arg.trim()})`).toBe(`${f}: run(${ok ? arg.trim() : "<not a literal>"})`);
    }
    // Layout ids it names: the sidebar and the margin that stands in for it. Never the approval blocks.
    for (const [, id] of src.matchAll(/\bid:\s*"([^"]+)"/g)) expect(`${f}: id ${id}`).toBe(`${f}: id ${["sidebar", "sheet-left-margin"].includes(id) ? id : "<not allowed>"}`);
    // cost.js names the cost feed's two shared keys (astrolabe.cost.*); it imports nothing, so it
    // cannot write them, and main.js only reads the ledger (the setShared check below).
    const words = f === "cost.js" ? ["panel-body", "needs-you", "astrolabe-status", "astrolabe.state", "herdr-native"] : ["panel-body", "needs-you", "astrolabe-status", "astrolabe.", "herdr-native"];
    for (const word of words) expect(`${f}: ${src.includes(word) ? word : "clean"}`).toBe(`${f}: clean`);
    // Shared state it writes: only the sidebar's remembered width.
    // `key` is sidebar.js's own `const key = sidebarWidthKey()`, allowed there only.
    for (const [, key] of src.matchAll(/\bsetShared\(\s*([^,]+),/g)) expect(`${f}: setShared(${key.trim()})`).toBe(`${f}: setShared(${key.trim() === "sidebarWidthKey()" || (f === "sidebar.js" && key.trim() === "key") ? key.trim() : "<not allowed>"})`);
    // No browser it opens names a profile or chrome: it gets the person's, with full chrome.
    expect(`${f}: ${src.match(/\b(profile|chrome)\s*:/)?.[0] ?? "none"}`).toBe(`${f}: none`);
    // The only overlays are the tab's right-click menu, the End dialog its ✕ asks with and, when the tabs overflow, the tab picker
    // (the one cmd-p opens) to list them all.
    for (const [, o] of src.matchAll(/\bopenOverlay\(([^)]*)/g)) expect(o).toMatch(/^\{\s*mod:\s*("(menu|picker)"|"astrolabe-tab-batch", kind: "dialog", \.\.\.END_DIALOG, props: \{ part: "end", )/);
  }
  expect([...files["main.js"].matchAll(/\baction\.command\b/g)].length).toBe(1);
  expect([...files["main.js"].matchAll(/\bs\.(?:open|close)\b/g)].map(([m]) => m)).toEqual(["s.open", "s.close"]);
});

// The tab row's main.js and sidebar.js, imports replaced by stand-ins: every element records its id
// and the handlers it is given, and run() records each call with the element whose handler made it.
async function tabRowScene(scene: { theme?: Record<string, string>; panes: any[]; browsers?: any[]; fail?: string; platform?: string; sidebarHidden?: boolean; rowWidth?: number; clickCount?: number; event?: Record<string, unknown>; options?: Record<string, unknown>; scroll?: { viewport: number; content: number; offset?: number }; tabs?: any[]; zoom?: number; stack?: "main" | "first-open"; terminals?: any[]; screen?: string; ps?: string; shared?: Record<string, unknown> }) {
  const read = (p: string) => readFile(new URL("../defaults/mods/astrolabe-tabs/" + p, import.meta.url), "utf8");
  const strip = (s: string) => s.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export default class (\w+)/m, "class $1").replace(/^export /gm, "");
  const nodes: { id: string | null; handlers: [string, Function][]; texts: string[] }[] = [];
  const el = (): any => {
    const node = { id: null as string | null, handlers: [] as [string, Function][], texts: [] as string[] };
    nodes.push(node);
    const p: any = new Proxy(() => {}, {
      get: (_t, k) => {
        if (k === "id") return (v: string) => ((node.id = v), p);
        if (k === "child") return (v: unknown) => (typeof v === "string" && node.texts.push(v), p);
        if (k === "when") return (c: unknown, f: (e: any) => any) => (c ? f(p) : p);
        if (typeof k === "string" && k.startsWith("on_")) return (...a: any[]) => (node.handlers.push([k, a[a.length - 1]]), p);
        return () => p;
      },
    });
    return p;
  };
  const calls: { from: string; command: string; args: any }[] = [];
  let from = "render";
  const notes: any[] = [];
  const overlays: any[] = [];
  const herdr = {
    spaces: () => [{ id: "s1", active: true, folder: "/s", machine: null, tabs: scene.tabs ?? [{ id: "t1", name: "Work", active: true, status: "working" }, { id: "t2", name: "Other", active: false, status: "blocked" }] }],
    panes: () => scene.panes,
    browsers: () => scene.browsers ?? [],
    run: (command: string, args: any) => {
      if (command === scene.fail) throw new Error("refused");
      calls.push({ from, command, args });
      return null;
    },
    notify: (n: any) => notes.push(n),
    openOverlay: (o: any) => (overlays.push(o), "o1"),
    theme: () => scene.theme ?? new Proxy({}, { get: (_t, k) => (/^(needs|hue)/.test(String(k)) ? undefined : "#202020") }),
    window: () => ({ platform: scene.platform ?? "macos", titlebar: "none", buttons: true, fullscreen: false }),
    shared: (k: string) => scene.shared?.[k] ?? null,
    setShared: () => null,
    layout: () => ({ id: "root", children: [{ id: "sidebar", hidden: Boolean(scene.sidebarHidden), size: { px: 268 } }, { id: "sheet-left-margin", hidden: !scene.sidebarHidden },
      ...(scene.stack ? [{ id: "work-main", type: "stack", active: scene.stack, children: [{ id: "main" }, { id: "first-open", content: { mod: "astrolabe-asks", props: { part: "home" } } }] }] : [])] }),
    layoutOptions: () => scene.options ?? {},
    settings: () => ({ zoom: scene.zoom ?? 1 }),
    terminals: () => scene.terminals ?? [],
    hc: async () => ({ code: 0, stdout: scene.screen ?? "❯ make\nok\n❯\n" }),
    exec: async () => ({ code: 0, stdout: scene.ps ?? " 1\n" }),
  };
  const sidebarNames = ["SIDEBAR", "DEFAULT_SIDEBAR_WIDTH", "expanded", "findNode", "railWidth", "sidebarMode", "sidebarWidthKey", "resizeSidebar", "rememberWidth", "toggleSidebar", "hideSidebar", "showSidebar"];
  const sidebar = new Function(...Object.keys(herdr), `${strip(await readFile(new URL("../defaults/shared/sidebar.js", import.meta.url), "utf8"))}; return { ${sidebarNames.join(", ")} };`)(...Object.values(herdr));
  const toggles = await tabsModule("toggles.js");
  const marks = await tabsModule("marks.js");
  const cost = await import(new URL("../defaults/shared/cost.js", import.meta.url).href);
  const screens = await tabsModule("screens.js"), idle = await tabsModule("idle.js"), blank = await import(new URL("../defaults/shared/blank.js", import.meta.url).href);
  const ui = { View: class {}, div: el, svg: el, Button: { new: (id: string) => el().id(id) }, h_flex: el, Scrollbar: { horizontal: el }, ScrollHandle: { new: () => scene.scroll
    ? { viewport_size: () => ({ width: scene.scroll!.viewport, height: 35 }), content_size: () => ({ width: scene.scroll!.content, height: 35 }), offset: () => ({ x: scene.scroll!.offset ?? 0, y: 0 }), scroll_to_item() {} }
    : el() },
    // The fades' gradient: mods paint it through the window global, which main.js reads as globalThis.window.
    Background: { linear_gradient: () => null }, PathBuilder: { fill: el }, globalThis: { window: { paint_path: el } } };
  const env: Record<string, unknown> = { ...ui, ...herdr, ...sidebar, ...screens, ...idle, ...blank, ICON_WIDTH: toggles.ICON_WIDTH, chipShown: toggles.chipShown, litToggles: toggles.litToggles, lonePane: toggles.lonePane, shownToggles: toggles.shownToggles, toggleAction: toggles.toggleAction, lastTerminals: toggles.lastTerminals, costAction: toggles.costAction, costPane: toggles.costPane, agentMarks: marks.agentMarks, modName: marks.modName, LEDGER_KEY: cost.LEDGER_KEY, PACE_WARN: cost.PACE_WARN, chipText: cost.chipText, pace: cost.pace, spentToday: cost.spentToday };
  const Tabs = new Function(...Object.keys(env), `${strip(inlineTokens(await read("main.js")))}; return Tabs;`)(...Object.values(env));
  const row = new Tabs();
  let task: ((cx: any) => Promise<unknown>) | null = null;
  row.init({}, { spawn(body: (cx: any) => Promise<unknown>) { task = body; } });
  row.rowWidth = scene.rowWidth ?? 1400;
  const rendered = nodes.length;
  row.render({ notify() {} });
  const jobs: Promise<unknown>[] = [];
  const cx = { stop_propagation() {}, notify() {}, spawn: (f: any) => jobs.push(f(cx)) };
  const event = { click_count: scene.clickCount ?? 1, pressed_button: "left", delta: { y: 0 }, delta_lines: null, touch_phase: "ended", width: 1400, ...(scene.event ?? {}) };
  for (const node of nodes.slice()) for (const [, handler] of node.handlers) {
    from = node.id ?? "<no id>";
    handler(event, cx);
  }
  await Promise.all(jobs);
  return { calls, notes, row, task: () => task, ids: nodes.map((n) => n.id), nodes, overlays, clicks: (id: string) => nodes.filter((n) => n.id === id).flatMap((n) => n.handlers.filter(([k]) => k === "on_click")),
    // The size-change handlers of the first render: the scroll area's and every tab slot's.
    sizeHandlers: () => nodes.slice(rendered).filter((n) => n.id === "tab-scroll" || n.id?.startsWith("tab-slot-")).flatMap((n) => n.handlers.filter(([k]) => k === "on_size_change").map(([, h]) => h)) };
}

// FORK(astrolabe-tabs): Home is a tab: a click shows it, its ✕ closes it, and only it.
test("astrolabe-tabs: Home's tab opens and closes Home, and the pane toggles wait while Home covers the tab", async () => {
  const panes = [tp("p1", "t1", { terminal: "1", cwd: "/a", focused: true })];
  const press = (scene: any, id: string) => {
    let stopped = 0;
    scene.calls.length = 0;
    for (const [, click] of scene.clicks(id)) click({ click_count: 1 }, { stop_propagation: () => stopped++, notify() {} });
    return [scene.calls.map((c: any) => c.command), stopped];
  };
  const behind = await tabRowScene({ panes, stack: "main" });
  expect(press(behind, "screen-home")).toEqual([["astrolabe-projects.home"], 0]);
  // The ✕ sits on the tab: its press goes no further, or it would open Home as it closes it.
  expect(press(behind, "screen-close-home")).toEqual([["astrolabe-projects.home_close"], 1]);
  expect(behind.ids).toContain("toggle-diff");
  const front = await tabRowScene({ panes, stack: "first-open" });
  expect(front.clicks("screen-home")).toEqual([]);
  expect(press(front, "screen-close-home")[0]).toEqual(["astrolabe-projects.home_close"]);
  expect(front.ids.filter((id) => id?.startsWith("toggle-"))).toEqual([]);
  expect(front.ids).toContain("tab-t1");
  // Closed: gone, unless it is what shows. With no tab to go back to it has no ✕.
  const closed = { "astrolabe-projects.home_closed": true };
  expect((await tabRowScene({ panes, stack: "main", shared: closed })).ids).not.toContain("screen-home");
  const only = await tabRowScene({ panes: [], tabs: [], stack: "first-open", shared: closed });
  expect(only.ids).toContain("screen-home");
  expect(only.ids).not.toContain("screen-close-home");
  // A narrow window keeps the icon; another layout has no Home.
  const narrow = await tabRowScene({ panes, stack: "main", rowWidth: 500 });
  expect([narrow.ids.includes("screen-home"), narrow.ids.includes("screen-close-home")]).toEqual([true, false]);
  expect((await tabRowScene({ panes })).ids).not.toContain("screen-home");
});

// FORK(astrolabe-tabs): a tab's ✕ asks first when something runs in it, and never selects the tab.
test("astrolabe-tabs: a tab's close asks when something is running, and closes an idle one by name", async () => {
  const pane = tp("p1", "t2", { terminal: "1" });
  const idle = { address: "1", pid: 7, status: null, program: { shell: true }, foreground: { pid: 7, argv: ["-zsh"] } };
  const press = async (terminals: any[], panes: any[] = [pane], count = 1, more: any = {}) => {
    const scene = await tabRowScene({ panes, terminals, ...more }), jobs: Promise<unknown>[] = [];
    scene.calls.length = scene.overlays.length = 0;
    let stopped = 0;
    for (const [, click] of scene.clicks("tab-close-t2")) click({ click_count: count }, { stop_propagation: () => stopped++, notify() {}, spawn: (f: any) => jobs.push(f({})) });
    await Promise.all(jobs);
    // The release reaches the tab as well, with no press of its own.
    scene.row.pressed = null;
    for (const [k, up] of scene.nodes.filter((n: any) => n.id === "tab-t2" || n.id === "tab-slot-t2").flatMap((n: any) => n.handlers)) if (k === "on_mouse_up") up({}, {});
    expect(stopped).toBe(1);
    return { calls: scene.calls.map(({ command, args }: any) => [command, args]), asks: scene.overlays };
  };
  const asks = [{ mod: "astrolabe-tab-batch", kind: "dialog", width: 400, height: 260, modal: true, props: { part: "end", tabs: ["t2"], name: "Terminal", names: ["Terminal"] } }];
  const RUNNING: Record<string, any[]> = {
    "an agent": [{ ...idle, status: "idle", program: { agent: true, shell: false }, foreground: { pid: 7, argv: ["claude"] } }],
    "a program": [{ ...idle, foreground: { pid: 9, argv: ["vim"] } }],
    "a script, which is a shell too": [{ ...idle, foreground: { pid: 9, argv: ["bash", "deploy.sh"] } }],
    "a shell started on a script": [{ ...idle, foreground: { pid: 7, argv: ["bash", "deploy.sh"] } }],
    "a shell with a helper agent": [idle, { address: "2", parent: "1", status: "working" }],
    "nothing known in front": [{ ...idle, foreground: undefined }],
    "a terminal not listed yet": [],
  };
  for (const [name, terminals] of Object.entries(RUNNING)) expect([name, await press(terminals)]).toEqual([name, { calls: [], asks }]);
  const closed = { calls: [["tab.close", { id: "t2" }]], asks: [] };
  expect(await press([idle])).toEqual(closed);
  expect(await press([], [tp("p1", "t2", { terminal: null, mod: "files" })])).toEqual(closed);
  // A shell nobody typed in is held too, with no notice: a cleared one looks the same. One with a job in its background says so.
  const screen = "~/code\n❯\n";
  expect(await press([idle], [pane], 1, { screen })).toEqual({ calls: [["tab.close", { id: "t2", quiet: true }]], asks: [] });
  expect(await press([idle], [pane], 1, { screen, ps: " 1\n 7\n" })).toEqual(closed);
  expect(await press([idle], [pane, tp("p2", "t2", { terminal: null, mod: "files" })], 1, { screen })).toEqual(closed);
  for (const mod of ["astrolabe-tabs", "park-pane"]) {
    expect(await readFile(new URL(`../defaults/mods/${mod}/main.js`, import.meta.url), "utf8")).toContain('from "astrolabe/blank.js"');
  }
  // A double-click's second press lands on whatever slid under the pointer.
  expect(await press([idle], [pane], 2)).toEqual({ calls: [], asks: [] });
  const batch = await readFile(new URL("../defaults/mods/astrolabe-tab-batch/main.js", import.meta.url), "utf8");
  expect(batch).toContain("END_DIALOG = { width: 400, height: 260, modal: true }");
});

// CAM-2591: the row remembers the terminal focused last, so a toggle clicked while a mod pane has
// focus pins that terminal's folder, not the tab's first terminal's.
test("astrolabe-tabs: a toggle clicked with a mod pane focused pins the terminal focused last", async () => {
  const panes = [tp("p1", "t1", { terminal: "1", cwd: "/a" }), tp("p2", "t1", { terminal: "2", cwd: "/b", focused: true })];
  const scene = await tabRowScene({ panes });
  // The person moves to a Files pane in the same tab; the row draws again.
  panes.splice(0, panes.length, tp("p1", "t1", { terminal: "1", cwd: "/a" }), tp("p2", "t1", { terminal: "2", cwd: "/b" }), tp("f1", "t1", { mod: "files", focused: true }));
  scene.row.render({ notify() {} });
  scene.calls.length = 0;
  const [[, click]] = scene.clicks("toggle-diff").slice(-1);
  click({ click_count: 1 }, { stop_propagation() {}, notify() {} });
  expect(scene.calls).toEqual([{ from: expect.any(String), command: "pane.split", args: expect.objectContaining({ pane: "f1", props: expect.objectContaining({ folder: "/b" }) }) }]);
});

// FORK(astrolabe-tabs): the all-tabs button (overflow). Every handler reading one layout agrees,
// and a tab count change with no size change still gets a recheck.
test("astrolabe-tabs: overflow handlers reading one layout agree on the all-tabs button", async () => {
  const scroll = { viewport: 300, content: 310 };
  const scene = await tabRowScene({ panes: [], scroll });
  const handlers = scene.sizeHandlers();
  expect(handlers.length).toBeGreaterThan(1);
  const cx = { notify() {} };
  // The first layout had no button drawn: every handler reading it says overflow (a second
  // handler used to add the allowance after the first flipped the flag, and flip it back).
  for (const h of handlers) { h({ width: 300, height: 35 }, cx); expect(scene.row.overflow).toBe(true); }
  // The next layout draws the button, so the area is narrower; with the allowance the tabs still
  // overflow, so every handler keeps it on. (Only the first loop above goes red on a revert.)
  scene.row.render(cx);
  scroll.viewport = 263;
  for (const h of handlers) { h({ width: 263, height: 35 }, cx); expect(scene.row.overflow).toBe(true); }
});

test("astrolabe-tabs: a closed trailing tab rechecks overflow with no size change", async () => {
  const tabs = [{ id: "t1", name: "Work", active: true }, { id: "t2", name: "A", active: false }, { id: "t3", name: "B", active: false }, { id: "t4", name: "C", active: false }];
  const scroll = { viewport: 300, content: 450 };
  const scene = await tabRowScene({ panes: [], scroll, tabs });
  for (const h of scene.sizeHandlers()) h({ width: 300, height: 35 }, { notify() {} });
  scene.row.render({ notify() {} });
  expect(scene.row.overflow).toBe(true);
  // The task waits for render to signal a count change, sleeps a frame, then rechecks, and goes
  // on rechecking until the count holds still across a sleep.
  let notified = 0;
  const slept: (() => void)[] = [];
  const cx = { sleep: () => new Promise<void>((r) => slept.push(r)), notify: () => notified++ };
  const flush = async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); };
  void scene.task()!(cx);
  await flush();
  // A trailing tab closes. Nothing changed size, so no size handler runs; the tabs still overflow.
  tabs.pop();
  scroll.content = 400;
  scene.row.render({ notify() {} });
  await flush();
  expect(slept.length).toBe(1);
  // Another closes during that sleep: the first recheck still sees overflow, and the count moved,
  // so a second sleep starts.
  tabs.pop();
  scene.row.render({ notify() {} });
  slept.shift()!();
  await flush();
  expect(scene.row.overflow).toBe(true);
  expect(slept.length).toBe(1);
  // By the second recheck the tabs fit in the drawn area plus the allowance.
  scroll.content = 280;
  slept.shift()!();
  await flush();
  expect(scene.row.overflow).toBe(false);
  expect(notified).toBe(1);
  expect(slept.length).toBe(0);
});

// CAM-2811: a clipped end of the row fades into the row's color, on that side only, and the
// all-tabs button says how many tabs there are and still opens the tab picker.
test("astrolabe-tabs: a fade marks each clipped end of the row, and none while every tab fits", async () => {
  const tabs = Array.from({ length: 13 }, (_, i) => ({ id: `t${i + 1}`, name: `Tab ${i + 1}`, active: i === 0 }));
  // What one layout shows, read the way the size handlers read it, then drawn.
  const drawnAt = async (scroll: { viewport: number; content: number; offset: number }) => {
    const scene = await tabRowScene({ panes: [], scroll, tabs });
    // The scroll area takes the viewport's width; each slot its share of the content.
    for (const n of scene.nodes.filter((n) => n.id === "tab-scroll" || n.id?.startsWith("tab-slot-")))
      for (const [k, h] of n.handlers) if (k === "on_size_change") h({ width: n.id === "tab-scroll" ? scroll.viewport : scroll.content / tabs.length, height: 35 }, { notify() {} });
    const start = scene.nodes.length;
    scene.row.render({ notify() {} });
    const ids = scene.nodes.slice(start).map((n) => n.id);
    return { scene, fades: ["left", "right"].filter((side) => ids.includes(`tab-fade-${side}`)), ids };
  };
  expect((await drawnAt({ viewport: 600, content: 500, offset: 0 })).fades).toEqual([]);
  expect((await drawnAt({ viewport: 600, content: 1500, offset: 0 })).fades).toEqual(["right"]);
  expect((await drawnAt({ viewport: 600, content: 1500, offset: 400 })).fades).toEqual(["left", "right"]);
  expect((await drawnAt({ viewport: 600, content: 1500, offset: 900 })).fades).toEqual(["left"]);
  // No fade and no button with every tab in view.
  expect((await drawnAt({ viewport: 600, content: 500, offset: 0 })).ids).not.toContain("all-tabs");

  // A scroll changes no size: the scrollbar drag's mouse moves wake the recheck, which moves the fade.
  const scroll = { viewport: 600, content: 1500, offset: 0 };
  const { scene } = await drawnAt(scroll);
  const slept: (() => void)[] = [];
  let notified = 0;
  void scene.task()!({ sleep: () => new Promise<void>((r) => slept.push(r)), notify: () => notified++ });
  const flush = async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); };
  await flush();
  scroll.offset = 900;
  const before = scene.nodes.length;
  scene.row.render({ notify() {} });
  for (const node of scene.nodes.slice(before).filter((n) => n.id === "sheet-tab-row"))
    for (const [k, h] of node.handlers) if (k === "on_window_mouse_move") h({ pressed_button: "left" }, { notify() {} });
  await flush();
  expect(slept.length).toBe(1);
  slept.shift()!();
  await flush();
  expect(scene.row.edges).toEqual({ left: true, right: false });
  expect(notified).toBe(1);
});

// CAM-2811: scroll_to_item scrolls the least it can, so the active tab often sits flush against a
// clipped end; that end's fade would dim its label, so it is not drawn. The other end keeps its fade.
test("astrolabe-tabs: no fade lies over the active tab", async () => {
  // Thirteen 100 px tabs in a 600 px area; `active` is the shown tab's index, `offset` the scroll.
  const fadesAt = async (active: number, offset: number, zoom = 1) => {
    const tabs = Array.from({ length: 13 }, (_, i) => ({ id: `t${i + 1}`, name: `Tab ${i + 1}`, active: i === active }));
    const scene = await tabRowScene({ panes: [], scroll: { viewport: 600, content: 1300, offset }, tabs, zoom });
    // Size handlers get window px; the scroll handle reads in the script's px.
    for (const n of scene.nodes.filter((n) => n.id === "tab-scroll" || n.id?.startsWith("tab-slot-")))
      for (const [k, h] of n.handlers) if (k === "on_size_change") h({ width: (n.id === "tab-scroll" ? 600 : 100) * zoom, height: 35 }, { notify() {} });
    const start = scene.nodes.length;
    scene.row.render({ notify() {} });
    const ids = scene.nodes.slice(start).map((n) => n.id);
    return ["left", "right"].filter((side) => ids.includes(`tab-fade-${side}`));
  };
  // Tab 8 (700-800) flush at the right edge of 200-800, tabs hidden both ways: only the left fades.
  expect(await fadesAt(7, 200)).toEqual(["left"]);
  // Tab 6 flush right at offset 0 (the astrolabe-dark shot): nothing hidden left, so no fade at all.
  expect(await fadesAt(5, 0)).toEqual([]);
  // Tab 5 (400-500) in the middle: both ends fade.
  expect(await fadesAt(4, 200)).toEqual(["left", "right"]);
  // Tab 3 (200-300) flush at the left edge: only the right fades.
  expect(await fadesAt(2, 200)).toEqual(["right"]);
  // The active tab scrolled out of view leaves both fades.
  expect(await fadesAt(0, 200)).toEqual(["left", "right"]);
  // At 2x zoom the slots measure 200 window px each: still 100 px in the scroll handle's units.
  expect(await fadesAt(7, 200, 2)).toEqual(["left"]);
  expect(await fadesAt(4, 200, 2)).toEqual(["left", "right"]);
});

test("astrolabe-tabs: the all-tabs button reads \"13 tabs\" and opens the tab picker", async () => {
  const tabs = Array.from({ length: 13 }, (_, i) => ({ id: `t${i + 1}`, name: `Tab ${i + 1}`, active: i === 0 }));
  const scroll = { viewport: 600, content: 1500, offset: 0 };
  const scene = await tabRowScene({ panes: [], scroll, tabs });
  for (const h of scene.sizeHandlers()) h({ width: 600, height: 35 }, { notify() {} });
  const start = scene.nodes.length;
  scene.row.render({ notify() {} });
  const drawn = scene.nodes.slice(start);
  expect(drawn.filter((n) => n.id === "all-tabs-label").flatMap((n) => n.texts)).toEqual(["13 tabs"]);
  const [button] = drawn.filter((n) => n.id === "all-tabs");
  scene.overlays.length = 0;
  button.handlers.find(([k]) => k === "on_click")![1]({ click_count: 1 }, { stop_propagation() {}, notify() {} });
  expect(scene.overlays).toEqual([expect.objectContaining({ mod: "picker", kind: "popup" })]);
});

test("astrolabe-tabs: every click the row can make sends only allowed commands, and a close names only its own kind of pane", async () => {
  const TOGGLE_COMMANDS = ["pane.split", "pane.close", "pane.focus", "browser.open", "browser.close"];
  const MOD = { files: "files", diff: "astrolabe-diff" } as Record<string, string>;
  const agent = { agent: true, key: "claude" };
  const scenes = [
    // Every toggle off; the focused pane is an agent's terminal (what a bare close would take).
    { name: "off", panes: [tp("p1", "t1", { terminal: "1", cwd: "/a", focused: true, program: agent }), tp("p2", "t1", { terminal: "2", cwd: "/b" }), tp("p9", "t2", { terminal: "9", program: agent })],
      want: { "toggle-web": ["browser.open", "p1"], "toggle-diff": ["pane.split", "p1"], "toggle-files": ["pane.split", "p1"] } },
    // Every toggle on, beside an agent's terminal and an agent's browser.
    { name: "on", panes: [tp("p1", "t1", { terminal: "1", cwd: "/a", focused: true, program: agent }), tp("f1", "t1", { mod: "files" }), tp("c1", "t1", { mod: "astrolabe-diff" }), tp("w1", "t1", { browser: "b1" }), tp("w2", "t1", { browser: "b2" })],
      browsers: [person("b1"), { browser: "b2", profile: "agent", chrome: "full" }],
      want: { "toggle-web": ["browser.close", "b1"], "toggle-diff": ["pane.close", "c1"], "toggle-files": ["pane.close", "f1"] } },
    // The tab's only pane is a Files pane: its toggle has no click; the others still open.
    { name: "lone", panes: [tp("f1", "t1", { mod: "files", focused: true })],
      want: { "toggle-web": ["browser.open", "f1"], "toggle-diff": ["pane.split", "f1"], "toggle-files": null } },
    // FORK(scenes): a Diff pane a scene put off screen comes back, and doesn't count beside the agent.
    { name: "put away", panes: [tp("p1", "t1", { terminal: "1", focused: true, program: agent }), tp("c1", "t1", { mod: "astrolabe-diff", hidden: true })],
      want: { "toggle-web": ["browser.open", "p1"], "toggle-diff": ["pane.focus", "c1"], "toggle-files": ["pane.split", "p1"] } },
  ];
  // FORK(astrolabe-cost): the cost chip asks for the Cost pane, or closes this tab's Cost pane
  // (never the focused agent's terminal, never another tab's, never the tab's only pane).
  const chip = async (panes: any[]) => (await tabRowScene({ panes })).calls.filter((c) => c.from === "cost-chip").map((c) => `${c.command} ${c.args?.pane ?? ""}`.trim());
  expect(await chip(scenes[0].panes)).toEqual(["astrolabe-cost.open"]);
  expect(await chip([...scenes[0].panes, tp("k1", "t1", { mod: "astrolabe-cost" }), tp("k2", "t2", { mod: "astrolabe-cost" })])).toEqual(["pane.close k1"]);
  expect(await chip([tp("k1", "t1", { mod: "astrolabe-cost", focused: true })])).toEqual([]);
  // Chips switched off in the layout's options are not drawn (the cost chip included); the rest are.
  const off = await tabRowScene({ panes: scenes[0].panes, options: { chip_web: false, chip_diff: false, chip_cost: false } });
  for (const gone of ["toggle-web", "toggle-diff", "cost-chip", "cost-slot"]) expect(off.ids).not.toContain(gone);
  for (const kept of ["toggle-doc", "toggle-files", "toggle-queue"]) expect(off.ids).toContain(kept);
  const on = await tabRowScene({ panes: scenes[0].panes });
  for (const kept of ["toggle-web", "toggle-diff", "cost-chip"]) expect(on.ids).toContain(kept);
  // As the tree's click test on master: every command any fired handler (or render) sends is in one
  // allowed set, and the scenes reach every toggle command, so that check is not empty.
  const allowed = new Set([...TOGGLE_COMMANDS, "astrolabe-cost.open", "tab.select", "tab.move", "tab.rename", "tab.prev", "tab.next", "layout.show", "layout.hide", "layout.resize", "window.minimize", "window.maximize", "window.close", "astrolabe-projects.main", "tab.close"]);
  const seen = new Set<string>();
  for (const scene of scenes) {
    const { calls, clicks } = await tabRowScene(scene);
    for (const c of calls) seen.add(c.command);
    for (const [id, want] of Object.entries(scene.want)) {
      expect(`${scene.name} ${id}: ${clicks(id).length}`).toBe(`${scene.name} ${id}: ${want ? 1 : 0}`);
      const sent = calls.filter((c) => c.from === id);
      expect(`${scene.name} ${id}: ${sent.map((c) => `${c.command} ${c.args?.pane ?? c.args?.browser}`).join("; ")}`).toBe(`${scene.name} ${id}: ${want ? want.join(" ") : ""}`);
      for (const c of sent) {
        if (c.command === "pane.close") expect(`${id} closes ${scene.panes.find((p: any) => p.pane === c.args.pane)?.mod}`).toBe(`${id} closes ${MOD[id.slice(7)]}`);
        if (c.command === "browser.close") expect((scene.browsers ?? []).find((b) => b.browser === c.args.browser)).toMatchObject({ profile: "person", chrome: "full" });
        if (c.command === "pane.split") expect(c.args.mod).toBe(MOD[id.slice(7)]);
      }
    }
    // Only a tab's ✕ closes a tab: its own, by id, and never past the app's own question.
    for (const c of calls.filter((c) => c.command === "tab.close")) expect(`${c.from} ${JSON.stringify(c.args)}`).toBe(`${c.from} ${JSON.stringify({ id: c.from.slice("tab-close-".length) })}`);
    // Nothing else (render, tabs, caption buttons, the sidebar, the wheel) sends a toggle command.
    for (const c of calls.filter((c) => !c.from.startsWith("toggle-"))) expect(`${scene.name} ${c.from}: ${TOGGLE_COMMANDS.includes(c.command) ? c.command : "ok"}`).toBe(`${scene.name} ${c.from}: ok`);
    expect(calls.filter((c) => c.from === "render").length).toBeLessThan(3);
  }
  expect([...seen].filter((c) => !allowed.has(c))).toEqual([]);
  for (const c of [...TOGGLE_COMMANDS, "tab.select", "window.close"]) expect(seen.has(c)).toBe(true);
});

// CAM-2591: the scene's default wheel event has a zero delta and returns early; these reach run().
test("astrolabe-tabs: a real wheel turn sends only tab.prev or tab.next", async () => {
  const panes = [tp("p1", "t1", { terminal: "1", cwd: "/a", focused: true, program: { agent: true, key: "claude" } })];
  for (const [event, want] of [
    [{ delta_lines: { y: 1 } }, "tab.prev"],
    [{ delta_lines: { y: -1 } }, "tab.next"],
    [{ delta: { y: 40 }, touch_phase: "started" }, "tab.prev"],
    [{ delta: { y: -40 }, touch_phase: "started" }, "tab.next"],
  ] as const) {
    const { calls } = await tabRowScene({ panes, event });
    const wheel = calls.filter((c) => c.command === "tab.prev" || c.command === "tab.next");
    expect(`${JSON.stringify(event)}: ${wheel.map((c) => c.command).join(",")}`).toBe(`${JSON.stringify(event)}: ${want}`);
    // Nothing else the wheel's node sends.
    const from = wheel[0]?.from;
    expect(calls.filter((c) => c.from === from).map((c) => c.command)).toEqual([want]);
  }
});

test("astrolabe-tabs: the row's other states (sidebar hidden, Windows, narrow, a double click) send no toggle command outside a toggle", async () => {
  const TOGGLE_COMMANDS = ["pane.split", "pane.close", "pane.focus", "browser.open", "browser.close"];
  const panes = [tp("p1", "t1", { terminal: "1", cwd: "/a", focused: true, program: { agent: true, key: "claude" } }), tp("f1", "t1", { mod: "files" })];
  for (const state of [
    { sidebarHidden: true, platform: "windows" },
    { sidebarHidden: true, platform: "linux", rowWidth: 300 },
    { platform: "macos", clickCount: 2 },
  ]) {
    const { calls, ids } = await tabRowScene({ panes, ...state });
    const name = JSON.stringify(state);
    if (state.sidebarHidden) expect(`${name}: ${ids.includes("restore-sidebar")}`).toBe(`${name}: true`);
    if (state.clickCount === 2) expect(calls.some((c) => c.command === "tab.rename")).toBe(true);
    for (const c of calls.filter((c) => !c.from.startsWith("toggle-"))) expect(`${name} ${c.from}: ${TOGGLE_COMMANDS.includes(c.command) ? c.command : "ok"}`).toBe(`${name} ${c.from}: ok`);
  }
});

test("astrolabe-tabs: a toggle the host refuses says so in a toast", async () => {
  const { calls, notes } = await tabRowScene({ panes: [tp("p1", "t1", { terminal: "1", focused: true })], fail: "pane.split" });
  expect(calls.filter((c) => c.command === "pane.split")).toEqual([]);
  expect(notes.map((n) => [n.title, n.level])).toEqual([["Doc: the pane did not change", "error"], ["Diff: the pane did not change", "error"], ["Files: the pane did not change", "error"], ["Queue: the pane did not change", "error"], ["Timeline: the pane did not change", "error"], ["Studio: the pane did not change", "error"], ["Folio: the pane did not change", "error"]]);
});

test("astrolabe-tabs: a Files or Changes pane a toggle opened stays on the folder it was opened for", async () => {
  for (const mod of ["files", "changes"]) {
    const env = (props: unknown) => ({
      spaces: () => [{ id: "s1", active: true, folder: "/space", machine: null }],
      panes: () => [{ pane: "p9", cwd: null }],
      // The new pane took focus: a mod pane, with no folder of its own.
      focused: () => ({ pane: "p9", terminal: null, cwd: null }),
      props: () => props, copyId: () => 1,
    });
    const pinned = (await load(mod, ["location"], env({ bare: true, folder: "/repo/a", on: "vps" }))).location();
    expect(`${mod}: ${pinned.cwd} on ${pinned.on}`).toBe(`${mod}: /repo/a on vps`);
    // Upstream's panel blocks pass no folder: they follow focus as before.
    const panel = (await load(mod, ["location"], env({ bare: true }))).location();
    expect(`${mod}: ${panel.cwd}`).toBe(`${mod}: /space`);
  }
});

test("astrolabe-tabs: the Needs you palette entry stays, the route to the queue the + used to reach", async () => {
  const manifest = JSON.parse(await readFile(new URL("../defaults/mods/astrolabe-needs-you/mod.json", import.meta.url), "utf8"));
  expect(manifest.commands.map((c: any) => c.command)).toContain("astrolabe-needs-you.open");
});

// FORK(astrolabe): astrolabe-agents, loaded with fork.js stubbed in.
async function forkJs(env: Record<string, unknown> = {}) {
  const source = (await readFile(new URL("../defaults/shared/agents-fork.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  const stubs = { div: () => ({}), approvalCard: () => ({}), props: () => ({}), shared: () => undefined, run: () => null, ...env };
  return new Function(...Object.keys(stubs), source + "; return { pairs, FORK_SORTS, needsPane };")(...Object.values(stubs));
}
async function astrolabeAgents(names: string[]) {
  const fork = await forkJs();
  return load("astrolabe-agents", names, { fork, shared: () => undefined, setShared: () => {} });
}

// FORK(astrolabe): the search-or-run field in a windowed app (CAM-2608).
test("astrolabe-agents: the tree draws the search field only where sheet-side's top row can't", async () => {
  const { searchInTree, paletteHint } = await astrolabeAgents(["searchInTree", "paletteHint"]);
  expect(searchInTree({ platform: "macos", fullscreen: false }, false)).toBe(true);
  expect(searchInTree({ platform: "macos", fullscreen: true }, false)).toBe(false);
  expect(searchInTree({ platform: "macos", fullscreen: false }, true)).toBe(false); // the rail
  expect(searchInTree({ platform: "linux", fullscreen: false }, false)).toBe(false);
  expect(searchInTree(null, false)).toBe(false);
  const bind = (keys: string) => [{ section: "global", action: "app.palette", keys }];
  expect(paletteHint(bind("cmd-shift-p"))).toBe("⇧⌘P");
  expect(paletteHint(bind("secondary-k"))).toBe("⌘K");
  expect(paletteHint(bind("win-alt-k"))).toBe("⌥⌘K");
  expect(paletteHint(bind("cmd-k cmd-p"))).toBeNull();
  expect(paletteHint([])).toBeNull();
  // The macOS key file is what the hint reads there.
  const mac = JSON.parse(await readFile(new URL("../defaults/keys.macos.json", import.meta.url), "utf8"));
  const key = Object.entries(mac.global ?? mac).find(([, a]) => a === "app.palette")?.[0];
  expect(paletteHint(bind(String(key)))).toBe("⇧⌘P");
});

test("astrolabe-agents: a lone agent in a named tab leads with the tab's name", async () => {
  const { paneLabel } = await astrolabeAgents(["paneLabel"]);
  const a = { address: "t1", title: "Settle the layout", program: { key: "claude", name: "Claude Code" }, pane_name: null };
  const named = { name: "Fix login", named: true };
  expect(paneLabel(a, named, "", true)).toBe("Fix login");
  expect(paneLabel(a, named, "Helper", true)).toBe("Fix login");
  expect(paneLabel({ ...a, pane_name: "api" }, named, "Helper", true)).toBe("api");
  // Sharing the tab: each row still names its own pane.
  expect(paneLabel(a, named, "Helper", false)).toBe("Helper");
  expect(paneLabel(a, named, "", false)).toBe("Settle the layout");
  // A tab nobody named says less than the agent does.
  expect(paneLabel(a, { name: "1", named: false }, "", true)).toBe("Settle the layout");
  expect(paneLabel({ ...a, title: "Claude Code" }, { name: "1", named: false }, "", true)).toBe("1");
  // A name of digits reads as a tab number, which a row replaces with the program's name.
  expect(paneLabel(a, { name: "2382", named: true }, "", true)).toBe("Settle the layout");
  // A tab named after the program says nothing about the session: its title wins (CAM-2577).
  expect(paneLabel({ ...a, title: "chief-of-staff" }, { name: "Claude Code", named: true }, "", true)).toBe("chief-of-staff");
  expect(paneLabel({ ...a, title: "chief-of-staff" }, { name: "claude code", named: true }, "", true)).toBe("chief-of-staff");
});

// A stubbed element chain for render-level checks: keeps ids, children, text and the sizes the
// height check reads; runs `when` branches but no input callbacks.
// Records ids, children, numeric css, any motion (`loop`, `spin`, `frames`) and click handlers.
function element() {
  const node: any = { id: "", children: [] as any[], css: {} as Record<string, number>, motion: [] as string[], handlers: {} as Record<string, Function> };
  const el: any = new Proxy(node, { get: (_, method) => {
    if (method === "node") return node;
    return (...args: any[]) => {
      if (method === "id") node.id = args[0];
      else if (method === "loop" || method === "spin" || method === "frames") node.motion.push(String(method));
      else if (typeof method === "string" && /^on_(click|mouse_down|mouse_up|mouse_move|window_mouse_move|window_mouse_up|key_down|hover)$/.test(method)) {
        node.handlers[method] = args[args.length - 1];
        if (args.length > 1) node.handlers[`${method}:${args[0]}`] = args[1];
      }
      else if (method === "bg") node.fill = args[0];
      else if (method === "child") node.children.push(args[0]?.node ?? args[0]);
      else if (method === "children") node.children.push(...args[0].map((c: any) => c?.node ?? c));
      else if (method === "when" && args[0]) args[1](el);
      else if (method === "tooltip") node.tooltip = args[0];
      else if (method === "trigger" || method === "content") node.children.push(args[0]?.node ?? args[0]); // FORK(sidebar-strip): a HoverCard's two parts
      else if (typeof args[0] === "number") node.css[String(method)] = args[0];
      return el;
    };
  } });
  return el;
}
const textOf = (node: any): string => (typeof node === "string" ? node : (node?.children ?? []).map(textOf).join(" "));
const nodesOf = (node: any): any[] => (node && typeof node === "object" ? [node, ...node.children.flatMap(nodesOf)] : []);

// FORK(astrolabe): the sidebar tree (CAM-2380), drawn by the real main.js with tree.js and fork.js
// inlined, against a stubbed element chain. `opts.width` sets the sidebar's width (under 160: the rail).
// `opts.workers`: sub-agents with a pane, each in a tab of its own (CAM-2577); `parent` reaches terminals() only.
type Worker = { address: string; space: string; tab: string; parent: string; // "" for an agent with no parent
  status?: string; pinned?: boolean; reason?: string; dismissed?: boolean };
// `opts.folded`: the space ids folded by hand (default ["s2"]: Other folded, Work open).
async function treeScene(opts: { theme?: Record<string, string>; width?: number; window?: object; outside?: unknown[]; helpers?: object[]; reversed?: boolean; workers?: Worker[]; otherName?: string; projects?: unknown; folded?: string[]; labels?: Record<string, object>; since?: Record<string, number>; sessions?: unknown[]; chatPanes?: object[]; trouble?: unknown; extraPanes?: object[]; stored?: Record<string, string>; only?: string; noBlocked?: boolean; otherMachine?: string; empty?: string; commands?: string[]; front?: string } = {}) {
  const { inlineForkImports } = await import("./fork/inline-fork-imports");
  const dir = new URL("../defaults/mods/astrolabe-agents/", import.meta.url);
  const source = (await inlineForkImports((await readFile(new URL("main.js", dir), "utf8")).replace(/\r\n/g, "\n"), dir))
    .replace(/^import .*;[^\n]*\n/gm, "").replace("export default class Agents", "class Agents");
  const claude = { name: "Claude Code", key: "claude", agent: true };
  const codex = { name: "Codex", key: "codex", agent: true };
  const agent = (address: string, space: string, tab: string, seq: number, program: object, extra = {}) => ({
    address, pane: `p-${address}`, tab, space, space_name: space === "s1" ? "Work" : "Other", program,
    title: `Task ${address}`, status: "idle", seq, ...extra,
  });
  // Work (shown): "Fix login" holds Claude and Codex, "Docs" holds one Claude, "Empty" none.
  // Other (folded): "Queue" holds a blocked and an idle agent, "Kept" a pinned one.
  const list = [
    agent("c1", "s1", "tA", 1, claude, { status: "working" }),
    agent("x1", "s1", "tA", 2, codex),
    agent("d1", "s1", "tB", 3, claude, { status: "done" }),
    agent("o1", "s2", "tO", 4, claude, { status: "blocked", reason: "permission" }),
    agent("o2", "s2", "tO", 5, codex),
    agent("p1", "s2", "tP", 6, claude, { pinned: true }),
  ];
  const workers = opts.workers ?? [];
  workers.forEach((w, i) => list.push(agent(w.address, w.space, w.tab, 10 + i, claude, { status: w.status ?? "working", pinned: w.pinned === true, reason: w.reason ?? null, dismissed: w.dismissed === true })));
  if (opts.only) list.splice(0, list.length, ...list.filter((a) => a.space === opts.only));
  if (opts.empty) list.splice(0, list.length, ...list.filter((a) => a.space !== opts.empty));
  const tab = (id: string, name: string, active: boolean) => ({ id, name, named: true, active });
  const workerTabs = (space: string) => workers.filter((w, i) => w.space === space && workers.findIndex((v) => v.tab === w.tab) === i).map((w) => tab(w.tab, `Worker ${w.address}`, false));
  const sp = [
    { id: "s1", name: "Work", folder: "/fixture/work", machine: null, active: true, tabs: [tab("tA", "Fix login", (opts.front ?? "tA") === "tA"), tab("tB", "Docs", opts.front === "tB"), tab("tE", "Empty", false), ...workerTabs("s1")] },
    { id: "s2", name: opts.otherName ?? "Other", folder: "/fixture/other", machine: opts.otherMachine ?? null, active: false, tabs: [tab("tO", "Queue", true), tab("tP", "Kept", false), ...workerTabs("s2")] },
  ];
  const parentOf = new Map(workers.map((w) => [w.address, w.parent]));
  // d1 has two helpers with no pane: one blocked (always its own row), one working (folds into the count).
  // z1 is a live terminal with no pane: parked, as are the two helpers.
  const terminals = [
    ...list.map((a) => ({ ...a, state: "live", labels: opts.labels?.[a.address] ?? {}, parent: parentOf.get(a.address) || null })),
    ...(opts.noBlocked ? [] : [{ address: "h1", parent: "d1", state: "live", status: "error", name: "helper-a", program: claude }]),
    { address: "h2", parent: "d1", state: "live", status: "working", name: "helper-b", program: claude },
    { address: "z1", state: "live", status: null, program: null },
    ...(opts.helpers ?? []),
  ];
  for (const a of list) if (opts.since?.[a.address]) (a as any).since = opts.since[a.address];
  if (opts.reversed) list.reverse();
  const orders: string[][] = [];
  const runs: [string, unknown][] = [];
  const written: Record<string, unknown> = {};
  const overlays: unknown[] = [];
  const notes: any[] = [];
  const stuck = new Set<string>(); // tabs the core won't move
  // The core's tab.move_to_space: a space with no tab left goes away.
  const moveTab = ({ id, space, index }: any) => {
    const from = sp.findIndex((s) => s.tabs.some((x) => x.id === id)), to = sp.find((s) => s.id === space);
    if (from < 0 || !to || stuck.has(id)) return;
    const [moved] = sp[from].tabs.splice(sp[from].tabs.findIndex((x) => x.id === id), 1);
    to.tabs.splice(index ? index - 1 : to.tabs.length, 0, moved);
    if (!sp[from].tabs.length) sp.splice(from, 1);
  };
  // FORK(tab-join): the core's tab.arrange with `from`: the joined tab goes, and "apart" puts it back.
  const joined = new Map<string, any>();
  const arrange = ({ id, from, how }: any) => {
    if (how === "apart") {
      const j = stuck.has(from) ? null : joined.get(from);
      if (!j) return;
      joined.delete(from);
      j.space.tabs.splice(j.at, 0, j.tab);
      return;
    }
    const space = sp.find((s) => s.tabs.some((x) => x.id === from));
    if (!space || stuck.has(from) || !sp.some((s) => s.tabs.some((x) => x.id === id))) return;
    const at = space.tabs.findIndex((x) => x.id === from);
    joined.set(from, { space, at, tab: space.tabs.splice(at, 1)[0] });
    if (!space.tabs.length) sp.splice(sp.indexOf(space), 1);
  };
  const inputs: any[] = [];
  const store = new Map<string, string>([["folded", JSON.stringify(opts.folded ?? ["s2"])], ...Object.entries(opts.stored ?? {})]);
  const svgEl = (path: string) => { const e = element(); e.node.svg = path; return e; };
  const reads: Record<string, number> = {}; // host reads by name (shared ones as `shared:<key>`)
  const read = (name: string) => { reads[name] = (reads[name] ?? 0) + 1; };
  const globals: Record<string, unknown> = {
    View: class {}, localStorage: { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v), removeItem: (k: string) => store.delete(k) },
    props: () => ({}), run: (command: string, args: unknown) => { runs.push([command, args]); if (command === "tab.move_to_space") moveTab(args); if (command === "tab.arrange") arrange(args); if (command === "pane.rename") { const own: any = list.find((a: any) => a.pane === (args as any).pane); if (own) own.pane_name = (args as any).name || null; } return null; }, agents: () => list, terminals: () => terminals,
    focused: () => null, spaces: () => sp, settings: () => ({ zoom: 1 }), notify: (n: unknown) => { notes.push(n); }, theme: () => opts.theme ?? {},
    shared: (k: string) => (read(`shared:${k}`), k === "fork.outside-agents" ? opts.outside ?? [] : k === "astrolabe.trouble" ? opts.trouble :  k === "layout" ? "astrolabe" : k === "astrolabe.projects" ? opts.projects : k === "astrolabe.sessions" ? opts.sessions : written[k]),
    home: () => "/home/me", keys: () => [{ section: "global", action: "layout.toggle:sidebar", keys: "cmd-b" }],
    setShared: (k: string, v: unknown) => { written[k] = v; }, setAgentOrder: (o: string[]) => orders.push(o),
    openOverlay: (spec: unknown) => { overlays.push(spec); }, window: () => opts.window ?? ({ platform: "linux" }), layout: () => ({ id: "sidebar", size: { px: opts.width ?? 268 }, terminal_menu: "astrolabe-menu" }),
    panes: () => (read("panes"), [...list.map((a: any) => ({ pane: a.pane, terminal: a.address, name: a.pane_name ?? null })), ...(opts.chatPanes ?? []), ...(opts.extraPanes ?? [])]), layoutOptions: () => ({}), machines: () => [{ name: null, layout: "ready" }],
    ScrollHandle: { new: () => ({ scroll_to_item() {} }) }, nextCommand: () => (opts.commands?.length ? Promise.resolve(opts.commands.shift()) : new Promise(() => {})),
    InputState: { new: ({ value }: any) => { const on: Record<string, any> = {}; const state = { text: value, on: (k: string, f: any) => { on[k] = f; }, fire: (k: string, cx: any) => on[k]?.(null, cx), focus() {}, blur() {}, release() {}, set_selected_range() {}, value: () => state.text }; inputs.push(state); return state; } },
    Input: { new: element }, HoverCard: { new: (id: string) => element().id(id) },
    copyId: () => 7, exec: opts.exec ?? (async () => ({ code: 0, stdout: "", stderr: "" })),
    approvalCard: element, div: element, image: element, svg: svgEl, h_flex: element, v_flex: element,
  };
  const Agents = new Function(...Object.keys(globals), `${source}; return Agents;`)(...Object.values(globals));
  const view = new Agents();
  view.init({}, { timer: { every() {} }, ...(opts.commands ? { spawn: (f: any) => f({ notify() {} }) } : {}) });
  const nodes = nodesOf(view.render({}).node);
  const ids = nodes.map((n) => n.id).filter((id: string) => /^(proj|grp|ag|sub)-/.test(id) && id !== "ag-list");
  const row = (id: string) => textOf(nodes.find((n) => n.id === id));
  // Draws again after a click changed the view's own state (the helper count's chevron).
  const redraw = () => {
    const again = nodesOf(view.render({}).node);
    return { nodes: again, ids: again.map((n) => n.id).filter((id: string) => /^(proj|grp|ag|sub)-/.test(id) && id !== "ag-list") };
  };
  return { nodes, ids, row, orders, written, runs, redraw, view, overlays, store, inputs, list, sp, notes, stuck, reads };
}

// A host read copies its whole answer into the VM, so a render asks once for what several rows read.
test("astrolabe-agents: a render reads panes() and Reduce motion once, however many rows ask", async () => {
  const workers = ["w1", "w2", "w3"].map((address) => ({ address, space: "s1", tab: `t-${address}`, parent: "", status: "blocked", reason: "permission" }));
  const sessions = [{ id: "sess_1", live: true, state: "working", topic: "Plan", harness: "claude", mode: "chat", space: "s1", createdAtMs: 1 }];
  const scene = await treeScene({ folded: [], workers, sessions, projects: { projects: [{ name: "spare", openable: true, folder: "/elsewhere" }] }, trouble: { crashed: {} } });
  expect(scene.ids).toEqual(expect.arrayContaining(["ag-w1", "ag-w2", "ag-w3", "ag-o1"])); // four blocked rows ask
  expect(scene.nodes.some((n: any) => n.id === "relay-chats")).toBe(true); // the Chats list read the panes too
  expect([scene.reads.panes, scene.reads["shared:a11y.reduceMotion"]]).toEqual([1, 1]);
  scene.redraw();
  expect([scene.reads.panes, scene.reads["shared:a11y.reduceMotion"]]).toEqual([2, 2]);
});

// Cameron, 2026-12-08: each project opens and folds on its own; showing one never folds another.
test("astrolabe-agents: projects fold on their own, a click on a folded one opens and shows it, and folds are kept", async () => {
  const scene = await treeScene({ folded: [] });
  // Nothing folded: both projects draw their rows, and only the shown one reads as shown.
  expect(scene.ids).toEqual(["proj-s1", "ag-d1", "sub-h1", "grp-tA", "ag-c1", "ag-x1", "grp-tE", "proj-s2", "ag-p1", "grp-tO", "ag-o1", "ag-o2"]);
  const cx = { stop_propagation() {}, notify() {} };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  // The chevron folds Work only; it runs no command and Other stays open.
  const runsBefore = scene.runs.length;
  at(scene.nodes, "fold-proj-s1").handlers.on_click({}, cx);
  expect(scene.runs.length).toBe(runsBefore);
  let again = scene.redraw();
  // Folded Work keeps d1, whose helper is blocked.
  expect(again.ids).toEqual(["proj-s1", "ag-d1", "sub-h1", "proj-s2", "ag-p1", "grp-tO", "ag-o1", "ag-o2"]);
  expect(JSON.parse(scene.store.get("folded")!)).toEqual(["s1"]);
  // A click on folded Work's row opens it and shows its space; Other is untouched.
  at(again.nodes, "proj-s1").handlers.on_click({}, cx);
  expect(scene.runs.at(-1)).toEqual(["space.select", { id: "s1" }]);
  again = scene.redraw();
  expect(again.ids).toEqual(["proj-s1", "ag-d1", "sub-h1", "grp-tA", "ag-c1", "ag-x1", "grp-tE", "proj-s2", "ag-p1", "grp-tO", "ag-o1", "ag-o2"]);
  expect(JSON.parse(scene.store.get("folded")!)).toEqual([]);
  // A click on an open project's row shows it and folds nothing.
  at(again.nodes, "proj-s2").handlers.on_click({}, cx);
  expect(scene.runs.at(-1)).toEqual(["space.select", { id: "s2" }]);
  expect(JSON.parse(scene.store.get("folded")!)).toEqual([]);
  // An open project's chevron points down, a folded one's right.
  expect(at(again.nodes, "fold-proj-s2").children[0].svg).toContain("chevron-down");
  expect(at(scene.nodes, "fold-proj-s1").children[0].svg).toContain("chevron-down");
});

// Cameron, 2026-12-11: a tab of two or more agents folds like a project: its row, a count, its most
// urgent mark; an agent in it that needs you still shows. Kept per tab.
test("astrolabe-agents: a tab of two or more agents folds to its row and keeps the ones that need you", async () => {
  const workers = [
    { address: "w1", space: "s1", tab: "tW", parent: "", status: "idle" },
    { address: "w2", space: "s1", tab: "tW", parent: "", status: "blocked" },
  ];
  const scene = await treeScene({ folded: [], workers });
  const cx = { stop_propagation() {}, notify() {} };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  // A one-agent tab has no chevron; a tab of two has one, pointing down.
  expect(at(scene.nodes, "fold-tab-tB")).toBeUndefined();
  expect(at(scene.nodes, "fold-tab-tA").children[0].svg).toContain("chevron-down");
  const runsBefore = scene.runs.length;
  at(scene.nodes, "fold-tab-tA").handlers.on_click({}, cx);
  at(scene.nodes, "fold-tab-tW").handlers.on_click({}, cx);
  expect(scene.runs.length).toBe(runsBefore);
  const again = scene.redraw();
  // Fix login folds to its row; tW keeps w2, which needs you.
  expect(again.ids).toEqual(expect.arrayContaining(["grp-tA", "grp-tW", "ag-w2"]));
  for (const gone of ["ag-c1", "ag-x1", "ag-w1"]) expect(again.ids).not.toContain(gone);
  expect(at(again.nodes, "fold-tab-tA").children[0].svg).toContain("chevron-right");
  expect(JSON.stringify(at(again.nodes, "grp-tA"))).toContain('"2"');
  expect(JSON.parse(scene.store.get("tabsFolded")!).sort()).toEqual(["tA", "tW"]);
  // The State view keeps its own folds, where a shared tab starts folded: tW still shows w2 only.
  scene.view.setView("state");
  const state = scene.redraw();
  expect(state.ids).toContain("grp-tW");
  expect(state.ids).toContain("ag-w2");
  expect(state.ids).not.toContain("ag-w1");
});

test("astrolabe-agents tree.js: a tab split by a pin counts only its own agents for a fold", async () => {
  const { buildTree, urgencyList } = await treeJs();
  const spaces = [{ id: "a", active: true, tabs: [{ id: "t1", active: true }] }];
  const ag = (address: string, extra = {}) => ({ address, space: "a", tab: "t1", status: "idle", ...extra });
  const runs = urgencyList(buildTree(spaces, [ag("1", { status: "blocked", pinned: true }), ag("2"), ag("3")]));
  const rest = runs.find((s: any) => s.status === "idle").items[0].group;
  expect([rest.members.length, rest.top, rest.needing]).toEqual([2, "idle", []]);
  const pins = runs.find((s: any) => s.status === "pinned").items[0].group;
  expect([pins.top, pins.needing.map((a: any) => a.address)]).toEqual(["blocked", ["1"]]);
});

test("astrolabe-agents: tabs of one state sort by the agent's own status time when agents() gives one", async () => {
  // o1 (blocked) and a blocked worker in its own tab of Other: the newer status time sorts first,
  // though the sidebar first saw both at once.
  const worker = { address: "w9", space: "s2", tab: "tW", parent: "", status: "blocked" };
  const older = await treeScene({ folded: [], workers: [worker], since: { o1: 1000, w9: 2000 } });
  expect(older.ids.filter((id: string) => ["ag-o1", "ag-w9"].includes(id))).toEqual(["ag-w9", "ag-o1"]);
  const newer = await treeScene({ folded: [], workers: [worker], since: { o1: 3000, w9: 2000 } });
  expect(newer.ids.filter((id: string) => ["ag-o1", "ag-w9"].includes(id))).toEqual(["ag-o1", "ag-w9"]);
});

// FORK(astrolabe-parts): a theme that names the look's colors draws the same rows, in the same order,
// with the same clicks: project names lose their squares, and needs you is a star.
test("astrolabe-agents: a theme with the look's colors changes how rows draw, not which rows, and keeps details for the pointer", async () => {
  const theme = JSON.parse(await readFile(new URL("../defaults/themes/astrolabe-dark.json", import.meta.url), "utf8")).colors;
  const clicks = (scene: { nodes: any[] }) => scene.nodes.filter((n) => n.handlers.on_click).map((n) => n.id).sort();
  for (const view of ["projects", "state"]) {
    const plain = await treeScene({ folded: [], stored: { view } });
    const look = await treeScene({ folded: [], stored: { view }, theme });
    expect(look.ids).toEqual(plain.ids);
    // The look has no header (the footer switches the view), and a helper count waits for the pointer.
    const later = (id: string) => /^(view-|fold-d1$)/.test(id);
    expect(clicks(look)).toEqual(clicks(plain).filter((id) => !later(id)));
    expect(look.nodes.some((n: any) => n.id === "agents-head")).toBe(false);
    const star = (scene: { nodes: any[] }) => nodesOf(scene.nodes.find((n) => n.id === "needs-o1")).some((n) => n.svg?.endsWith("star.svg"));
    expect([star(plain), star(look)]).toEqual([false, true]);
  }
  // One project, By state: an opened tab's agents sit a level under the tab.
  const opened = await treeScene({ only: "s1", stored: { view: "state", tabsOpen: '["tA"]' }, theme });
  opened.written["astrolabe.picked"] = ["tB"];
  const picking = opened.redraw().nodes;
  const at = (id: string) => picking.find((n: any) => n.id === id);
  expect([at("line-grp-tA").css.ml, at("line-ag-c1").css.ml]).toEqual([12, 24]);
  // Rows with no program icon name the programs in their tooltips: a tab's, and a helper's.
  expect(at("grp-tA").tooltip).toBe("Fix login · Claude Code · Codex");
  expect(picking.filter((n: any) => n.id.startsWith("sub-")).map((n: any) => [n.id, n.tooltip])).toEqual([["sub-h1", "Claude Code"]]);
  // FORK(astrolabe-steps): a planned agent's row has its step line; without the look it never does,
  // and a row that says why it waits keeps the room for its name unless the sidebar is wide.
  const plan = [{ name: "Find", state: "done" }, { name: "Fix it", state: "now" }, { name: "Test", state: "todo" }];
  const lineOf = async (opts: object, id: string, over = true) => {
    const scene = await treeScene({ folded: [], ...opts });
    scene.written["astrolabe.steps"] = { c1: plan, o1: plan };
    scene.nodes.find((n: any) => n.id === `line-${id}`)?.handlers.on_hover?.(over, { notify() {} });
    return nodesOf(scene.redraw().nodes.find((n: any) => n.id === id)).map((n) => n.tooltip).find((tip) => /steps done/.test(tip ?? ""));
  };
  expect(await lineOf({ theme }, "ag-c1")).toBe("1 of 3 steps done · On: Fix it");
  expect(await lineOf({ theme }, "ag-c1", false)).toBeUndefined();
  expect(await lineOf({}, "ag-c1")).toBeUndefined();
  expect([await lineOf({ theme }, "ag-o1"), await lineOf({ theme, width: 340 }, "ag-o1")]).toEqual([undefined, "1 of 3 steps done · On: Fix it"]);
  // At rest a row is its mark, then its name. Under the pointer it says why it waits, and a project
  // its count and chevron; the tooltip says why at any time.
  const cx = { notify() {}, stop_propagation() {} };
  const calm = await treeScene({ folded: [], theme });
  const find = (scene: { nodes: any[] }, id: string) => scene.nodes.find((n) => n.id === id);
  const said = (scene: { nodes: any[] }, id: string) => textOf(find(scene, id)).replace(/\s+/g, " ").trim();
  const unseen = (scene: { nodes: any[] }) => find(scene, "fold-proj-s1").css.opacity === 0;
  expect([said(calm, "ag-o1"), said(calm, "proj-s1"), unseen(calm)]).toEqual(["Task o1", "Work", true]);
  expect(find(calm, "ag-o1").tooltip).toBe("Task o1 · Approval · Claude Code");
  find(calm, "proj-s1").handlers.on_hover(true, cx);
  const over = calm.redraw();
  expect([said(over, "proj-s1"), unseen(over)]).toEqual(["Work 3", false]);
  find(over, "line-ag-d1").handlers.on_hover(true, cx);
  expect([find(calm, "fold-d1"), find(calm.redraw(), "fold-d1")].map(Boolean)).toEqual([false, true]);
  // The footer's view button is a command: each one switches to the other view.
  const switched = await treeScene({ theme, commands: ["view"] });
  await new Promise((done) => setTimeout(done, 0));
  expect(switched.store.get("view")).toBe("state");
  // A task line starts under the name, past the mark's column.
  const tasked = await treeScene({ folded: [], theme, labels: { d1: { task: "fix the login test" } } });
  expect(find(tasked, "task-d1").css.pl).toBe(33);
  // Parked is on Home, so the sidebar's foot has one row, astrolabe-asks' (Cameron 2026-12-26).
  expect(find(calm, "parked-row")).toBeUndefined();
  const folded = await treeScene({ theme });
  expect(nodesOf(folded.nodes.find((n) => n.id === "folded-needs-s2")).some((n) => n.svg?.endsWith("star.svg"))).toBe(true);
  // The rail draws too, with its star.
  const rail = await treeScene({ theme, width: 60 });
  expect(rail.nodes.some((n) => n.svg?.endsWith("star.svg"))).toBe(true);
});

// Cameron, 2026-12-21 (from a mock): a folded project says what it hides.
test("astrolabe-agents: a folded project shows a needs-you mark, how many work, its total and a finish", async () => {
  const text = (scene: { nodes: any[] }, id: string) => textOf(scene.nodes.find((n) => n.id === id)).replace(/\s+/g, " ").trim();
  const has = (scene: { nodes: any[] }, id: string) => scene.nodes.some((n) => n.id === id);
  // Other: o1 blocked, o2 and p1 idle. The mark has no number, also with a second agent blocked.
  const scene = await treeScene();
  expect(text(scene, "proj-s2")).toBe("Other ! 3");
  expect(has(scene, "folded-done-s2")).toBe(false);
  const more = await treeScene({ workers: [
    { address: "w1", space: "s2", tab: "tW1", parent: "", status: "blocked" }, { address: "w2", space: "s2", tab: "tW2", parent: "", status: "working" },
    { address: "w3", space: "s2", tab: "tW3", parent: "", status: "working" }, { address: "w4", space: "s2", tab: "tW4", parent: "", status: "done" },
  ] });
  expect(text(more, "proj-s2")).toBe("Other ! 2 working 7");
  // A finish shows beside both.
  expect(has(more, "folded-done-s2")).toBe(true);
  // Work, folded: c1 works and d1 finished; an open project keeps its plain count.
  const work = await treeScene({ folded: ["s1"], noBlocked: true });
  expect(text(work, "proj-s1")).toBe("Work 1 working 3");
  expect(has(work, "folded-done-s1")).toBe(true);
  expect(text(work, "proj-s2")).toBe("Other 3");
  // No count reads 0.
  expect(text(await treeScene({ empty: "s2" }), "proj-s2")).toBe("Other");
  // A crashed agent needs you too, as the State view counts it, and keeps its row.
  const crash = await treeScene({ only: "s1", trouble: { crashed: { "p-zz": { pane: "p-zz", terminal: "zz", space: "s2", tab: "tP", name: "zz" } } }, extraPanes: [{ pane: "p-zz", terminal: "zz", tab: "tP", space: "s2" }] });
  expect(text(crash, "proj-s2")).toBe("Other ! 1");
  expect(has(crash, "ag-zz")).toBe(true);
  // The machine gives way to the mark, so the name keeps its room.
  expect(text(await treeScene({ otherMachine: "vps" }), "proj-s2")).toBe("Other ! 3");
  expect(text(await treeScene({ otherMachine: "vps", empty: "s2" }), "proj-s2")).toBe("Other vps");
});

// Cameron, 2026-12-08: a "By state" view. Cameron, 2026-12-21: a heading per state, projects under it
// (from a mock; it replaces 2026-12-11's one list with no headers).
test("astrolabe-agents: the header switches to the state view, headed groups whose walk the keys follow", async () => {
  const scene = await treeScene();
  const cx = { stop_propagation() {}, notify() {} };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  // The header counts the agents and offers both views; the tree shows first.
  expect(textOf(at(scene.nodes, "agents-head"))).toContain("Agents 6");
  expect(scene.nodes.some((n) => n.id?.startsWith("rule-"))).toBe(false);
  const runsBefore = scene.runs.length;
  at(scene.nodes, "view-state").handlers.on_click({}, cx);
  expect(scene.runs.length).toBe(runsBefore);
  expect(scene.store.get("view")).toBe("state");
  let again = scene.redraw();
  // p1 is pinned and goes first; d1 needs you (its helper is blocked), then Queue (o1 blocked);
  // Fix login (working) last. Each run has a heading, and a label per project under it.
  // A shared tab is one row, folded: Queue still shows o1, which needs you; Fix login shows nothing more.
  expect(again.ids).toEqual(["ag-p1", "ag-d1", "sub-h1", "grp-tO", "ag-o1", "grp-tA"]);
  const heads = (nodes: any[]) => nodes.filter((n) => /^(run|in)-/.test(n.id ?? "")).map((n) => `${n.id}: ${textOf(n).replace(/\s+/g, " ").trim()}`);
  // Needs you counts d1 and o1, not o2 beside it; Working counts c1, not the idle x1 in its tab.
  expect(heads(again.nodes)).toEqual(["run-pinned: Pinned 1", "run-blocked: Needs you 2", "in-blocked-s1: Work", "in-blocked-s2: Other", "run-working: Working 1", "in-working-s1: Work"]);
  expect(again.nodes.some((n: any) => n.id?.startsWith("rule-"))).toBe(false);
  // A label does nothing on a click.
  expect(at(again.nodes, "in-blocked-s1").handlers?.on_click).toBeUndefined();
  // The pin shows on the row itself now.
  expect(again.nodes.some((n) => n.id === "pinned-p1")).toBe(true);
  // Rows sit one in, under their project's label; a tab's agents two in. Pinned rows sit flush.
  const ml = (id: string) => at(again.nodes, id)?.css.ml ?? 0;
  expect(["ag-p1", "ag-d1", "grp-tO", "ag-o1", "grp-tA"].map(ml)).toEqual([0, 12, 12, 24, 12]);
  // A tab row reads its own name and how many agents it holds.
  expect(textOf(at(again.nodes, "grp-tA"))).toContain("Fix login");
  expect(textOf(at(again.nodes, "grp-tA"))).toContain("2");
  // The label names the project, so a row doesn't.
  expect(textOf(at(again.nodes, "ag-d1"))).not.toContain("Work");
  // The keys walk the list in order.
  expect(scene.orders.at(-1)).toEqual(["p1", "d1", "o1", "o2", "c1", "x1"]);
  // The chevron opens a tab and it stays open; a click on the row selects the tab, opening nothing.
  at(again.nodes, "open-tab-tA").handlers.on_click({}, cx);
  again = scene.redraw();
  expect(again.ids.slice(-3)).toEqual(["grp-tA", "ag-c1", "ag-x1"]);
  expect(JSON.parse(scene.store.get("tabsOpen")!)).toEqual(["tA"]);
  // Any heading folds its group and keeps its count; the order the mod gives leaves out what it hides
  // (the app then puts those agents last).
  at(again.nodes, "run-blocked").handlers.on_click({}, cx);
  again = scene.redraw();
  expect(again.ids).toEqual(["ag-p1", "grp-tA", "ag-c1", "ag-x1"]);
  expect(heads(again.nodes)).toEqual(["run-pinned: Pinned 1", "run-blocked: Needs you 2", "run-working: Working 1", "in-working-s1: Work"]);
  expect(scene.orders.at(-1)).toEqual(["p1", "c1", "x1"]);
  expect(JSON.parse(scene.store.get("runsFolded")!)).toEqual(["frozen", "stale", "blocked"]);
  at(again.nodes, "run-blocked").handlers.on_click({}, cx);
  again = scene.redraw();
  expect(again.ids).toContain("ag-d1");
  // An idle tab last changed over 8 h ago goes in a folded group at the end; a click opens it.
  const old = await treeScene({ workers: [{ address: "w7", space: "s1", tab: "tW7", parent: "", status: "idle" }], since: { w7: 1 } });
  old.nodes.find((n) => n.id === "view-state").handlers.on_click({}, cx);
  let stale = old.redraw();
  expect(textOf(at(stale.nodes, "run-stale")).replace(/\s+/g, " ").trim()).toBe("Idle over 8h 1");
  expect(stale.ids).not.toContain("ag-w7");
  // Folded, the keys skip it too.
  expect(old.orders.at(-1)).not.toContain("w7");
  at(stale.nodes, "run-stale").handlers.on_click({}, cx);
  stale = old.redraw();
  expect(stale.ids.at(-1)).toBe("ag-w7");
  expect(JSON.parse(old.store.get("runsFolded")!)).toEqual(["frozen"]);
  // Opened, the keys walk it too.
  expect(old.orders.at(-1)).toContain("w7");
  at(stale.nodes, "run-stale").handlers.on_click({}, cx);
  expect(old.redraw().ids).not.toContain("ag-w7");
  expect(JSON.parse(old.store.get("runsFolded")!)).toEqual(["frozen", "stale"]);
  // A cold prompt cache freezes a recent idle agent; a warm one stays in Idle,
  // and so does a finish nobody has looked at, cold or not.
  const sec = Math.floor(Date.now() / 1000);
  const cache = await treeScene({
    workers: [["w1", "idle"], ["w2", "idle"], ["w3", "done"]].map(([address, status]) => ({ address, space: "s1", tab: `t${address}`, parent: "", status })),
    since: { w1: Date.now() - 1000, w2: Date.now() - 1000, w3: Date.now() - 1000 },
    labels: { w1: { cache_until: String(sec - 60) }, w2: { cache_until: String(sec + 1800) }, w3: { cache_until: String(sec - 60) } },
    stored: { view: "state", runsFolded: "[]" },
  });
  const inRun = (id: string, nodes: any[] = cache.nodes) => { const all = nodes.map((n) => n.id ?? ""); return all.slice(0, all.indexOf(id)).filter((x) => x.startsWith("run-")).at(-1); };
  expect(["ag-w1", "ag-w2", "ag-w3"].map((id) => inRun(id))).toEqual(["run-frozen", "run-idle", "run-idle"]);
  // Folded, Idle shows a dot while it holds a finish.
  expect(at(cache.nodes, "folded-done-idle")).toBeUndefined();
  at(cache.nodes, "run-idle").handlers.on_click({}, cx);
  expect(at(cache.redraw().nodes, "folded-done-idle")).toBeDefined();
  // With no expiry published, the row's own estimate decides (60 minutes for Claude). A helper still
  // working, with no pane of its own, keeps its cold agent in Idle.
  const guess = await treeScene({
    workers: [["w1", 61], ["w2", 5], ["w3", 61]].map(([address]) => ({ address: address as string, space: "s1", tab: `t${address}`, parent: "", status: "idle" })),
    helpers: [{ address: "h9", parent: "w3", state: "live", status: "working", name: "helper-c", program: { name: "Claude Code", key: "claude", agent: true } }],
    stored: { view: "state", runsFolded: "[]", changed: JSON.stringify(Object.fromEntries([["w1", 61], ["w2", 5], ["w3", 61]].map(([a, min]) => [a, { s: "idle", at: Date.now() - Number(min) * 60000 }]))) },
  });
  expect(["ag-w1", "ag-w2", "ag-w3"].map((id) => inRun(id, guess.nodes))).toEqual(["run-frozen", "run-idle", "run-idle"]);
  expect(textOf(at(guess.nodes, "ag-w1"))).not.toContain("cached"); // an expired cache says nothing
  expect(textOf(at(guess.nodes, "ag-w3"))).not.toContain("cached");
  // The old key, which could hold it open, is dropped: it starts folded.
  const before = await treeScene({ workers: [{ address: "w7", space: "s1", tab: "tW7", parent: "", status: "idle" }], since: { w7: 1 }, stored: { sections: JSON.stringify({ stale: false }), staleOpen: "1", view: "state" } });
  expect(before.ids).not.toContain("ag-w7");
  expect(before.store.has("sections") || before.store.has("staleOpen")).toBe(false);
  // A pinned agent that needs you says so in the heading: it never enters Needs you.
  const pinned = await treeScene({ workers: [{ address: "w8", space: "s1", tab: "tW8", parent: "", status: "blocked", pinned: true }], stored: { view: "state" } });
  expect(heads(pinned.nodes)[0]).toBe("run-pinned: Pinned 2 · 1 needs you");
  // A tab that is in Working only for a sub-agent under it counts that one.
  const sub = await treeScene({ workers: [{ address: "w6", space: "s1", tab: "tW6", parent: "d1", status: "working" }], stored: { view: "state" }, noBlocked: true });
  expect(heads(sub.nodes)).toContain("run-working: Working 2");
  // Two projects with one name add their folder; one still loading has a name to read.
  expect(heads((await treeScene({ otherName: "Work", stored: { view: "state" } })).nodes)).toContain("in-blocked-s2: Work other");
  expect(heads((await treeScene({ otherName: "", stored: { view: "state" } })).nodes)).toContain("in-blocked-s2: Loading…");
  // One project holding agents: no labels, and rows sit flush.
  const lone = await treeScene({ stored: { view: "state" }, only: "s1" });
  expect(heads(lone.nodes)).toEqual(["run-blocked: Needs you 1", "run-working: Working 1"]);
  expect(at(lone.nodes, "ag-d1").css.ml ?? 0).toBe(0);
  // A worker drawn under a pinned parent stays under it at the top.
  const busy = await treeScene({ workers: [{ address: "w5", space: "s2", tab: "tW5", parent: "p1", status: "working" }] });
  busy.nodes.find((n) => n.id === "view-state").handlers.on_click({}, cx);
  expect(busy.redraw().ids.slice(0, 2)).toEqual(["ag-p1", "sub-w5"]);
  // Back to the tree.
  at(again.nodes, "view-projects").handlers.on_click({}, cx);
  again = scene.redraw();
  expect(again.ids[0]).toBe("proj-s1");
  // The strip follows the tree whichever view is picked.
  const rail = await treeScene({ width: 60 });
  expect(rail.nodes.some((n) => n.id === "agents-head")).toBe(false);
});

test("astrolabe-agents: every row under a project sits in a level, so a lone agent never reads as a project", async () => {
  const { nodes } = await treeScene({ folded: [] });
  // A tab's name row starts after its line's 16 px check box slot (FORK(tab-batch)).
  const line = (id: string) => nodes.find((n) => n.id === `line-${id.replace("grp-", "tab-")}`);
  const ml = (id: string) => (line(id) ? line(id).css.ml + 16 : nodes.find((n) => n.id === id)?.css.ml ?? 0);
  // Projects at the edge; a lone agent and a tab's group row one level in; a tab's agents two.
  expect(["proj-s1", "ag-d1", "grp-tA", "ag-c1", "ag-x1", "grp-tE", "proj-s2", "ag-p1"].map((id) => `${id}:${ml(id)}`))
    .toEqual(["proj-s1:0", "ag-d1:12", "grp-tA:12", "ag-c1:24", "ag-x1:24", "grp-tE:12", "proj-s2:0", "ag-p1:12"]);
  // A pinned row carries the pin mark in the Projects view (Cameron, 2026-12-09); others don't.
  expect(nodes.some((n) => n.id === "pinned-p1")).toBe(true);
  expect(nodes.some((n) => n.id === "pinned-o1")).toBe(false);
  // An open project counts its agents beside its chevron, as a state section does (2026-12-09).
  expect(textOf(nodes.find((n) => n.id === "proj-s1")).replace(/\s+/g, " ").trim()).toBe("Work 3");
  // A helper lines up under its parent: d1 is one level in, so its helper's row is too; c1, in a
  // two-agent tab, is two levels in, and so is its blocked helper.
  expect(ml("sub-h1")).toBe(12);
  const deep = await treeScene({ folded: [], helpers: [{ address: "h9", parent: "c1", state: "live", status: "error", name: "helper-c", program: { name: "Claude Code", key: "claude", agent: true } }] });
  expect(deep.nodes.find((n) => n.id === "sub-h9")?.css.ml).toBe(24);
  // A row with a task line takes its level's margin on the pair, so the task line stays under the name.
  const tasked = await treeScene({ folded: [], labels: { d1: { task: "fix the login test" } } });
  expect(tasked.nodes.find((n) => n.id === "with-task-d1")?.css.ml).toBe(12);
  expect(tasked.nodes.find((n) => n.id === "ag-d1")?.css.ml).toBeUndefined();
  // A folded project's kept rows sit one level in too.
  const folded = await treeScene();
  expect(folded.nodes.find((n) => n.id === "ag-o1").css.ml).toBe(12);
});

// FORK(astrolabe): CAM-2573 leftovers. The pin button draws only on a hovered row, so a scene that
// never hovers never fires it: hover a row, draw again, then click its pin.
test("astrolabe-agents: a row has no pin button; a right-click opens its pane's menu; a pane-less helper's row peeks", async () => {
  const scene = await treeScene();
  const cx = { stop_propagation() {}, notify() {} };
  // CAM-2610: no pin button on any row, hovered or not (the stand-in records no hover).
  expect(scene.nodes.some((n) => /^pin-/.test(n.id))).toBe(false);
  scene.nodes.find((n) => n.id === "ag-c1").handlers.on_mouse_down({}, cx);
  expect(scene.overlays.at(-1)).toEqual({ mod: "astrolabe-menu", kind: "popup", width: 220, height: 409, props: { tab: "pane", target: { pane: "p-c1", terminal: "c1" } } });
  // h1 has no pane: its row can't focus one, so it peeks at the terminal.
  scene.nodes.find((n) => n.id === "sub-h1").handlers.on_click({}, cx);
  expect(scene.runs.at(-1)).toEqual(["terminal.peek", { terminal: "h1" }]);
});

// FORK(astrolabe): worker sessions under their parent (CAM-2577). d1 (Work, "Docs") started w1 and
// w2, each in a tab of its own in Work; w3 is pinned in its own tab; w4 is blocked in Other's tab.
const workerScene = (width?: number) => treeScene({
  width,
  workers: [
    { address: "w1", space: "s1", tab: "tW1", parent: "d1" },
    { address: "w2", space: "s1", tab: "tW2", parent: "d1", status: "idle" },
    { address: "w3", space: "s1", tab: "tW3", parent: "d1", pinned: true },
    { address: "w4", space: "s2", tab: "tW4", parent: "d1", status: "blocked" },
  ],
});

test("astrolabe-agents: a worker with its own pane draws under its parent with no click, and its tab draws no name row", async () => {
  const scene = await workerScene();
  // w1 and w2 hang under d1 with the blocked pane-less helper h1; their tabs draw nothing. The empty
  // tab tE keeps its row. w3, pinned, keeps its row in its own tab; w4, in another project, stays there.
  // Tabs sort by state: Docs (done) first, then the working tabs, then the empty one.
  expect(scene.ids).toEqual(["proj-s1", "ag-w3", "ag-d1", "sub-w1", "sub-w2", "sub-h1", "grp-tA", "ag-c1", "ag-x1", "grp-tE", "proj-s2", "ag-p1", "ag-o1", "ag-w4"]);
  // A worker's row focuses its own pane.
  const cx = { stop_propagation() {}, notify() {} };
  scene.nodes.find((n) => n.id === "sub-w1").handlers.on_click({}, cx);
  expect(scene.runs.at(-1)).toEqual(["pane.focus", { terminal: "w1" }]);
  // The count holds only the pane-less, unblocked helper h2; the chevron still unfolds it.
  const fold = scene.nodes.find((n) => n.id === "fold-d1");
  expect(textOf(fold)).toContain("1");
  expect(textOf(fold)).not.toContain("3");
  fold.handlers.on_click({}, cx);
  expect(scene.redraw().ids).toEqual(["proj-s1", "ag-w3", "ag-d1", "sub-w1", "sub-w2", "sub-h1", "sub-h2", "grp-tA", "ag-c1", "ag-x1", "grp-tE", "proj-s2", "ag-p1", "ag-o1", "ag-w4"]);
});

test("astrolabe-agents: in a folded project a blocked worker with its own pane keeps its parent's row and its own", async () => {
  // o2 (idle) is not kept on its own; its blocked worker wB keeps it, under it, in the folded Other.
  // wC, working, draws nowhere there: a folded project keeps only blocked and pinned rows.
  const scene = await treeScene({ workers: [
    { address: "wB", space: "s2", tab: "tWB", parent: "o2", status: "blocked" },
    { address: "wC", space: "s2", tab: "tWC", parent: "o2" },
  ] });
  expect(scene.ids.slice(scene.ids.indexOf("proj-s2"))).toEqual(["proj-s2", "ag-p1", "ag-o1", "ag-o2", "sub-wB"]);
  // One mark for both asks: o1's own and o2's, through its worker. Workers drawn under a parent (wB, wC) are in neither count.
  expect(scene.row("proj-s2").replace(/\s+/g, " ").trim()).toBe("Other ! 3");
  expect(nodesOf(scene.nodes.find((n) => n.id === "sub-wB")).some((n) => n.id === "needs-p-wB")).toBe(true);
});

test("astrolabe-agents: a parent loop draws each looped agent as its own row and the sidebar still draws", async () => {
  // w8 is its own parent; w9 and wA are each other's. Each keeps a top-level row in its tab.
  const scene = await treeScene({ workers: [
    { address: "w8", space: "s1", tab: "tW8", parent: "w8" },
    { address: "w9", space: "s1", tab: "tW9", parent: "wA" },
    { address: "wA", space: "s1", tab: "tWA", parent: "w9" },
  ] });
  for (const id of ["ag-w8", "ag-w9", "ag-wA"]) expect(scene.ids).toContain(id);
  expect(scene.ids.filter((id: string) => /^sub-w[89A]$/.test(id))).toEqual([]);
});

// CAM-2593: a chain across projects, and helpers whose chain loops or breaks.
test("astrolabe-agents: a worker in another project takes its helpers with it; its project's helper does not hang under the root", async () => {
  const claude = { name: "Claude Code", key: "claude", agent: true };
  // d1 (Work) started w4 in Other; w4 started a pane-less helper g1 and a worker w5 back in Work.
  const scene = await treeScene({
    folded: [],
    workers: [{ address: "w4", space: "s2", tab: "tW4", parent: "d1" }, { address: "w5", space: "s1", tab: "tW5", parent: "w4" }],
    helpers: [{ address: "g1", parent: "w4", state: "live", status: "error", name: "helper-g", program: claude }],
  });
  // g1 hangs under w4 in Other, once; w5 keeps its own row in Work (its parent is in another project).
  expect(scene.ids.filter((id: string) => id === "sub-g1")).toEqual(["sub-g1"]);
  const other = scene.ids.slice(scene.ids.indexOf("proj-s2"));
  expect(other.slice(other.indexOf("ag-w4"), other.indexOf("ag-w4") + 2)).toEqual(["ag-w4", "sub-g1"]);
  expect(scene.ids.slice(0, scene.ids.indexOf("proj-s2"))).toContain("ag-w5");
  expect(scene.ids).not.toContain("sub-w5");
});

test("astrolabe-agents: a pane-less helper whose chain loops or breaks draws under the tree, blocked ones unfolded", async () => {
  const claude = { name: "Claude Code", key: "claude", agent: true };
  const h = (address: string, parent: string, status: string) => ({ address, parent, state: "live", status, name: `helper-${address}`, program: claude });
  // g1: its parent ended (no such terminal). g2 hangs under g1. g3 and g4 are each other's parent.
  const scene = await treeScene({ helpers: [h("g1", "gone", "working"), h("g2", "g1", "error"), h("g3", "g4", "working"), h("g4", "g3", "working")] });
  const cx = { stop_propagation() {}, notify() {} };
  // Folded: the header with the count of the rest, and the blocked g2 alone.
  expect(scene.row("strays")).toContain("Helpers with no parent");
  expect(scene.row("strays")).toContain("3");
  expect(scene.ids.filter((id: string) => /^sub-g/.test(id))).toEqual(["sub-g2"]);
  // Open: each root, then what hangs under it; a header click runs no command.
  const runs = scene.runs.length;
  scene.nodes.find((n) => n.id === "strays").handlers.on_click({}, cx);
  expect(scene.runs.length).toBe(runs);
  expect(scene.redraw().ids.filter((id: string) => /^sub-g/.test(id))).toEqual(["sub-g1", "sub-g2", "sub-g3", "sub-g4"]);
  // A worker with its own pane under a stray keeps its own row in its tab, and draws nowhere else.
  const paned = await treeScene({ folded: [], workers: [{ address: "w7", space: "s1", tab: "tW7", parent: "g1" }], helpers: [h("g1", "gone", "error")] });
  paned.nodes.find((n) => n.id === "strays").handlers.on_click({}, cx);
  const panedOpen = paned.redraw().ids;
  expect(panedOpen).toContain("ag-w7");
  expect(panedOpen).toContain("sub-g1");
  expect(panedOpen).not.toContain("sub-w7");
  // A crashed helper keeps its crash row in its tab and is no stray (it left agents(), its pane remains).
  const crashed = await treeScene({
    helpers: [{ ...h("g5", "gone", "error"), pane: "p-g5" }],
    trouble: { crashed: { "p-g5": { pane: "p-g5", terminal: "g5", space: "s1", tab: "tB", name: "helper-g5" } } },
    extraPanes: [{ pane: "p-g5", terminal: "g5", tab: "tB" }],
  });
  expect(crashed.ids).toContain("ag-g5");
  expect(crashed.nodes.some((n) => n.id === "strays")).toBe(false);
  // A helper some row reaches draws there, not here; with none left, no header.
  const fine = await treeScene();
  expect(fine.nodes.some((n) => n.id === "strays")).toBe(false);
  // The rail draws no helper rows.
  const rail = await treeScene({ width: 60, helpers: [h("g1", "gone", "error")] });
  expect(rail.nodes.some((n) => n.id === "strays")).toBe(false);
});

test("astrolabe-agents tree.js: strayRoots finds the tops of helpers no row reaches", async () => {
  const { strayRoots, looped } = await treeJs();
  const t = (address: string, parent: string | null, state = "live") => ({ address, parent, state });
  const all = [t("a1", null), t("k1", "a1"), t("s1", "gone"), t("s2", "s1"), t("l1", "l2"), t("l2", "l1"), t("l3", "l1"), t("e1", "gone", "finished"), t("p1", "z9"), t("z9", null)];
  const roots = strayRoots(all, new Set(["a1"]), new Set(["k1"]), looped(all)).map((x: any) => x.address);
  // s1 (broken), l1 and l2 (a loop), p1 (its parent has no row); s2 and l3 hang under those; e1 ended.
  expect(roots).toEqual(["s1", "l1", "l2", "p1"]);
  expect(strayRoots(null, new Set(), new Set())).toEqual([]);
});

test("astrolabe-agents: a tab named like its program on purpose reads that name (name-sync.kept)", async () => {
  const { paneLabel } = await astrolabeAgents(["paneLabel"]);
  const a = { address: "t1", title: "chief-of-staff", program: { key: "claude", name: "Claude Code" }, pane_name: null };
  expect(paneLabel(a, { name: "Claude Code", named: true }, "", true)).toBe("chief-of-staff");
  expect(paneLabel(a, { name: "Claude Code", named: true }, "", true, true)).toBe("Claude Code");
});

test("astrolabe-agents: an `under` label draws a running agent under another one, and a dead or looping one hides nothing", async () => {
  const workers = [{ address: "w1", space: "s1", tab: "tW1", parent: "gone" }];
  const plain = await treeScene({ workers });
  expect(plain.ids).toContain("ag-w1");
  const moved = await treeScene({ workers, labels: { w1: { under: "d1" } } });
  expect(moved.ids).not.toContain("ag-w1");
  expect(moved.redraw().ids.filter((id: string) => id === "sub-w1")).toHaveLength(1);
  // Pinned, or in another project than the one it names, it keeps its own row.
  const pinned = await treeScene({ workers: [{ ...workers[0], pinned: true }], labels: { w1: { under: "d1" } } });
  expect(pinned.ids).toContain("ag-w1");
  const elsewhere = await treeScene({ folded: [], workers: [{ ...workers[0], space: "s2" }], labels: { w1: { under: "d1" } } });
  expect(elsewhere.ids).toContain("ag-w1");
  const dead = await treeScene({ workers, labels: { w1: { under: "gone2" } } });
  expect(dead.ids).toContain("ag-w1");
  const loop = await treeScene({ workers, labels: { w1: { under: "d1" }, d1: { under: "w1" } } });
  expect(loop.ids).toContain("ag-w1");
  expect(loop.ids).toContain("ag-d1");
});

test("astrolabe-agents: an agent left in a worker's tab names its own pane, not the worker's tab", async () => {
  // w1 moved under d1; s9 (no parent) shares its tab and is drawn alone there.
  const scene = await treeScene({ workers: [{ address: "w1", space: "s1", tab: "tW1", parent: "d1" }, { address: "s9", space: "s1", tab: "tW1", parent: "" }] });
  expect(scene.ids).toContain("ag-s9");
  expect(scene.ids).not.toContain("grp-tW1");
  expect(scene.row("ag-s9")).toContain("Task s9");
  expect(scene.row("ag-s9")).not.toContain("Worker w1");
});

test("astrolabe-agents: a blocked worker keeps a row in every state, and the strip marks every worker at work", async () => {
  // Blocked under its parent: its row and its Needs you chip, folded count or not.
  const scene = await treeScene({ workers: [{ address: "w5", space: "s1", tab: "tW5", parent: "d1", status: "blocked" }] });
  expect(scene.ids.slice(scene.ids.indexOf("ag-d1"), scene.ids.indexOf("ag-d1") + 3)).toEqual(["ag-d1", "sub-w5", "sub-h1"]);
  expect(nodesOf(scene.nodes.find((n) => n.id === "sub-w5")).some((n) => n.id === "needs-p-w5")).toBe(true);
  expect(scene.ids).not.toContain("grp-tW5");
  // The strip draws no helper rows: each worker at work keeps its own mark there.
  const rail = await workerScene(60);
  for (const w of rail.list.filter((a: any) => /^w/.test(a.address))) expect(`${w.address} ${rail.ids.includes(`ag-${w.address}`)}`).toBe(`${w.address} ${w.status !== "idle"}`);
});

test("astrolabe-agents: the tree draws project, tab group and agents; folded projects keep blocked and pinned rows", async () => {
  const { nodes, ids, row, orders, written } = await treeScene();
  // Open project, tabs by state (done, working, empty): the lone done agent's row (its blocked
  // helper as its own row), a group row for the two-agent tab with both agents under it, the empty
  // tab's group row alone. Folded project: its row, then only its blocked and its pinned agent.
  expect(ids).toEqual(["proj-s1", "ag-d1", "sub-h1", "grp-tA", "ag-c1", "ag-x1", "grp-tE", "proj-s2", "ag-p1", "ag-o1"]);
  expect(new Set(nodes.map((n) => n.id).filter(Boolean)).size).toBe(nodes.filter((n) => n.id).length);
  // agent.next / agent.prev walk every agent in tree order, folded ones included.
  expect(orders.at(-1)).toEqual(["d1", "c1", "x1", "p1", "o1", "o2"]);
  // Tabmates read their session's name, not their harness (CAM-2610); a lone agent in a named tab reads the tab.
  expect(row("ag-c1")).toContain("Task c1");
  expect(row("ag-x1")).toContain("Task x1");
  expect(row("ag-c1")).not.toContain("Claude Code");
  expect(row("ag-x1")).not.toContain("Codex");
  // No member count on a group row, and no age on a row (CAM-2610).
  expect(row("grp-tA")).not.toMatch(/\d/);
  expect(row("ag-c1")).not.toMatch(/\d+\s*[smhd]\b/);
  // A finished Claude row shows its prompt cache's time left; an idle Codex row (no cache known) shows no time.
  expect(nodes.some((n) => n.id === "cache-d1")).toBe(true);
  expect(nodes.some((n) => n.id === "cache-x1")).toBe(false);
  expect(row("ag-x1")).not.toMatch(/\d+\s*[smhd]\b/);
  expect(row("ag-d1")).toContain("Docs");
  expect(row("grp-tA")).toContain("Fix login");
  // The shown tab's group row has a faint outline, not a gold left edge (Cameron 2026-12-11); another
  // tab's outline is clear.
  const node = (id: string) => nodes.find((n) => n.id === id);
  expect(node("grp-tA").css.border_l).toBeUndefined();
  expect(node("grp-tE").css.border_l).toBeUndefined();
  for (const m of ["astrolabe-agents", "astrolabe-asks", "astrolabe-diff"]) {
    const src = await readFile(new URL(`../defaults/mods/${m}/main.js`, import.meta.url), "utf8");
    expect(`${m}: ${/border_l\((2|3)\)/.test(src)}`).toBe(`${m}: false`);
    expect(src).toContain("faintAccent(t)");
  }
  // The folded project shows a needs-you mark beside its total; the blocked agent keeps its reason and Needs you chip.
  expect(row("proj-s2").replace(/\s+/g, " ").trim()).toBe("Other ! 3");
  expect(row("proj-s1")).not.toContain("!");
  // A blocked row: its reason in words, then the Needs you chip (CAM-2610).
  expect(row("ag-o1")).toContain("Approval");
  expect(textOf(nodes.find((n) => n.id === "needs-o1"))).toBe("Needs you");
  expect(ids).not.toContain("ag-o2");
  expect(nodes.some((n) => n.id === "needs-o1")).toBe(true);
  // The working helper folds into d1's count; the blocked one doesn't.
  expect(textOf(node("fold-d1"))).toContain("1");
  // No pin mark, no + button, no section header, no sort button.
  expect(nodes.filter((n) => /^pin-/.test(n.id))).toEqual([]);
  expect(nodes.filter((n) => /plus/.test(n.svg ?? ""))).toEqual([]);
  expect(nodes.filter((n) => /^(sec-|ag-sort$|pair-)/.test(n.id))).toEqual([]);
  // A working agent shows the spinner, as the Agents view does.
  expect(nodes.filter((n) => n.id === "working").map((n) => [n.svg, n.motion.join()])).toEqual([["mods/workspace-chrome/spinner.svg", "spin"]]);
  // New spaces get colors, kept under space.colors as sheet-side's list kept them.
  expect(written["space.colors"]).toEqual({ s1: "ansi6", s2: "ansi3" });
  // No outside agents: no Elsewhere header.
  expect(ids).not.toContain("outside-agents");
});

test("astrolabe-agents: the keyboard walk follows the tree, not the order agents() lists them in", async () => {
  // Reversed, agents() lists p1 first; the tree still puts Work's tabs first (by state), and each tab's agents in list order.
  const { orders } = await treeScene({ reversed: true });
  expect(orders.at(-1)).toEqual(["d1", "x1", "c1", "p1", "o2", "o1"]);
});

test("astrolabe-agents: a blocked helper with no pane keeps its parent's row and its own in a folded project", async () => {
  const { claude } = { claude: { name: "Claude Code", key: "claude", agent: true } };
  const scene = await treeScene({ helpers: [{ address: "h3", parent: "o2", state: "live", status: "blocked", name: "helper-c", program: claude }] });
  // o2 is idle but its helper waits on you: the folded Other keeps o2's row and h3's row under it, and its mark stays one "!".
  expect(scene.ids.indexOf("ag-o2")).toBeGreaterThan(scene.ids.indexOf("proj-s2"));
  expect(scene.ids.indexOf("sub-h3")).toBe(scene.ids.indexOf("ag-o2") + 1);
  expect(scene.row("proj-s2").replace(/\s+/g, " ").trim()).toBe("Other ! 3");
});

// FORK(astrolabe): sidebar tree leftovers (CAM-2592, CAM-2593).
test("astrolabe-agents: on the rail a parent with a blocked pane-less helper carries the blocked mark", async () => {
  // d1 is done; its helper h1 (no pane) is blocked. The rail draws no helper rows, so d1's mark says it.
  const rail = await treeScene({ width: 60 });
  expect(rail.row("ag-d1")).toContain("!");
  expect(rail.row("ag-c1")).not.toContain("!");
  // Wide, d1 keeps its own done mark and h1 has its own row.
  const wide = await treeScene();
  expect(wide.row("ag-d1")).not.toContain("!");
  expect(wide.ids).toContain("sub-h1");
});

test("astrolabe-agents: the keyboard walk reaches a nested worker right after its parent", async () => {
  const scene = await workerScene();
  const order = scene.orders.at(-1)!;
  // w1 and w2 draw under d1 and walk right after it; w3 (pinned, own tab) and w4 (another project) keep their places.
  expect(order.slice(order.indexOf("d1"), order.indexOf("d1") + 3)).toEqual(["d1", "w1", "w2"]);
  expect(new Set(order).size).toBe(order.length);
  for (const a of ["c1", "x1", "d1", "o1", "o2", "p1", "w1", "w2", "w3", "w4"]) expect(order).toContain(a);
  // On the strip each worker walks in its own place, and the marks follow that order.
  const rail = await workerScene(60);
  const walk = rail.orders.at(-1)!, marks = rail.ids.map((id: string) => id.replace(/^ag-/, ""));
  expect(walk.filter((a: string) => marks.includes(a))).toEqual(marks);
  expect([...walk].sort()).toEqual(rail.list.map((a: any) => a.address).sort());
});

test("astrolabe-agents: a folded project draws no helper count, which would open nothing there", async () => {
  const claude = { name: "Claude Code", key: "claude", agent: true };
  // o1 (blocked, so kept in the folded Other) has a working helper with no pane.
  const scene = await treeScene({ helpers: [{ address: "h4", parent: "o1", state: "live", status: "working", name: "helper-d", program: claude }] });
  expect(scene.ids).toContain("ag-o1");
  expect(scene.nodes.some((n) => n.id === "fold-o1")).toBe(false);
  // In the shown project the count still draws (d1's working helper h2).
  expect(scene.nodes.some((n) => n.id === "fold-d1")).toBe(true);
});

test("astrolabe-agents: two projects with one name each show their folder's last part", async () => {
  const twins = await treeScene({ otherName: "Work" });
  expect(twins.row("proj-s1")).toContain("work");
  expect(twins.row("proj-s2")).toContain("other");
  const plain = await treeScene();
  expect(plain.row("proj-s1")).not.toContain("work");
  expect(plain.row("proj-s2")).not.toContain("other");
});

test("astrolabe-agents: on the rail a blocked helper with its own row doesn't also mark its parent", async () => {
  // w4 is blocked with its own pane (in Other); on the strip it has its own mark.
  const rail = await treeScene({ width: 60, helpers: [], workers: [{ address: "w4", space: "s2", tab: "tW4", parent: "o2", status: "blocked" }] });
  expect(rail.row("ag-w4")).toContain("!");
  expect(rail.ids).not.toContain("ag-o2"); // idle, so in the count
});

test("astrolabe-agents tree.js: projects in the projects file with no space yet (CAM-2610)", async () => {
  const { spacelessProjects, projectRows } = await treeJs();
  const sp = [
    { id: "s1", name: "Work", folder: "/home/me/work", machine: null, tabs: [] },
    { id: "s2", name: "Other", folder: "/srv/far", machine: "vps", tabs: [] },
    { id: "s3", name: "renamed", folder: "/tmp/start", machine: null, tabs: [{ id: "t3" }] },
  ];
  const panes = [{ tab: "t3", cwd: "/home/me/lib" }];
  const p = (name: string, folder: string, extra = {}) => ({ name, folder, machine: null, openable: true, ...extra });
  const shown = { projects: [
    p("site", "~/work/"), // a space has its folder (~ and a trailing / ignored)
    p("lib", "~/lib"), // a space's first terminal is in its folder
    p("Work", "~/relay"), // a space has its name but not its folder: listed (as belongs())
    p("far", "/srv/far"), // the space with that folder is on another machine: listed
    p("vps-far", "/srv/far/", { machine: "vps" }), // same machine and folder: has a space
    p("vps-home", "~/x", { machine: "vps" }), // ~ is not this computer's home on another machine
    p("gone", "~/gone", { openable: false }), // not openable: left out
    p("a:b", "~/x"), // a name the projects file can't hold: left out
    p(" pad", "~/y"),
  ] };
  expect(spacelessProjects(shown, sp, panes, "/home/me/")).toEqual([{ name: "Work" }, { name: "far" }, { name: "vps-home" }]);
  expect(spacelessProjects(null, sp, panes, "/home/me")).toEqual([]);
  expect(spacelessProjects({ projects: "x" }, null, null, null)).toEqual([]);
  // An open project with no agent says so; one whose agents all nest elsewhere doesn't.
  const g = (members: unknown[], away = false) => ({ tab: { id: "t" }, shown: false, members, away });
  expect(projectRows({ open: true, kept: [], groups: [g([]), g([])] })).toEqual([{ kind: "empty" }]);
  expect(projectRows({ open: true, kept: [], groups: [] })).toEqual([{ kind: "empty" }]);
  expect(projectRows({ open: true, kept: [], groups: [g([], true)] })).toEqual([]);
});

test("astrolabe-agents: a project with no space draws a row that opens it by name; an empty open project says so", async () => {
  const scene = await treeScene({ projects: { projects: [{ name: "relay", folder: "~/relay", machine: null, openable: true }, { name: "work", folder: "/fixture/work", machine: null, openable: true }] } });
  // Listed after the projects that have a space; "work" has one (its folder).
  expect(scene.ids.indexOf("proj-new-relay")).toBeGreaterThan(scene.ids.indexOf("proj-s2"));
  expect(scene.row("proj-new-relay")).toContain("relay");
  expect(scene.ids).not.toContain("proj-new-work");
  scene.nodes.find((n) => n.id === "proj-new-relay").handlers.on_click({}, { stop_propagation() {}, notify() {} });
  expect(scene.runs.at(-1)).toEqual(["astrolabe-projects.open:relay", {}]);
  // The fixture's open project has agents: no empty line.
  expect(scene.nodes.some((n) => /^empty-/.test(n.id))).toBe(false);
});

test("astrolabe-agents tree.js: shared project names and folder tails", async () => {
  const { sharedNames, folderTail, markStatus, treeOrder } = await treeJs();
  expect([...sharedNames([{ name: "Projects" }, { name: "Projects" }, { name: "Work" }, { name: "" }, { name: "" }])]).toEqual(["Projects"]);
  expect([...sharedNames(null)]).toEqual([]);
  expect(folderTail("/home/me/code/app")).toBe("app");
  expect(folderTail("/home/me/code/app/")).toBe("app");
  expect(folderTail("C:\\work\\site")).toBe("site");
  expect(folderTail("")).toBe("");
  expect(folderTail(null)).toBe("");
  expect(markStatus({ address: "a", status: "done" }, new Set(["a"]))).toBe("blocked");
  expect(markStatus({ address: "a", status: "done" }, new Set())).toBe("done");
  expect(markStatus({ address: "a", status: "idle" }, undefined)).toBe("idle");
  // after(): each listed child right after its parent, once, even through a repeat.
  const tree = [{ groups: [{ members: [{ address: "p" }, { address: "q" }] }, { members: [{ address: "k" }] }] }];
  expect(treeOrder(tree, (a: string) => (a === "p" ? ["k", "g"] : a === "k" ? ["g"] : []))).toEqual(["p", "k", "g", "q"]);
  expect(treeOrder(tree)).toEqual(["p", "q", "k"]);
});

test("astrolabe-agents: Elsewhere follows the projects only when an outside agent exists; the strip marks agents in tree order", async () => {
  const outside = await treeScene({ outside: [{ id: "cm1", name: "cmux-agent", status: "working" }] });
  const all = outside.nodes.map((n) => n.id).filter(Boolean);
  expect(all.indexOf("outside-agents")).toBeGreaterThan(all.indexOf("ag-p1"));
  expect(all).toContain("outside-row-cm1");
  const rail = await treeScene({ width: 60 });
  expect(rail.ids).toEqual(["ag-d1", "ag-c1", "ag-o1"]);
  expect(rail.nodes.some((n) => n.id === "parked-row")).toBe(false);
  // Nor does an outside agent have a mark there.
  expect((await treeScene({ width: 60, outside: [{ id: "cm1", name: "cmux-agent", status: "working" }] })).nodes.some((n) => n.id === "outside-agents")).toBe(false);
});

// FORK(sidebar-strip): the collapsed sidebar, from Cameron's pick of 2026-12-27.
// FORK(pane-rows): Cameron, 2026-12-31: every pane in the sidebar, with only the agents showing until a tab is opened.
test("astrolabe-agents: a tab's panes fold into a count on its agent's row, and each is listed once", async () => {
  const theme = JSON.parse(await readFile(new URL("../defaults/themes/astrolabe-dark.json", import.meta.url), "utf8")).colors;
  const cx = { stop_propagation() {}, notify() {} };
  const shell = (address: string, parent: string | null = null) => ({ address, state: "live", status: null, program: { name: "zsh", key: "shell", shell: true, agent: false }, cwd: `/home/me/${address}`, parent });
  const on = (tab: string, terminal: string) => ({ pane: `p-${terminal}`, terminal, tab });
  const web = (tab: string, id: string, title: string) => ({ pane: `p-${id}`, terminal: null, tab, browser: id, title, url: "https://docs.test", name: null, pages: [{ browser: id, title, url: "https://docs.test", loading: false, failed: null, shown: true }] });
  const mod = (tab: string, name: string, title: string) => ({ pane: `p-${name}-${tab}`, terminal: null, tab, mod: name, title, name: null });
  // tA holds two agents, tB one; tE and tW hold none, and d1 opened tW's shell.
  const base = {
    theme, noBlocked: true, folded: [] as string[], front: "tB",
    helpers: [shell("s1"), shell("s2"), shell("s3", "d1")],
    extraPanes: [on("tA", "s1"), mod("tA", "astrolabe-diff", "Diff"), web("tB", "b1", "Search docs"), on("tE", "s2"), web("tE", "b2", "Orders"), mod("tP", "astrolabe-timeline", "Timeline")],
  };
  const paneIds = (nodes: any[]) => nodes.map((n) => n.id).filter((id: string) => /^(ag|grp|pane|other)-/.test(id) && !/^(ag|other)-list$|^other-tabs$/.test(id));
  const by = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  const press = (view: any, nodes: any[], id: string) => { by(nodes, id).handlers.on_click({}, cx); return view.redraw().nodes; };

  const scene = await treeScene(base);
  // Folded: agents only, a count on the lone agent's row and on the shared tab's, and no pane.
  expect(paneIds(scene.nodes).sort()).toEqual(["ag-c1", "ag-d1", "ag-o1", "ag-o2", "ag-p1", "ag-x1", "grp-tA", "grp-tO"]);
  expect(["panes-tA", "panes-tB", "panes-tP"].map((id) => textOf(by(scene.nodes, id)).trim())).toEqual(["2", "1", "1"]);
  expect([by(scene.nodes, "panes-tA").tooltip, by(scene.nodes, "panes-tB").tooltip]).toEqual(["Show 1 shell, Diff", "Show 1 web page"]);
  expect(by(scene.nodes, "panes-c1")).toBeUndefined();
  // Other tabs is folded too, with its count.
  expect(textOf(by(scene.nodes, "run-others")).replace(/\s+/g, " ").trim()).toBe("Other tabs 1");
  expect(by(scene.nodes, "other-list")).toBeUndefined();

  // One opened: its panes stand under it, after the tab's agents, and a click on one goes to it.
  let nodes = press(scene, scene.nodes, "panes-tA");
  const at = paneIds(nodes);
  expect(at.slice(at.indexOf("grp-tA"), at.indexOf("grp-tA") + 5)).toEqual(["grp-tA", "ag-c1", "ag-x1", "pane-p-s1", "pane-p-astrolabe-diff-tA"]);
  expect(at.filter((id) => id.startsWith("pane-")).length).toBe(2);
  const before = scene.runs.length;
  by(nodes, "pane-p-astrolabe-diff-tA").handlers.on_click({}, cx);
  expect(scene.runs.slice(before)).toEqual([["astrolabe-projects.main", {}], ["pane.focus", { pane: "p-astrolabe-diff-tA" }]]);
  // Kept over a restart.
  expect(paneIds((await treeScene({ ...base, stored: { panes: scene.store.get("panes")! } })).nodes)).toEqual(at);
  // Opening Other tabs: a line for the tab, its shell's folder, and a count of what else it holds.
  nodes = press(scene, nodes, "run-others");
  expect(textOf(by(nodes, "other-tE"))).toContain("Empty");
  expect(by(nodes, "other-tE").tooltip).toContain("Work · ~/s2");
  expect(textOf(by(nodes, "panes-tE")).trim()).toBe("1");
  nodes = press(scene, nodes, "panes-tE");
  expect(textOf(by(nodes, "pane-p-b2")).trim()).toBe("Orders");

  // The footer's button opens every tab, and again folds every one, also those opened by hand.
  const all = await treeScene({ ...base, commands: ["panes"] });
  await new Promise((done) => setTimeout(done, 0));
  nodes = all.redraw().nodes;
  const ids = paneIds(nodes).filter((id) => id.startsWith("pane-"));
  expect(ids.sort()).toEqual(["pane-p-astrolabe-diff-tA", "pane-p-astrolabe-timeline-tP", "pane-p-b1", "pane-p-b2", "pane-p-s1"]);
  expect(all.written["astrolabe.sidebar"]).toEqual({ view: "projects", names: true, panes: true });
  const none = await treeScene({ ...base, stored: { panes: '{"all":true,"not":["tA"]}' }, commands: ["panes"] });
  expect(paneIds(none.nodes)).not.toContain("pane-p-s1");
  await new Promise((done) => setTimeout(done, 0));
  expect(paneIds(none.redraw().nodes).filter((id) => id.startsWith("pane-"))).toEqual([]);

  // The tab on screen stays in sight in folded Other tabs.
  const shown = await treeScene(base);
  for (const x of shown.sp[0].tabs) x.active = x.id === "tE";
  expect(paneIds(shown.redraw().nodes).filter((id) => id.startsWith("other-"))).toEqual(["other-tE"]);

  // A shell an agent opened in a tab of its own counts with that agent's panes, and is not in Other tabs.
  const opened = await treeScene({ ...base, workers: [{ address: "w1", space: "s1", tab: "tW", parent: "" }], helpers: [shell("s3", "w1")], extraPanes: [on("tE", "s3"), web("tE", "b2", "Orders")] });
  expect([textOf(by(opened.nodes, "panes-tW")).trim(), by(opened.nodes, "run-others")]).toEqual(["2", undefined]);
  nodes = press(opened, opened.nodes, "panes-tW");
  const under = paneIds(nodes);
  expect(under.slice(under.indexOf("ag-w1"), under.indexOf("ag-w1") + 3)).toEqual(["ag-w1", "other-tE", "pane-p-b2"]);

  // A chat's pane has its row under Chats, so it is no tab's other pane.
  const chat = { pane: "p-chat", terminal: null, tab: "tB", mod: "astrolabe-session", session: "sess", title: "Chat", name: null };
  const session = { id: "sess", live: true, state: "idle", harness: "claude-code", topic: "Plan", createdAtMs: 1 };
  expect(by((await treeScene({ ...base, extraPanes: [chat], sessions: [session] })).nodes, "panes-tB")).toBeUndefined();
  expect(textOf(by((await treeScene({ ...base, extraPanes: [chat] })).nodes, "panes-tB")).trim()).toBe("1");

  // Its own tab has no second row under its project.
  const alone = await treeScene({ ...base, extraPanes: [{ ...chat, tab: "tE" }], sessions: [session] });
  expect([alone.ids.includes("grp-tE"), Boolean(by(alone.nodes, "other-tE")), Boolean(by(alone.nodes, "chat-row-sess"))]).toEqual([false, false, true]);

  // A shell that started another terminal is still its tab's pane; one an agent opened stands among that agent's helpers.
  const child = { address: "kid", state: "live", status: null, program: null, parent: "s1" };
  const holds = (parent: string | null) => treeScene({ ...base, helpers: [shell("s1", parent), child], extraPanes: [on("tB", "s1")], stored: { panes: '{"all":true}' } });
  expect(paneIds((await holds(null)).nodes)).toContain("pane-p-s1");
  // Also when what opened it has ended, or is itself no agent's.
  expect(paneIds((await holds("gone")).nodes)).toContain("pane-p-s1");
  const chain = await treeScene({ ...base, helpers: [shell("s0", null), shell("s1", "s0"), child], extraPanes: [on("tB", "s0"), on("tB", "s1")], stored: { panes: '{"all":true}' } });
  expect(paneIds(chain.nodes).filter((id) => /^pane-p-s/.test(id)).sort()).toEqual(["pane-p-s0", "pane-p-s1"]);
  expect(paneIds((await holds("d1")).nodes)).not.toContain("pane-p-s1");
  // An agent of another tab may be out of sight in its folded project, so its shell here is listed here.
  expect(paneIds((await holds("c1")).nodes)).toContain("pane-p-s1");

  // Pick all stays while the pointer is on the heading, however often the sidebar draws.
  const hover = await treeScene({ ...base, stored: { panes: '{"not":["others"]}' } });
  by(hover.nodes, "run-others").handlers.on_hover(true, cx);
  for (let i = 0; i < 2; i++) expect(Boolean(by(hover.redraw().nodes, "pick-all-others"))).toBe(true);

  // A folded project keeps its rows for the agents that need you, with no count and no pane.
  const shut = await treeScene({ ...base, folded: ["s1", "s2"], stored: { panes: '{"all":true}' } });
  expect(paneIds(shut.nodes).filter((id) => id.startsWith("pane-"))).toEqual(["pane-p-b2"]);
  expect(by(shut.nodes, "panes-tP")).toBeUndefined();
});

test("astrolabe-agents: by state, a tab's panes open with it, and the project names can go", async () => {
  const theme = JSON.parse(await readFile(new URL("../defaults/themes/astrolabe-dark.json", import.meta.url), "utf8")).colors;
  const cx = { stop_propagation() {}, notify() {} };
  const diff = (tab: string) => ({ pane: `p-diff-${tab}`, terminal: null, tab, mod: "astrolabe-diff", title: "Diff", name: null });
  const base = { theme, noBlocked: true, folded: [] as string[], extraPanes: [diff("tA"), diff("tB")] };
  const by = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  const names = (nodes: any[]) => nodes.map((n) => n.id).filter((id: string) => id.startsWith("in-"));
  const scene = await treeScene({ ...base, stored: { view: "state" }, commands: ["names"] });
  expect(names(scene.nodes).length).toBeGreaterThan(1);
  // A shared tab starts folded and says nothing of its panes until it is open.
  expect([by(scene.nodes, "panes-tA"), Boolean(by(scene.nodes, "panes-tB"))]).toEqual([undefined, true]);
  const press = (id: string, nodes: any[]) => { by(nodes, id).handlers.on_click({}, cx); return scene.redraw().nodes; };
  let nodes = press("open-tab-tA", scene.nodes);
  nodes = press("panes-tA", nodes);
  expect(Boolean(by(nodes, "pane-p-diff-tA"))).toBe(true);
  // Folding the panes keeps the tab open; folding the tab folds both.
  nodes = press("panes-tA", nodes);
  expect([Boolean(by(nodes, "ag-c1")), by(nodes, "pane-p-diff-tA")]).toEqual([true, undefined]);
  nodes = press("open-tab-tA", press("panes-tA", nodes));
  expect([by(nodes, "ag-c1"), by(nodes, "pane-p-diff-tA"), by(nodes, "panes-tA")]).toEqual([undefined, undefined, undefined]);
  // The names: gone at a press, kept over a restart, and the rows stay where they were.
  await new Promise((done) => setTimeout(done, 0));
  const rows = (nodes: any[]) => nodes.map((n) => n.id).filter((id: string) => /^(run|ag|grp)-/.test(id) && id !== "ag-list");
  const bare = scene.redraw().nodes;
  expect([names(bare), rows(bare)]).toEqual([[], rows(nodes)]);
  expect(scene.written["astrolabe.sidebar"]).toEqual({ view: "state", names: false, panes: false });
  const again = await treeScene({ ...base, stored: { view: "state", stateNames: "off" }, commands: ["names"] });
  expect(names(again.nodes)).toEqual([]);
  await new Promise((done) => setTimeout(done, 0));
  expect(names(again.redraw().nodes).length).toBeGreaterThan(1);
  // Every tab open: the shared one shows its agents and its panes.
  const all = (await treeScene({ ...base, stored: { view: "state", panes: '{"all":true}' } })).nodes;
  expect([Boolean(by(all, "ag-c1")), Boolean(by(all, "pane-p-diff-tA")), Boolean(by(all, "pane-p-diff-tB"))]).toEqual([true, true, true]);
  // It stays open when its last pane closes, and a tab folded by hand stays folded when one opens.
  for (const panes of ['{"all":true}', '{"all":true,"not":["tA"]}']) for (const extraPanes of [[], [diff("tA")]]) {
    expect(Boolean(by((await treeScene({ ...base, extraPanes, stored: { view: "state", panes } })).nodes, "ag-c1"))).toBe(!panes.includes("not"));
  }
  // A pinned agent has the tab's panes in its own run, and opening them there opens nothing in the others.
  const worker = (address: string, pinned = false) => ({ address, space: "s1", tab: "tW", parent: "", status: "idle", pinned });
  const split = await treeScene({ ...base, workers: [worker("w1", true), worker("w2"), worker("w3")], extraPanes: [diff("tW")], stored: { view: "state" } });
  by(split.nodes, "panes-w1").handlers.on_click({}, cx);
  const apart = split.redraw().nodes;
  expect([Boolean(by(apart, "pane-p-diff-tW")), by(apart, "ag-w2")]).toEqual([true, undefined]);
  // From the other view the command goes to this one.
  const from = await treeScene({ ...base, commands: ["names"] });
  await new Promise((done) => setTimeout(done, 0));
  expect(from.written["astrolabe.sidebar"]).toEqual({ view: "state", names: true, panes: false });
});

test("astrolabe-agents: the collapsed sidebar marks agents at work, counts the idle ones and the loose terminals, and opens again", async () => {
  const theme = JSON.parse(await readFile(new URL("../defaults/themes/astrolabe-dark.json", import.meta.url), "utf8")).colors;
  const cx = { stop_propagation() {}, notify() {} };
  const mac = { platform: "macos", titlebar: "none", fullscreen: false };
  const scene = await treeScene({ theme, width: 52, window: mac });
  const at = (id: string) => scene.nodes.find((n) => n.id === id);
  const said = (id: string) => textOf(at(`card-${id}`).children[1]).replace(/\s+/g, " ").trim();
  const click = (id: string) => { const before = scene.runs.length; at(id).handlers.on_click({}, cx); return scene.runs.slice(before); };
  // Under a Mac's window buttons the strip holds the sidebar button; elsewhere the row above has it.
  expect(["strip-expand", "strip-home", "strip-search"].map((id) => Boolean(at(id)))).toEqual([true, true, true]);
  expect(said("strip-expand")).toBe("Expand sidebar ⌘B");
  for (const window of [{ ...mac, fullscreen: true }, { platform: "linux" }]) expect((await treeScene({ width: 52, window })).nodes.some((n) => n.id === "strip-expand")).toBe(false);
  // Each project's hue, its agents at work, then how many are idle.
  expect(nodesOf(at("strip-proj-s1")).some((n) => n.css.w === 12 && n.css.h === 3 && n.fill === theme.hue1)).toBe(true);
  expect(said("strip-proj-s1")).toBe("Work 1 needs you, 1 working");
  expect(said("ag-c1")).toMatch(/^Fix login.* Working · Work$|^Task c1 Working · Work$/);
  expect(said("ag-o1")).toBe("Task o1 Waits for your approval · Other");
  expect([textOf(at("strip-idle-s2")), said("strip-idle-s2")]).toEqual(["+2", "2 idle Kept, Task o2"]);
  // A click shows what the mark stands for; a count opens the sidebar, where the idle ones are.
  expect(click("ag-c1")).toEqual([["astrolabe-projects.main", {}], ["pane.focus", { pane: "p-c1" }]]);
  expect(click("strip-proj-s2")).toEqual([["astrolabe-projects.main", {}], ["space.select", { id: "s2" }]]);
  for (const id of ["strip-expand", "strip-idle-s1"]) expect(click(id)).toEqual([["layout.resize", { id: "sidebar", px: 268 }]]);
  // Wide, the same command folds it to the strip's width and keeps the width it had.
  const wide = await treeScene({ width: 300, commands: ["fold"] });
  await new Promise((done) => setTimeout(done, 0));
  expect(wide.runs).toContainEqual(["layout.resize", { id: "sidebar", px: 52 }]);
  expect(wide.written['["sidebar.width","astrolabe"]']).toBe(300);
  // No tab with panes and no agent: no count. A shell in one: a count that opens the sidebar.
  expect(at("strip-others")).toBeUndefined();
  const shell = { address: "sh1", state: "live", status: null, program: null, parent: null };
  const terms = await treeScene({ width: 52, helpers: [shell], extraPanes: [{ pane: "p-sh1", terminal: "sh1", tab: "tE" }] });
  expect(textOf(terms.nodes.find((n) => n.id === "strip-others")).trim()).toBe("1");
  // An idle agent whose helper works is at work. A project names its machine.
  const busy = await treeScene({ width: 52, otherMachine: "vps", helpers: [{ address: "h9", parent: "o2", state: "live", status: "working", program: null }] });
  const card = (id: string) => textOf(busy.nodes.find((n) => n.id === `card-${id}`).children[1]).replace(/\s+/g, " ").trim();
  expect(card("ag-o2")).toBe("Task o2 A helper is working · Other · vps");
  expect(card("strip-idle-s2")).toBe("1 idle Kept");
  // Alone in the shown tab, an agent's mark is filled though another pane has the keyboard.
  const fill = async (front?: string) => (await treeScene({ theme: { ...theme, selected: "#5e1ec7" }, width: 52, front })).nodes.find((n) => n.id === "ag-d1").fill;
  expect([await fill("tB"), await fill()]).toEqual(["#5e1ec7", undefined]);
  // A helper with a pane has its own mark, so its parent doesn't count the same work twice, nor the work of a helper under that one.
  const own = await treeScene({ width: 52, otherName: `Other\u202e${"x".repeat(200)}`, workers: [{ address: "w1", space: "s2", tab: "tW1", parent: "o2" }], helpers: [{ address: "g1", parent: "w1", state: "live", status: "working", program: null }] });
  const sum = textOf(own.nodes.find((n) => n.id === "card-strip-proj-s2").children[1]);
  expect(sum).toContain("1 needs you, 1 working");
  expect(sum).not.toContain("\u202e");
  expect(sum.length).toBeLessThan(90);
});

async function treeJs() {
  return import("../defaults/mods/astrolabe-agents/tree.js") as Promise<any>;
}

test("astrolabe-agents tree.js: buildTree orders pinned first within a tab and keeps a folded project's blocked and pinned agents", async () => {
  const { buildTree, projectRows, treeOrder } = await treeJs();
  const spaces = [
    { id: "a", active: true, tabs: [{ id: "t1", active: true }, { id: "t2", active: false }] },
    { id: "b", active: false, tabs: [{ id: "t3", active: true }] },
  ];
  const ag = (address: string, space: string, tab: string, extra = {}) => ({ address, space, tab, status: "idle", ...extra });
  const list = [ag("1", "a", "t1"), ag("2", "a", "t1", { pinned: true }), ag("3", "a", "t2"), ag("4", "b", "t3", { status: "blocked" }), ag("5", "b", "t3"), ag("6", "b", "t3", { pinned: true }), ag("7", "b", "t9")];
  const tree = buildTree(spaces, list);
  expect(tree.map((p: any) => [p.space.id, p.open, p.top, p.needs])).toEqual([["a", true, "idle", 0], ["b", false, "blocked", 1]]);
  expect(tree[0].groups.map((g: any) => [g.tab.id, g.shown, g.members.map((a: any) => a.address)])).toEqual([["t1", true, ["2", "1"]], ["t2", false, ["3"]]]);
  // A tab the space doesn't list yet still gets a group.
  expect(tree[1].groups.map((g: any) => g.tab.id)).toEqual(["t3", "t9"]);
  expect(tree[1].kept.map((a: any) => a.address)).toEqual(["6", "4"]);
  expect(projectRows(tree[0]).map((r: any) => (r.kind === "group" ? `g:${r.group.tab.id}` : `a:${r.agent.address}`))).toEqual(["g:t1", "a:2", "a:1", "a:3"]);
  expect(projectRows(tree[1]).map((r: any) => r.agent.address)).toEqual(["6", "4"]);
  expect(treeOrder(tree)).toEqual(["2", "1", "3", "6", "4", "5", "7"]);
  expect(buildTree(null, null)).toEqual([]);

  // An agent with a blocked helper counts as blocked: kept in its folded project, counted, ranked.
  const helped = buildTree(spaces, [ag("8", "b", "t3", { status: "working" })], new Set(["8"]));
  expect([helped[1].top, helped[1].needs, helped[1].kept.map((a: any) => a.address)]).toEqual(["blocked", 1, ["8"]]);
  expect(buildTree(spaces, [ag("8", "b", "t3", { status: "working" })])[1].kept).toEqual([]);
  // Two agents in one unlisted tab share its group; an unlisted space gets a folded project last.
  const early = buildTree(spaces, [ag("9", "b", "t8"), ag("10", "b", "t8"), ag("11", "z", "t7", { status: "blocked" })]);
  expect(early[1].groups.map((g: any) => [g.tab.id, g.members.map((a: any) => a.address)])).toEqual([["t3", []], ["t8", ["9", "10"]]]);
  expect(early.map((p: any) => [p.space.id, p.open, p.needs])).toEqual([["a", true, 0], ["b", false, 0], ["z", false, 1]]);
  expect(treeOrder(early)).toEqual(["9", "10", "11"]);

  // A tab emptied because its agent draws under a parent elsewhere draws nothing; an empty tab
  // not in `away`, and an `away` tab that still has an agent, keep their rows (CAM-2577).
  const three = [{ id: "a", active: true, tabs: [{ id: "t1", active: true }, { id: "t2" }, { id: "t3" }, { id: "t4" }] }];
  const nestedOut = buildTree(three, [ag("1", "a", "t1"), ag("4", "a", "t4")], new Set(), new Set(["t2", "t4"]));
  expect(nestedOut[0].groups.map((g: any) => [g.tab.id, g.away])).toEqual([["t1", false], ["t2", true], ["t3", false], ["t4", true]]);
  expect(projectRows(nestedOut[0]).map((r: any) => (r.kind === "group" ? `g:${r.group.tab.id}` : `a:${r.agent.address}`))).toEqual(["a:1", "g:t3", "a:4"]);
});

test("astrolabe-agents tree.js: folds are per project, and tabs sort Needs you, Done, Working, Idle, newest first", async () => {
  const { buildTree, sortGroups } = await treeJs();
  const spaces = [
    { id: "a", active: true, tabs: [{ id: "t1" }, { id: "t2" }, { id: "t3" }, { id: "t4" }, { id: "t5" }, { id: "t6" }] },
    { id: "b", active: false, tabs: [{ id: "t7" }] },
    { id: "c", active: false, tabs: [] },
  ];
  const ag = (address: string, space: string, tab: string, status: string) => ({ address, space, tab, status });
  const list = [ag("1", "a", "t1", "idle"), ag("2", "a", "t2", "working"), ag("3", "a", "t3", "done"), ag("4", "a", "t4", "blocked"), ag("5", "a", "t5", "working"), ag("6", "b", "t7", "idle")];
  const since: Record<string, number> = { "2": 100, "5": 200, "3": 50, "4": 10, "1": 999 };
  // Without opts: the shown space alone is open (the old behavior); tab order kept.
  const old = buildTree(spaces, list);
  expect(old.map((p: any) => [p.space.id, p.open, p.shown])).toEqual([["a", true, true], ["b", false, false], ["c", false, false]]);
  expect(old[0].groups.map((g: any) => g.tab.id)).toEqual(["t1", "t2", "t3", "t4", "t5", "t6"]);
  // With folds: only the folded one is folded, whichever space is shown.
  const tree = buildTree(spaces, list, new Set(), new Set(), { folded: new Set(["a"]), sinceOf: (a: any) => since[a.address] ?? 0 });
  expect(tree.map((p: any) => [p.space.id, p.open, p.shown])).toEqual([["a", false, true], ["b", true, false], ["c", true, false]]);
  // An agent whose space isn't listed yet (a machine loading) gets a folded project of its own.
  const loading = buildTree(spaces, [ag("9", "z", "t9", "idle")], new Set(), new Set(), { folded: new Set() });
  expect(loading.map((p: any) => [p.space.id, p.open])).toEqual([["a", true], ["b", true], ["c", true], ["z", false]]);
  // Blocked, done, then working newest first, idle, and the empty tab last.
  expect(tree[0].groups.map((g: any) => g.tab.id)).toEqual(["t4", "t3", "t5", "t2", "t1", "t6"]);
  // A helper's block ranks its parent's tab as blocked; a crashed row sorts with them; ties keep tab order.
  const urgent = buildTree(spaces, list, new Set(["1"]), new Set(), { folded: new Set(), sinceOf: () => 0 });
  expect(urgent[0].groups.map((g: any) => g.tab.id)).toEqual(["t1", "t4", "t3", "t2", "t5", "t6"]);
  const g = (id: string, ...statuses: string[]) => ({ tab: { id }, members: statuses.map((status, i) => ({ address: `${id}${i}`, status })) });
  const sorted = sortGroups([g("x", "idle"), g("y", "crashed"), g("z", "idle", "working")], (a: any) => a.status, () => 0);
  expect(sorted.map((x: any) => x.tab.id)).toEqual(["y", "z", "x"]);
});

test("astrolabe-agents tree.js: urgencyList puts each tab in its most urgent agent's run, done with idle, cold idle as frozen, old idle as stale", async () => {
  const { buildTree, urgencyList, STALE_MS } = await treeJs();
  const spaces = [
    { id: "a", name: "A", active: true, tabs: [{ id: "t1" }, { id: "t2" }, { id: "t3" }, { id: "t4" }] },
    { id: "b", name: "B", active: false, tabs: [{ id: "t5" }, { id: "t6" }] },
  ];
  const ag = (address: string, space: string, tab: string, status: string | null) => ({ address, space, tab, status });
  // t1 working + idle; t2 done; t3 unknown status; t4 idle long ago; t5 done; t6 crashed.
  const list = [ag("1", "a", "t1", "working"), ag("2", "a", "t1", "idle"), ag("3", "a", "t2", "done"), ag("4", "a", "t4", "idle"), ag("5", "b", "t5", "done"), ag("6", "b", "t6", "crashed"), ag("7", "a", "t3", null)];
  const now = 100 * 3600000;
  const since: Record<string, number> = { "3": now - 10, "5": now - 5, "4": now - STALE_MS - 1, "7": now - 1000 };
  const tree = buildTree(spaces, list, new Set(), new Set(), { folded: new Set(), sinceOf: () => 0 });
  const runs = urgencyList(tree, new Set(), (a: any) => since[a.address] ?? 0, () => [], { now });
  // Crashed needs you; a working agent beats its idle tabmate. In a run projects keep the sidebar's
  // order (t5 is newer than t2, and still after it); in a project done sorts ahead of idle, newest first;
  // an unknown status is idle; an idle tab older than 8 h is stale; a tab with no time is never stale.
  expect(runs.map((x: any) => [x.status, x.items.map((i: any) => `${i.project.space.id}/${i.group.tab.id}`)])).toEqual([
    ["blocked", ["b/t6"]], ["working", ["a/t1"]], ["idle", ["a/t2", "a/t3", "b/t5"]], ["stale", ["a/t4"]],
  ]);
  // A blocked helper makes its parent's tab need you.
  expect(urgencyList(tree, new Set(["3"]), () => 0, () => [], { now })[0].items.map((i: any) => i.group.tab.id)).toEqual(["t2", "t6"]);
  // A working sub-agent drawn under an idle agent (it left `agents`) puts that agent's tab in Working.
  const kid = ag("9", "a", "t9", "working");
  const busy = urgencyList(tree, new Set(), () => 0, (a: any) => (a.address === "7" ? [kid] : []), { now });
  expect(busy.find((x: any) => x.status === "working").items.map((i: any) => i.group.tab.id)).toEqual(["t1", "t3"]);
  // A pinned agent leaves its tab for Pinned, on top; its tabmates stay where their state puts them.
  const pinnedTree = buildTree(spaces, list.map((a) => (a.address === "2" ? { ...a, pinned: true } : a)), new Set(), new Set(), { folded: new Set(), sinceOf: () => 0 });
  const withPin = urgencyList(pinnedTree, new Set(), () => 0, () => [], { now });
  expect(withPin[0].status).toBe("pinned");
  expect(withPin[0].items.map((i: any) => i.group.members.map((m: any) => m.address))).toEqual([["2"]]);
  expect(withPin.find((x: any) => x.status === "working").items.map((i: any) => i.group.members.map((m: any) => m.address))).toEqual([["1"]]);
  expect(urgencyList([], new Set())).toEqual([]);
  // Cold freezes an idle tab, never a finished one, and only when every agent in it is cold.
  const cold = (...ids: string[]) => urgencyList(tree, new Set(), () => 0, (a: any) => (a.address === "7" ? [ag("9", "a", "t9", "idle")] : []), { now, isCold: (a: any) => ids.includes(a.address) }).find((x: any) => x.status === "frozen")?.items.map((i: any) => i.group.tab.id);
  expect(cold("3", "4", "7")).toEqual(["t4"]);
  expect(cold("7", "9")).toEqual(["t3"]);
  // Over 8 h beats cold.
  expect(urgencyList(tree, new Set(), (a: any) => since[a.address] ?? 0, () => [], { now, isCold: () => true }).slice(-2).map((x: any) => [x.status, x.items.map((i: any) => i.group.tab.id)])).toEqual([["frozen", ["t3"]], ["stale", ["t4"]]]);
  // The shown tab never freezes or goes stale: it stays in Idle.
  const shownTree = buildTree(spaces.map((sp) => ({ ...sp, tabs: sp.tabs.map((t) => (t.id === "t4" ? { ...t, active: true } : t)) })), list, new Set(), new Set(), { folded: new Set(), sinceOf: () => 0 });
  const kept = urgencyList(shownTree, new Set(), (a: any) => since[a.address] ?? 0, () => [], { now, isCold: (a: any) => a.address === "4" });
  expect(kept.some((x: any) => x.status === "frozen" || x.status === "stale")).toBe(false);
  expect(kept.find((x: any) => x.status === "idle").items.map((i: any) => i.group.tab.id)).toContain("t4");
  // A click on a row under an open heading leaves it there; folded, its tab shows in Idle.
  const runOf = (...folded: string[]) => urgencyList(shownTree, new Set(), (a: any) => since[a.address] ?? 0, () => [], { now, folded: new Set(folded) }).find((x: any) => x.items.some((i: any) => i.group.tab.id === "t4")).status;
  expect([runOf(), runOf("frozen"), runOf("stale")]).toEqual(["stale", "stale", "idle"]);
});

// Cameron, 2026-12-27: "that 8 seconds is gone.. i can't find the thing to undo it."
test("astrolabe-agents undo.js: the last thing taken away can be undone for 10 minutes, and only undone", async () => {
  const src = (await readFile(new URL("../defaults/mods/astrolabe-agents/undo.js", import.meta.url), "utf8")).replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  const { undoRecord, undoState } = new Function(`${src}; return { undoRecord, undoState };`)();
  const record = undoRecord("Removed lab", "astrolabe-projects.restore:lab", 1000);
  expect([undoState(record, 1000 + 599_999), undoState(record, 1000 + 600_000)]).toEqual([record, null]);
  for (const bad of [null, {}, "x", { ...record, action: "terminal.kill" }, { ...record, action: "astrolabe-projects.remove:lab" }, { ...record, label: "" }]) expect(undoState(bad, 1000)).toBeNull();
});

test("astrolabe-agents tree.js: withUnder takes a live terminal on the same machine, and else keeps the core's parent", async () => {
  const { withUnder } = await treeJs();
  const t = (address: string, parent: string | null, under?: unknown, state = "live") => ({ address, parent, state, labels: under === undefined ? {} : { under } });
  const all = [
    t("a", null), t("b", "a", "c"), t("c", null, " a "), t("self", "a", "self"), t("dead", "a", "old"), t("old", null, undefined, "finished"),
    t("blank", "a", " "), t("odd", "a", 7), t("vps/a", null), t("vps/b", null, "a"), t("vps/c", "vps/a", "c9"), t("far", "a", "vps/a"),
    { address: "bare", parent: "a", state: "live" },
  ];
  const before = JSON.stringify(all);
  const parents = Object.fromEntries(withUnder(all).map((x: any) => [x.address, x.parent]));
  expect(parents).toEqual({ a: null, b: "c", c: "a", self: "a", dead: "a", old: null, blank: "a", odd: "a", "vps/a": null, "vps/b": "vps/a", "vps/c": "vps/a", far: "a", bare: "a" });
  expect(JSON.stringify(all)).toBe(before);
  expect(withUnder(null)).toEqual([]);
  const unlabeled = [t("a", null), t("b", "a")];
  expect(withUnder(unlabeled)).toBe(unlabeled);
});

test("astrolabe-agents tree.js: looped finds every terminal in a parent loop and nothing that only leads into one", async () => {
  const { looped } = await treeJs();
  const t = (address: string, parent: string | null) => ({ address, parent });
  // a is its own parent; b and c are each other's; d leads into the b-c loop; e and f are a plain chain.
  const found = looped([t("a", "a"), t("b", "c"), t("c", "b"), t("d", "b"), t("e", null), t("f", "e"), t("g", "gone")]);
  expect([...found].sort()).toEqual(["a", "b", "c"]);
  expect(looped([]).size).toBe(0);
  expect(looped(null).size).toBe(0);
});

// A seeded walk over small random parent graphs, odd addresses included. Each terminal is walked once
// now; the answer must stay what a walk from each terminal says: it comes back to where it started.
const seeded = (seed: number) => () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
test("astrolabe-agents tree.js: looped answers as a walk from every terminal does", async () => {
  const { looped } = await treeJs();
  const walk = (terminals: any[]) => {
    const parent = new Map(terminals.map((t) => [t?.address, t?.parent]));
    const out = new Set();
    for (const start of parent.keys()) {
      const seen = new Set();
      let at: any = start;
      while (at && !seen.has(at)) { seen.add(at); at = parent.get(at); }
      if (at === start) out.add(start);
    }
    return out;
  };
  const rnd = seeded(7);
  const names = ["a", "b", "c", "d", "e", "f", "g", "", null, undefined, NaN, 0, "gone"];
  const pick = () => names[Math.floor(rnd() * names.length)];
  for (let i = 0; i < 5000; i++) {
    const all = Array.from({ length: Math.floor(rnd() * 9) }, () => (rnd() < 0.05 ? null : { address: pick(), parent: pick() }));
    expect([...looped(all)].map(String).sort()).toEqual([...walk(all)].map(String).sort());
  }
});

// buildTree gathers agents by space and tab in one pass and ranks a tab without making lists: the
// projects, tabs and agents it returns, and their order, are what the filters and sorts gave before.
test("astrolabe-agents tree.js: buildTree's order matches filtering every space and tab, and sorting by rank", async () => {
  const { buildTree } = await treeJs();
  const RANK: Record<string, number> = { blocked: 4, crashed: 4, done: 3, working: 2, idle: 1 };
  const rnd = seeded(11);
  const statuses = ["blocked", "done", "working", "idle", "crashed", "error", undefined];
  for (let i = 0; i < 400; i++) {
    const spaces = Array.from({ length: 1 + Math.floor(rnd() * 4) }, (_, s) => ({ id: `s${s}`, active: s === 0, tabs: Array.from({ length: Math.floor(rnd() * 4) }, (_, t) => ({ id: `s${s}t${t}`, active: t === 0 })) }));
    const agents = Array.from({ length: Math.floor(rnd() * 14) }, (_, n) => {
      const s = Math.floor(rnd() * (spaces.length + 1)); // one more: a space nobody lists yet
      const t = Math.floor(rnd() * 5); // past the listed tabs: a tab its space doesn't list yet
      return { address: `a${n}`, space: `s${s}`, tab: `s${s}t${t}`, status: statuses[Math.floor(rnd() * statuses.length)], pinned: rnd() < 0.2, since: Math.floor(rnd() * 4) * 1000 };
    });
    const urgent = new Set(agents.filter(() => rnd() < 0.1).map((a) => a.address));
    const kids = new Map(agents.map((a) => [a.address, rnd() < 0.2 ? [{ address: `${a.address}k`, status: statuses[Math.floor(rnd() * 4)], since: 5000 }] : []]));
    const kidsOf = (a: any) => kids.get(a.address) ?? [];
    const sinceOf = (a: any) => a.since;
    const tree = buildTree(spaces, agents, urgent, new Set(), { folded: new Set(), sinceOf, kidsOf });
    // The same, the long way.
    const statusOf = (a: any) => (a.status === "blocked" || a.status === "crashed" || urgent.has(a.address) ? "blocked" : a.status);
    const rank = (a: any) => RANK[statusOf(a)] ?? 0;
    const unknown = [...new Set(agents.filter((a) => !spaces.some((s) => s.id === a.space)).map((a) => a.space))].map((id) => ({ id, tabs: [] as any[] }));
    const expected = [...spaces, ...unknown].map((space) => {
      const mine = agents.filter((a) => a.space === space.id);
      const groups = space.tabs.map((tab: any) => mine.filter((a) => a.tab === tab.id)).map((here: any[]) => [...here.filter((a) => a.pinned), ...here.filter((a) => !a.pinned)]);
      for (const a of mine) if (!space.tabs.some((t: any) => t.id === a.tab)) {
        const at = groups.findIndex((g: any[], gi: number) => gi >= space.tabs.length && g[0].tab === a.tab);
        if (at >= 0) groups[at].push(a); else groups.push([a]);
      }
      const keyed = groups.map((members: any[], i: number) => {
        const all = members.flatMap((a) => [a, ...kidsOf(a)]);
        const top = all.reduce((m, a) => Math.max(m, rank(a)), 0);
        const at = all.filter((a) => rank(a) === top).reduce((m, a) => Math.max(m, Number(sinceOf(a)) || 0), 0);
        return { members, pin: members.some((a) => a.pinned === true) ? 1 : 0, top, at, i };
      });
      keyed.sort((x, y) => y.pin - x.pin || y.top - x.top || y.at - x.at || x.i - y.i);
      return keyed.map((g) => g.members.map((a: any) => a.address));
    });
    expect(tree.map((p: any) => p.groups.map((g: any) => g.members.map((a: any) => a.address)))).toEqual(expected);
  }
});

test("astrolabe-agents tree.js: clickFor runs only show, select and focus", async () => {
  const { clickFor } = await treeJs();
  expect(clickFor({ kind: "project", id: "s1" })).toEqual({ command: "space.select", args: { id: "s1" } });
  expect(clickFor({ kind: "group", id: "t1" })).toEqual({ command: "tab.select", args: { id: "t1" } });
  expect(clickFor({ kind: "agent", pane: "p1" })).toEqual({ command: "pane.focus", args: { pane: "p1" } });
  // The Needs you chip focuses the pane too; it opens no review until CAM-2395.
  expect(clickFor({ kind: "chip", pane: "p1" })).toEqual({ command: "pane.focus", args: { pane: "p1" } });
  for (const bad of [null, {}, { kind: "agent" }, { kind: "group" }, { kind: "approve", id: "x" }]) expect(clickFor(bad)).toBeNull();
});

test("astrolabe-asks parked.js: Parked lists what runs on this computer with no pane", async () => {
  const { parkedRows } = await import("../defaults/mods/astrolabe-asks/parked.js");
  const terminals = [
    { address: "t1", state: "live" }, { address: "t2", state: "live" }, { address: "t3", state: "exited" },
    { address: "vps/t4", state: "live" }, { terminal: "t5" }, { address: "t6", state: "live", parent: "t1" },
  ];
  const panes = [{ pane: "p1", terminal: "t1" }];
  const rows = parkedRows(terminals, panes, null, "/h");
  // FORK(parked-end): End warns about sub-agents only on a row that has them.
  expect(rows.map((r: any) => [r.id, r.kids])).toEqual([["t2", false], ["t5", false], ["t6", false]]);
  expect(parkedRows(terminals, [], null, "/h").find((r: any) => r.id === "t1")!.kids).toBe(true);
  // One End was just pressed on is listed as ended, so neither has it here.
  const ending = { t2: { session: "s", at: 1 } };
  expect(parkedRows(terminals, panes, ending, "/h")).toHaveLength(2);
  expect(parkedRows([], [], null, "/h")).toEqual([]);
});

// FORK(parked-end): auto-end for parked shells, and End in the parked list.
test("parked-end: a parked idle shell ends once its time is up; agents, programs, parents, pinned and shown ones never do", async () => {
  const { plan, limitMs } = await load("parked-end", ["plan", "limitMs"]);
  const H = 3_600_000;
  expect(limitMs({ parked_auto_end: "4" })).toBe(4 * H);
  expect(limitMs({ parked_auto_end: "off" })).toBeNull();
  expect(limitMs({})).toBeNull();
  expect(limitMs(undefined)).toBeNull();
  const sh = { key: "shell", shell: true, agent: false };

  const terminals = [
    { address: "t1", state: "live", pid: 11, status: null, program: sh, foreground: { pid: 11, argv: ["-zsh"] } },
    { address: "t2", state: "live", pid: 12, status: null, program: sh, foreground: { pid: 12, argv: ["-zsh"] } },
    { address: "t3", state: "live", pid: 13, status: "idle", program: { key: "claude", shell: false, agent: true } },
    { address: "t4", state: "live", pid: 14, parent: "t3", program: sh, foreground: { pid: 14, argv: ["-zsh"] } },
    { address: "t5", state: "live", pid: 15, labels: { "herdr.pinned": "1" }, program: sh, foreground: { pid: 15, argv: ["-zsh"] } },
    { address: "vps/t6", state: "live", pid: 16, program: sh, foreground: { pid: 16, argv: ["-zsh"] } },
    { address: "t7", state: "finished", pid: 17, program: sh, foreground: { pid: 17, argv: ["-zsh"] } },
    { address: "t8", state: "live", pid: 18, program: sh, foreground: { pid: 18, argv: ["-zsh"] } },
    // A dev server, an editor, an agent CLI that hasn't reported: not the shell itself.
    { address: "t9", state: "live", pid: 19, status: null, program: { key: "vite", shell: false, agent: false } },
    { address: "t10", state: "live", pid: 20, status: null },
    // A script, a -c command, and a subshell (a fork of the shell, another pid): running, not idle.
    { address: "t16", state: "live", pid: 26, status: null, program: sh, foreground: { pid: 26, argv: ["bash", "deploy.sh"] } },
    { address: "t17", state: "live", pid: 27, status: null, program: sh, foreground: { pid: 27, argv: ["sh", "-c", "make; make test"] } },
    { address: "t18", state: "live", pid: 28, status: null, program: sh, foreground: { pid: 99, argv: ["-zsh"] } },
    // Interactive flags are still a prompt; a long flag carrying a command is not.
    { address: "t19", state: "live", pid: 29, status: null, program: sh, foreground: { pid: 29, argv: ["zsh", "-i"] } },
    { address: "t20", state: "live", pid: 30, status: null, program: sh, foreground: { pid: 30, argv: ["bash", "--login"] } },
    { address: "t21", state: "live", pid: 31, status: null, program: sh, foreground: { pid: 31, argv: ["fish", "--command=npm run dev"] } },
    { address: "t22", state: "live", pid: 32, status: null, program: sh, foreground: { pid: 32, argv: ["zsh", "-lic", "x"] } },
    // Core sent no foreground process: the shell can't be told from what runs in it.
    { address: "t15", state: "live", pid: 25, status: null, program: sh },
    // A shell with a sub-agent: ending it would end the sub-agent too.
    { address: "t11", state: "live", pid: 21, status: null, program: sh, foreground: { pid: 21, argv: ["-zsh"] } },
    { address: "t12", state: "live", pid: 22, status: "working", parent: "t11", program: sh, foreground: { pid: 22, argv: ["-zsh"] } },
    // Shown as a replacement in a pane, and focused in a layout block.
    { address: "t13", state: "live", pid: 23, status: null, program: sh, foreground: { pid: 23, argv: ["-zsh"] } },
    { address: "t14", state: "live", pid: 24, status: null, program: sh, foreground: { pid: 24, argv: ["-zsh"] } },
  ];
  const panes = [{ pane: "p1", terminal: "t8" }];
  const focus = { terminal: "t14", shown: "t13" };
  // First look: every parked idle shell starts its clock now; nothing ends.
  const first = plan(terminals, panes, {}, 4 * H, 1000, focus);
  expect(first).toEqual({ since: { t1: { at: 1000, pid: 11 }, t2: { at: 1000, pid: 12 }, t19: { at: 1000, pid: 29 }, t20: { at: 1000, pid: 30 } }, end: [], parked: ["t1", "t2", "t19", "t20"] });
  // Four hours on: both end, and their clocks go.
  expect(plan(terminals, panes, first.since, 4 * H, 1000 + 4 * H, focus)).toEqual({ since: {}, end: ["t1", "t2", "t19", "t20"], parked: ["t1", "t2", "t19", "t20"] });
  // Only one the last look also found parked may end; the other keeps its clock.
  expect(plan(terminals, panes, first.since, 4 * H, 1000 + 4 * H, focus, new Set(["t2"]))).toEqual({ since: { t1: { at: 1000, pid: 11 }, t19: { at: 1000, pid: 29 }, t20: { at: 1000, pid: 30 } }, end: ["t2"], parked: ["t1", "t2", "t19", "t20"] });
  // A new process behind the same id (a new core reused t2) starts a fresh clock.
  const reused = terminals.map((t) => (t.address === "t2" ? { ...t, pid: 99, foreground: { pid: 99, argv: ["-zsh"] } } : t));
  expect(plan(reused, panes, first.since, 4 * H, 1000 + 4 * H, focus)).toEqual({ since: { t2: { at: 1000 + 4 * H, pid: 99 } }, end: ["t1", "t19", "t20"], parked: ["t1", "t2", "t19", "t20"] });
  // Given a pane, its clock goes; parked again, it starts over.
  expect(plan(terminals, [...panes, { pane: "p2", terminal: "t1" }], first.since, 4 * H, 2000, focus).since).toEqual({ t2: { at: 1000, pid: 12 }, t19: { at: 1000, pid: 29 }, t20: { at: 1000, pid: 30 } });
  // Off: no clocks, nothing ends.
  expect(plan(terminals, panes, first.since, null, 1000 + 9 * H)).toEqual({ since: {}, end: [], parked: [] });
});

test("parked-end: a look drops a clock before ending it, so a second window's copy never ends it again", async () => {
  const store: Record<string, unknown> = { "parked-end.since": { t1: { at: 0, pid: 1 } } };
  const calls: unknown[] = [];
  let live = true;
  const env = {
    ...(await import("../defaults/mods/parked-end/agents.js")),
    terminals: () => (live ? [{ address: "t1", state: "live", pid: 1, status: null, name: "scratch", program: { shell: true, agent: false }, foreground: { pid: 1, argv: ["bash"] } }] : []),
    panes: () => [],
    focused: () => null,
    notify: (n: unknown) => { calls.push(["notify", n]); },
    layoutOptions: () => ({ parked_auto_end: "1" }),
    run: (name: string, args: unknown) => { calls.push([name, args, store["parked-end.since"]]); },
    shared: (k: string) => store[k],
    setShared: (k: string, v: unknown) => { store[k] = v; },
    checking: () => false,
    Date: { now: () => 2 * 3_600_000 },
  };
  const { ParkedEnd } = await load("parked-end", ["ParkedEnd"], env);
  const a = new ParkedEnd(), b = new ParkedEnd();
  a.init({}, { timer: { every: () => {} }, spawn: () => {} });
  b.init({}, { timer: { every: () => {} }, spawn: () => {} });
  // A copy's first look never ends anything: the clock may be from before a restart.
  a.tick();
  expect(calls).toEqual([]);
  a.tick();
  // The kill, with the clock already gone, and no notice: nothing was running.
  expect(calls).toEqual([["terminal.kill", { terminal: "t1" }, {}]]);
  // The other window looks before the kill lands: no clock, so it starts one and ends nothing.
  b.tick();
  b.tick();
  expect(calls.length).toBe(1);
  live = false;
  b.tick();
  expect(store["parked-end.since"]).toEqual({});
});

test("the tray's Parked tab: what each row says, and what End asks first", async () => {
  const { limitMs, endsIn, endedAgo, shortAge, endAsk, idleShells, parkedRows } = await import("../defaults/mods/astrolabe-asks/parked.js") as any;
  const { limitMs: theirs } = await load("parked-end", ["limitMs"]);
  for (const v of ["off", "1", "4", "24", undefined, "x", "0"]) expect(limitMs({ parked_auto_end: v })).toBe(theirs({ parked_auto_end: v }));
  const H = 3_600_000;
  expect(endsIn({ at: 0 }, 4 * H, 20 * 60_000)).toBe("ends in 4h");
  expect(endsIn({ at: 0 }, 4 * H, 4 * H - 12 * 60_000)).toBe("ends in 12m");
  expect(endsIn({ at: 0 }, 4 * H, 5 * H)).toBe("ends soon");
  expect(endsIn({ at: 0, why: "it has scheduled work" }, H, H)).toBe("stays: it has scheduled work");
  expect(endsIn(undefined, 4 * H, 0)).toBeNull();
  expect(endsIn({ at: 0 }, null, 0)).toBeNull();
  expect([endedAgo(0, 5), endedAgo(0, 5 * 60_000), endedAgo(0, 3 * H), endedAgo(0, 50 * H)]).toEqual(["ended just now", "ended 5m ago", "ended 3h ago", "ended 2d ago"]);
  expect([shortAge(0), shortAge(59 * 60_000), shortAge(47 * H)]).toEqual(["", "59m", "1d"]);
  const claude = { name: "Claude Code", agent: true }, zsh = { name: "zsh", shell: true };
  const rows = parkedRows([
    { address: "t1", program: claude, status: "idle", cwd: "/h/code/forgectl", name: "docs outline" },
    { address: "t2", program: zsh, cwd: "/h/code", title: "zsh" }, { address: "t3", program: { name: "bun" }, cwd: "/srv", title: "bun dev" },
  ], [], null, "/h");
  expect(rows.map((r: any) => r.sub)).toEqual(["Claude · forgectl", "shell · ~/code", "bun · /srv"]);
  // An agent ends with Undo, so it asks nothing, unless helpers end with it or parked-end said it can't come back.
  expect(endAsk(rows[0])).toBeNull();
  expect(endAsk({ ...rows[0], kids: true }).title).toBe("End docs outline and its helpers?");
  expect(endAsk(rows[0], "it is not in the folder its session belongs to").says).toContain("can't be brought back: it is not in");
  expect(endAsk(rows[1])).toEqual({ title: "End zsh?", says: "A shell can't be brought back." });
  expect(endAsk(rows[2]).says).toContain("It stops");
  expect(idleShells(rows, { t1: { at: 0 }, t2: { at: 0 } }).map((r: any) => r.id)).toEqual(["t2"]);
});

test("astrolabe-agents tree.js: its palette and strong colors are sheet-side's, and colors are kept the same way", async () => {
  const { PALETTE, DEFAULT_COLOR, STRONG, assignColors } = await treeJs();
  const spacesJs = await readFile(new URL("../defaults/mods/sheet-side/spaces.js", import.meta.url), "utf8");
  const literal = (re: RegExp) => new Function(`return ${spacesJs.match(re)![1]};`)();
  expect(PALETTE).toEqual(literal(/export const PALETTE = (\[[\s\S]*?\]);/));
  expect(DEFAULT_COLOR).toBe(PALETTE[0][0]);
  expect(spacesJs).toContain("export const DEFAULT_COLOR = PALETTE[0][0];");
  expect(STRONG).toEqual(literal(/const STRONG = (\{[^}]*\});/));
  // A new space gets the least-used color; home gets none; a gone space is dropped only when ready.
  const sp = [{ id: "a", name: "A" }, { id: "b", name: "B" }, { id: "h", name: "~" }];
  expect(assignColors(sp, { a: "ansi6", gone: "ansi3" }, false)).toEqual({ colors: { a: "ansi6", gone: "ansi3", b: "ansi4" }, changed: true });
  expect(assignColors(sp, { a: "ansi6", gone: "ansi3" }, true)).toEqual({ colors: { a: "ansi6", b: "ansi3" }, changed: true });
  expect(assignColors(sp, { a: "ansi6", b: "ansi3" }, true)).toEqual({ colors: { a: "ansi6", b: "ansi3" }, changed: false });
});

test("needs-you: oldest-ask picks the blocked agent waiting longest, and commandAction reads it with any payload", async () => {
  const { oldestAsk, commandAction } = await load("astrolabe-needs-you", ["oldestAsk", "commandAction"]);
  expect(commandAction("oldest-ask")).toBe("oldest-ask");
  expect(commandAction("oldest-ask:x")).toBe("oldest-ask");
  const a = (address: string, status: string, since: number | null, seq = 0) => ({ address, pane: `p-${address}`, status, since, seq });
  expect(oldestAsk([a("1", "blocked", 300), a("2", "blocked", 100), a("3", "working", 50)])?.address).toBe("2");
  // No time sorts after every timed one; a tie goes to the lower seq.
  expect(oldestAsk([a("1", "blocked", null), a("2", "blocked", 900)])?.address).toBe("2");
  expect(oldestAsk([a("1", "blocked", 5, 9), a("2", "blocked", 5, 3)])?.address).toBe("2");
  expect(oldestAsk([a("1", "idle", 1)])).toBeNull();
  expect(oldestAsk(null)).toBeNull();
});

test("needs-you: the jump only focuses a pane, and says so when nothing needs you", async () => {
  const runs: unknown[] = [];
  const toasts: unknown[] = [];
  let list: unknown[] = [{ address: "t9", pane: "p9", status: "blocked", since: 1 }];
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], {
    agents: () => list, run: (c: string, a: unknown) => runs.push([c, a]), notify: (n: unknown) => toasts.push(n), layout: () => ({}),
  });
  const c = new NeedsYou();
  c.jumpToOldest();
  // One focus and nothing else: no key, text or Enter goes to the terminal.
  expect(runs).toEqual([["pane.focus", { pane: "p9" }]]);
  list = [];
  c.jumpToOldest();
  expect(runs.length).toBe(1);
  expect(toasts).toEqual([{ title: "Needs you", body: "Nothing needs you.", level: "info" }]);
  // An agent with only an address still gets only a focus.
  list = [{ address: "t8", status: "blocked", since: 1 }];
  c.jumpToOldest();
  expect(runs.at(-1)).toEqual(["pane.focus", { terminal: "t8" }]);
  const source = await readFile(new URL("../defaults/mods/astrolabe-needs-you/main.js", import.meta.url), "utf8");
  const body = source.match(/^ {2}jumpToOldest\(cx\) \{[\s\S]*?^ {2}\}$/m)![0];
  expect(body).not.toMatch(/send|keys|terminal\.|approve|deny/i);
});

// FORK(astrolabe): the jump reaches relay approvals (CAM-2541). One waiting goes before any
// blocked agent: it times out unanswered. It opens where its card is and moves no focus.
test("needs-you: the jump opens the Asks panel for a relay approval, else the needs-you pane", async () => {
  const runs: unknown[] = [];
  let tree: unknown = { id: "root", children: [{ id: "asks", content: { mod: "astrolabe-asks" } }] };
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], {
    agents: () => [{ address: "t9", pane: "p9", status: "blocked", since: 1 }],
    run: (c: string, a: unknown) => runs.push([c, a]), notify: () => null, layout: () => tree, panes: () => [], focused: () => ({ tab: "c1" }),
  });
  const c = new NeedsYou();
  c.snapshot = { needsYou: [{ id: "apr_1", kind: "tool" }], forms: [] };
  c.raw = "{}";
  const cx = { timer: { after() {} } };
  c.jumpToOldest(cx);
  expect(runs).toEqual([["astrolabe-asks.show", {}]]);
  // A layout with no Asks row: the needs-you pane, which draws the same cards.
  tree = { id: "root", children: [] };
  c.jumpToOldest(cx);
  expect(runs.at(-1)).toEqual(["pane.split", { direction: "right", mod: "agents", props: { view: "needs-you" } }]);
  // A state file that won't parse may hold one: the same.
  c.snapshot = null;
  c.raw = "{half";
  tree = { id: "root", children: [{ id: "asks", content: { mod: "astrolabe-asks" } }] };
  c.jumpToOldest(cx);
  expect(runs.at(-1)).toEqual(["astrolabe-asks.show", {}]);
  // None waiting: the blocked agent, focus only.
  c.raw = "{}";
  c.snapshot = { needsYou: [], forms: [] };
  c.jumpToOldest(cx);
  expect(runs.at(-1)).toEqual(["pane.focus", { pane: "p9" }]);
});

test("needs-you: the jump has a palette entry and the same key in both key files", async () => {
  const read = async (p: string) => JSON.parse(await readFile(new URL(`../defaults/${p}`, import.meta.url), "utf8"));
  const mod = await read("mods/astrolabe-needs-you/mod.json");
  expect(mod.commands.map((c: any) => c.command)).toContain("astrolabe-needs-you.oldest-ask");
  expect((await read("keys.macos.json")).global["cmd-shift-j"]).toBe("astrolabe-needs-you.oldest-ask");
  expect((await read("keys.json")).global["ctrl-shift-j"]).toBe("astrolabe-needs-you.oldest-ask");
  // No key in either file approves or denies anything.
  for (const f of ["keys.json", "keys.macos.json"]) {
    const all = Object.values(await read(f)).flatMap((section: any) => Object.values(section)) as string[];
    expect(all.filter((v) => /approve|deny/i.test(v))).toEqual([]);
  }
});

// A blocked agent, a blocked helper and a blocked Elsewhere row, wide and on the rail.
const busyScene = (width?: number) => treeScene({
  width,
  outside: [{ id: "cm1", name: "cmux-agent", status: "blocked" }, { id: "cm2", name: "cmux-two", status: "working" }],
  helpers: [
    { address: "h3", parent: "o2", state: "live", status: "blocked", name: "helper-c", program: { name: "Claude Code", key: "claude", agent: true } },
    // A helper whose parent ended draws in the Helpers with no parent list, so its row's click is checked too.
    { address: "g9", parent: "gone", state: "live", status: "error", name: "helper-g", program: { name: "Claude Code", key: "claude", agent: true } },
  ],
  // FORK(astrolabe-sessions): one open in a Chat pane, one not, one blocked, one working.
  sessions: [
    { id: "cc-open", harness: "claude-code", space: "s1", mode: "ui", live: true, topic: "Open one", state: "idle", createdAtMs: 1 },
    { id: "cc-new", harness: "claude-code", space: "s2", mode: "detached", live: true, topic: "Not open", state: "blocked", createdAtMs: 2 },
    { id: "pi-work", harness: "pi", space: null, mode: "ui", live: true, state: "working", createdAtMs: 3 },
  ],
  chatPanes: [{ pane: "pc", mod: "astrolabe-session", session: "cc-open" }],
});

// CAM-2392: the Needs you chip (and the rail's "!") breathes. Cameron asked for the working spinner
// back (2026-12-08), as the Agents view draws it. Nothing else in the tree moves.
test("astrolabe-agents: only the Needs you chip and the working spinner move in the tree", async () => {
  const wide = await busyScene();
  // The blocked agent, the blocked helper and the blocked Elsewhere row each drew a Needs you chip.
  const chipUnder = (id: string) => nodesOf(wide.nodes.find((n) => n.id === id)).some((n) => n.id?.startsWith("needs-"));
  expect(["ag-o1", "sub-h3", "outside-row-cm1"].map((id) => `${id}: ${chipUnder(id)}`)).toEqual(["ag-o1: true", "sub-h3: true", "outside-row-cm1: true"]);
  for (const scene of [wide, await busyScene(60)]) {
    expect(scene.nodes.some((n) => n.id?.startsWith("needs-") || textOf(n) === "!")).toBe(true);
    const moving = scene.nodes.filter((n) => n.motion?.length);
    expect(moving.length).toBeGreaterThan(0);
    const breath = (n: any) => (n.id?.startsWith("needs-") || textOf(n) === "!") && n.motion.join() === "loop";
    const spinner = (n: any) => n.id === "working" && /spinner/.test(n.svg ?? "") && n.motion.join() === "spin";
    expect(moving.filter((n) => !breath(n) && !spinner(n)).map((n) => `${n.id}: ${n.motion}`)).toEqual([]);
  }
  // FORK(astrolabe-sessions): a blocked chat breathes too.
  expect(nodesOf(wide.nodes.find((n) => n.id === "chat-row-cc-new")).some((n) => n.id === "needs-chat-cc-new")).toBe(true);
  // Every working row spins: c1 in the open project, the Elsewhere row, d1's working helper when unfolded.
  const working = (await busyScene()).nodes.filter((n) => n.id === "working");
  expect(working.length).toBeGreaterThan(0);
  expect(working.every((n) => n.motion.join() === "spin")).toBe(true);
  const dir = new URL("../defaults/mods/astrolabe-agents/", import.meta.url);
  const code = (await Promise.all(["main.js", "tree.js", "../../shared/agents-fork.js", "../../shared/parts.js"].map((f) => readFile(new URL(f, dir), "utf8")))).join("\n");
  expect(code).not.toMatch(/\.frames\s*\(/);
  expect(code.match(/\.spin\(/g)).toEqual([".spin("]);
});

// What run() is really called with, whatever spelling builds the name: every click and mouse-down
// handler in the tree, fired, runs only show, select, focus, pin, peek and resize.
test("astrolabe-agents: every click in the tree runs only allowed commands", async () => {
  // astrolabe-projects.main: a row's click lets go of the home view, which only shows the tabs (CAM-2799).
  // app.palette and astrolabe-projects.home: the strip's Search and Home (FORK(sidebar-strip)).
  const allowed = new Set(["app.palette", "astrolabe-projects.home", "space.select", "tab.select", "pane.focus", "mod.open", "terminal.pin", "terminal.peek", "layout.resize", "session.flip", "tab.new", "astrolabe-projects.main", "pane.menu", "pane.close"]);
  const seen = new Set<string>();
  for (const scene of [await busyScene(), await busyScene(60)]) {
    const cx = { stop_propagation() {}, notify() {}, spawn: (f: any) => f({ notify() {}, sleep: async () => {} }) };
    for (const n of scene.nodes) for (const h of Object.values(n.handlers ?? {})) (h as Function)({ button: "left" }, cx);
    for (const [command] of scene.runs) seen.add(command);
  }
  expect([...seen].filter((c) => !allowed.has(c))).toEqual([]);
  // The fired handlers reach every row kind's command, so the check above is not empty.
  for (const c of ["space.select", "tab.select", "pane.focus", "tab.new"]) expect(seen.has(c)).toBe(true);
  const { clickFor } = await treeJs();
  for (const kind of ["project", "group", "agent", "chip", "sub", "other", ""]) {
    const c = clickFor({ kind, id: "x", pane: "p", space: { id: "s" }, tab: { id: "t" } });
    if (c) expect(allowed.has(c.command)).toBe(true);
  }
});

// FORK(astrolabe): what each astrolabe-agents file may reach (CAM-2380). The tree sits next to an
// approval surface: it imports nothing native, reads no relay state and runs only show, select and
// focus commands. fork.js (agents/fork.js, byte for byte) keeps its one native import for the agents
// list's needs-you view, which the tree never calls.
test("astrolabe-agents: the update line shows only while the layout asks and a version is set", async () => {
  const { updatedVersion } = await import("../defaults/mods/astrolabe-agents/tree.js");
  const on = { update_line: true };
  expect(updatedVersion({ version: "0.1.21" }, on)).toBe("0.1.21");
  expect(updatedVersion({ version: "0.1.21" }, { update_line: false })).toBe(null);
  expect(updatedVersion({ version: "0.1.21" }, {})).toBe(null);
  for (const bad of [null, {}, { version: "" }, { version: "  " }, { version: 21 }]) expect(updatedVersion(bad, on)).toBe(null);
});

// FORK(update-line): the line's three states (CAM-2829). A waiting build wins over "Updated to".
test("astrolabe-agents: the update line says a build waits, else that one landed, else nothing", async () => {
  const { updateState } = await import("../defaults/mods/astrolabe-agents/tree.js");
  const on = { update_line: true };
  const updated = { version: "0.1.21" };
  const ready = { version: "0.1.22" };
  expect(updateState(updated, null, on)).toEqual({ kind: "updated", version: "0.1.21" });
  expect(updateState(updated, ready, on)).toEqual({ kind: "ready", version: "0.1.22" });
  expect(updateState(null, ready, on)).toEqual({ kind: "ready", version: "0.1.22" });
  expect(updateState(null, null, on)).toBe(null);
  expect(updateState(null, { version: " " }, on)).toBe(null);
  expect(updateState(updated, ready, { update_line: false })).toBe(null);
  expect(updateState(updated, ready, {})).toBe(null);
});

// update.js with stand-in elements: each records its calls, so a test reads the words, the
// tooltip and the click.
async function loadUpdateLine() {
  const source = (await readFile(new URL("../defaults/mods/astrolabe-agents/update.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  type El = { calls: [string, unknown[]][]; kids: unknown[] };
  const el = (): El => {
    const node: El = { calls: [], kids: [] };
    const proxy: any = new Proxy(node, {
      get: (target, key) => (key === "calls" || key === "kids") ? (target as any)[key] : (...args: unknown[]) => {
        if (key === "child") target.kids.push(args[0]);
        else if (key === "when") { if (args[0]) (args[1] as (e: unknown) => unknown)(proxy); }
        else target.calls.push([String(key), args]);
        return proxy;
      },
    });
    return proxy;
  };
  const stub = () => () => ({});
  return new Function("div", "h_flex", "TEXT", "RADIUS", "tall", "lift", "sink", "dim", "dimMore",
    `${source}; return { updateWords, updateLine, updateDot };`)(el, el, { meta: 12 }, { card: 9, control: 6, pill: 999 }, (height: number) => height, stub, {}, stub, {}) as {
      updateWords: (s: unknown) => { text: string; action: string };
      updateLine: (t: unknown, s: unknown, act: () => void) => El;
      updateDot: (t: unknown, s: unknown, act: () => void) => El;
    };
}

test("astrolabe-agents update.js: the words, the action's id and click, and the rail's tooltip for each state", async () => {
  const { updateWords, updateLine, updateDot } = await loadUpdateLine();
  const t = { dim: "#dim", accent: "#accent", hover: "#hover", foreground: "#fg" };
  expect(updateWords({ kind: "updated", version: "0.1.21" })).toEqual({ text: "Updated to 0.1.21", action: "What's new" });
  expect(updateWords({ kind: "ready", version: "0.1.22" })).toEqual({ text: "0.1.22 is ready", action: "Quit to update" });
  // A fork daily build is named as What's new names it, so the line fits the 268 px sidebar.
  expect(updateWords({ kind: "ready", version: "0.1.22-fork-000124" })).toEqual({ text: "Build 124 is ready", action: "Quit to update" });
  expect(updateWords({ kind: "updated", version: "0.1.22-fork-000123" })).toEqual({ text: "Updated to build 123", action: "What's new" });
  expect(updateDot(t, { kind: "ready", version: "0.1.22-fork-000124" }, () => {}).calls).toContainEqual(["tooltip", ["Build 124 is ready · Quit to update"]]);
  const text = (n: any): string[] => typeof n === "string" ? [n] : (n?.kids ?? []).flatMap(text);
  const id = (n: any) => n.calls.find(([k]: [string]) => k === "id")?.[1][0];
  for (const [state, words, actionId] of [
    [{ kind: "updated", version: "0.1.21" }, ["Updated to 0.1.21", "·", "What's new"], "update-line-notes"],
    [{ kind: "ready", version: "0.1.22" }, ["0.1.22 is ready", "·", "Quit to update"], "update-line-quit"],
  ] as const) {
    let clicked = 0;
    const line = updateLine(t, state, () => clicked++);
    expect(text(line)).toEqual([...words]);
    const action: any = line.kids[2];
    expect(action.calls).toContainEqual(["text_color", ["#fg"]]); // gold is for what needs you
    expect(id(action)).toBe(actionId);
    (action.calls.find(([k]: [string]) => k === "on_click")[1][0] as () => void)();
    expect(clicked).toBe(1);
    // Cameron's alignment note: the line's text sits where the Parked row's does (8 + 8 px, 28 px
    // tall, centred), and the link has no padding, so the gaps around "·" match.
    for (const [k, v] of [["mx", 8], ["px", 8], ["h", 28]] as const) expect(line.calls).toContainEqual([k, [v]]);
    expect(line.calls).toContainEqual(["items_center", []]);
    expect(action.calls.some(([k]: [string]) => k === "px" || k === "pl" || k === "pr")).toBe(false);
    const dot = updateDot(t, state, () => {});
    expect(dot.calls).toContainEqual(["tooltip", [words.join(" ")]]);
  }
});

// FORK(update-line): the two copies of buildName (mods can't import across folders) are the same
// function and agree with What's new's versionLabel (defaults/frame/whatsnew/fork.js).
test("update-line: buildName in update.js and build-fork.js match each other and What's new", async () => {
  const { versionLabel } = await import("../defaults/frame/whatsnew/fork.js");
  const fn = async (f: string) => {
    const src = await readFile(new URL(f, import.meta.url), "utf8");
    const body = src.match(/^export function buildName\(version\) \{\n[\s\S]*?\n\}\n/m)?.[0];
    expect(`${f}: ${body ? "found" : "missing"}`).toBe(`${f}: found`);
    return body as string;
  };
  const [agents, side] = await Promise.all(["../defaults/mods/astrolabe-agents/update.js", "../defaults/mods/sheet-side/build-fork.js"].map(fn));
  expect(side).toBe(agents);
  const buildName = new Function(`${agents.replace(/^export /, "")}; return buildName;`)() as (v: unknown) => string;
  for (const v of ["0.1.22-fork-000124", "0.1.21-fork-000007", "0.1.21-fork-999999", "0.1.21", "0.1.21-fork-12", "1.0.0-beta", "0.1.21-fork-0001240"]) {
    const label = versionLabel(v);
    expect(buildName(v)).toBe(label.base ? label.name : v);
  }
});

// FORK(update-line): sheet-side's foot Settings tooltip says which build runs (CAM-2829).
test("sheet-side build-fork.js: the Settings tooltip names version, sha and latest on the astrolabe layout only", async () => {
  const source = (await readFile(new URL("../defaults/mods/sheet-side/build-fork.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const { buildTip } = new Function("layoutOptions", "shared", `${source}; return { buildTip };`)(() => ({}), () => null);
  const on = { update_line: true };
  const build = { version: "0.1.21", sha: "a1b2c3d", latest: true };
  expect(buildTip(build, null, on)).toBe("0.1.21 · a1b2c3d · latest");
  expect(buildTip({ ...build, latest: false }, null, on)).toBe("0.1.21 · a1b2c3d");
  expect(buildTip({ ...build, sha: null, latest: false }, null, on)).toBe("0.1.21");
  expect(buildTip(build, { version: "0.1.22" }, on)).toBe("0.1.21 · a1b2c3d · update waiting");
  expect(buildTip(build, null, {})).toBe(null);
  expect(buildTip(null, null, on)).toBe(null);
  expect(buildTip({ ...build, version: "0.1.22-fork-000124" }, null, on)).toBe("Astrolabe build 124 · a1b2c3d · latest");
  // main.js reaches it by one marked seam, with upstream's "Settings" as the fallback.
  const main = await readFile(new URL("../defaults/mods/sheet-side/main.js", import.meta.url), "utf8");
  expect(main).toContain('import { settingsTip } from "./build-fork.js"; // FORK(update-line)');
  expect(main).toContain('this.button(t, "sheet-settings", "settings", settingsTip(), () => run("app.settings")) // FORK(update-line)');
  expect(source).toContain('?? "Settings"');
});

// FORK(update-line): main.js's own wiring, not a stand-in: the waiting line's action runs
// app.update; the updated line's runs app.whats_new and clears fork.updated (CAM-2829).
test("astrolabe-agents main.js: Quit to update runs app.update, What's new runs app.whats_new", async () => {
  const main = await readFile(new URL("../defaults/mods/astrolabe-agents/main.js", import.meta.url), "utf8");
  const block = main.match(/^\s*const update = updateState\([\s\S]*?\n\s*const updateAct = \(\) => \{[\s\S]*?\n\s*\};\n/m)?.[0];
  expect(block).toBeTruthy();
  expect(main).toContain(".when(Boolean(update), (el) => el.child(collapsed ? updateDot(t, update, updateAct) : updateLine(t, update, updateAct)))");
  const { updateState } = await import("../defaults/mods/astrolabe-agents/tree.js");
  const wire = (values: Record<string, unknown>) => {
    const ran: string[] = [];
    const wrote: [string, unknown][] = [];
    const act = new Function("updateState", "shared", "setShared", "run", "layoutOptions", `${block}; return updateAct;`)(
      updateState, (k: string) => values[k] ?? null, (k: string, v: unknown) => wrote.push([k, v]),
      (c: string) => ran.push(c), () => ({ update_line: true })) as () => void;
    act();
    return { ran, wrote };
  };
  expect(wire({ "fork.update_ready": { version: "0.1.22-fork-000124" }, "fork.updated": { version: "0.1.21" } })).toEqual({ ran: ["app.update"], wrote: [] });
  expect(wire({ "fork.updated": { version: "0.1.22-fork-000123" } })).toEqual({ ran: ["app.whats_new"], wrote: [["fork.updated", null]] });
});

test("astrolabe-agents: each file uses only its allowed imports, commands and shared keys", async () => {
  const { readdir } = await import("node:fs/promises");
  const dir = new URL("../defaults/mods/astrolabe-agents/", import.meta.url);
  expect((await readdir(dir)).sort()).toEqual(["chats.js", "drag.js", "held.js", "logo.svg", "main.js", "mod.json", "panes.js", "star-outline.svg", "star.svg", "steps.js", "strip.js", "terminals.js", "tree.js", "trouble.js", "undo.js", "update.js"]);
  const code = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const read = async (f: string) => code(await readFile(new URL(f, dir), "utf8"));
  const [main, tree, fork, trouble, update] = await Promise.all(["main.js", "tree.js", "../../shared/agents-fork.js", "trouble.js", "update.js"].map(read));
  const imports = (s: string) => (s.match(/^\s*import\b[^;]*;/gm) ?? []).map((l) => l.trim());
  const herdrNames = (s: string) => [...s.matchAll(/import\s*\{([^}]*)\}\s*from\s*"herdr"/g)].flatMap((m) => m[1].split(",").map((n) => n.trim()).filter(Boolean));
  for (const [f, src] of Object.entries({ main, tree })) {
    expect(`${f}: ${src.match(/\bimport\s*\(|^\s*export\b[^;\n]*\bfrom\b/m)?.[0] ?? "none"}`).toBe(`${f}: none`);
    for (const word of ["herdr-native", "approvalCard", "approvalChip", "readTextFile", "watchFolder", "writeTextFile", "astrolabe.state", "astrolabe-ctl", "operator.sock"]) {
      expect(`${f}: ${src.includes(word) ? word : "clean"}`).toBe(`${f}: clean`);
    }
    // herdr's exec and hc as calls (a regex's own .exec() is fine).
    expect(`${f}: ${src.match(/(?<![.\w])(exec|hc)\s*\(/)?.[0] ?? "clean"}`).toBe(`${f}: clean`);
  }
  // tree.js and trouble.js are pure: they import nothing.
  expect(imports(tree)).toEqual([]);
  expect(imports(trouble)).toEqual([]);
  // update.js draws one line: no herdr access; main.js runs its click.
  expect(imports(update).map((i) => i.match(/"([^"]+)";$/)?.[1])).toEqual(["gpui-kit", "gpui-base", "astrolabe/tokens.js"]);
  // FORK(held-close): held.js draws the Held line the same way.
  expect(imports(await read("held.js")).map((i) => i.match(/"([^"]+)";$/)?.[1])).toEqual(["gpui-kit", "gpui-base", "astrolabe/tokens.js"]);
  // FORK(undo-line): undo.js too.
  expect(imports(await read("undo.js")).map((i) => i.match(/"([^"]+)";$/)?.[1])).toEqual(["gpui-kit", "gpui-base", "astrolabe/tokens.js"]);
  // main.js: these sources, and from herdr only these names.
  const sources = imports(main).map((i) => i.match(/"([^"]+)";$/)?.[1]);
  expect(sources).toEqual(["gpui-kit", "gpui-base", "herdr", "astrolabe/agents-fork.js", "./tree.js", "./trouble.js", "astrolabe/tokens.js", "astrolabe/parts.js", "./update.js", "./drag.js", "./steps.js", "./held.js", "./undo.js", "./chats.js", "./strip.js", "./terminals.js", "./panes.js"]);
  // FORK(sidebar-strip): strip.js and shared card.js only draw: main.js runs every click.
  for (const f of ["strip.js", "../../shared/card.js"]) expect(herdrNames(await read(f))).toEqual([]);
  // FORK(astrolabe-sessions): chats.js ends one chat and nothing else: its one command is `astrolabe-ctl kill <id>`.
  const chats = await read("chats.js");
  expect(herdrNames(chats).sort()).toEqual(["copyId", "exec", "notify", "openOverlay", "panes", "run", "setShared", "shared", "spaces"]);
  expect([...chats.matchAll(/(?<![.\w])exec\(([^{]*)\{/g)].map((m) => m[1])).toEqual(['"astrolabe-ctl", ["kill", id], ']);
  expect([...new Set([...chats.matchAll(/(?<![.\w])run\(\s*([^\s,)]+)/g)].map((m) => m[1]))].sort()).toEqual(['"astrolabe-projects.main"', '"pane.close"', '"pane.focus"', '"pane.menu"', '"tab.new"']);
  // FORK(terminal-rows): terminals.js is pure too.
  expect(imports(await read("terminals.js"))).toEqual([]);
  // FORK(pane-rows): so is panes.js, but for how it cleans a name.
  expect(imports(await read("panes.js"))).toEqual(['import { chatText as plain } from "./tree.js";']);
  // FORK(tab-batch): drag.js moves tabs between spaces, or joins them (FORK(tab-join)), and says so, nothing more.
  const drag = await read("drag.js");
  expect(herdrNames(drag).sort()).toEqual(["notify", "panes", "run", "setShared", "settings", "shared", "spaces"]);
  expect([...new Set([...drag.matchAll(/\brun\(\s*([^\s,)]+)/g)].map((m) => m[1]))].sort()).toEqual(['"astrolabe-projects.main"', '"pane.rename"', '"tab.arrange"', '"tab.move_to_space"']);
  // FORK(astrolabe-steps): steps.js only reads files: `fs`, and only to list and read.
  const steps = await read("steps.js");
  expect(imports(steps)).toEqual(['import * as fs from "fs/promises";']);
  expect([...new Set([...steps.matchAll(/\bio\.(\w+)/g)].map((m) => m[1]))].sort()).toEqual(["readFile", "readdir"]);
  expect(steps.match(/\bfs\.\w+/)).toBeNull();
  // keys: the search field's hint reads the palette's binding (CAM-2608).
  expect(herdrNames(main).sort()).toEqual(["agents", "focused", "home", "keys", "layout", "layoutOptions", "machines", "nextCommand", "openOverlay", "panes", "run", "setAgentOrder", "setShared", "shared", "spaces", "terminals", "theme", "window"].sort());
  // Every command-shaped string in main.js and tree.js is a command or key it may name.
  // app.palette: the search field opens the palette, as sheet-side's does (CAM-2608). astrolabe-projects.home: the mark opens it.
  // astrolabe-projects.main: lets go of the home view (CAM-2799).
  // app.whats_new: the update line's "What's new" (update.js).
  // tab.rename and pane.rename: FORK(tab-batch) a name edited in its row; nextCommand hears the menu's Rename.
  // app.update: the update line's "Quit to update" (update.js), the pill's Restart (CAM-2829).
  // held.reopen: FORK(held-close) the Held line's Reopen (held.js).
  // pane.atmosphere: FORK(atmosphere) a shown pane's warm-to-cold Frozen cache cue (CAM-3698).
  const COMMANDS = ["pane.focus", "tab.select", "space.select", "terminal.pin", "terminal.peek", "layout.resize", "astrolabe-asks.parked", "app.palette", "session.flip", "tab.new", "astrolabe-projects.main", "astrolabe-projects.home", "app.whats_new", "tab.rename", "pane.rename", "app.update", "held.reopen", "pane.atmosphere"];
  // astrolabe.projects: read only, for projects with no space yet (CAM-2610).
  // astrolabe.session: read only, to offer Flip/Open in Chat on relay-backed sessions.
  // astrolabe.sessions: read only, the relay's live sessions for the Chats section (no approval state).
  // name-sync.kept: read only, tabs named like their program on purpose (display only, CAM-2593).
  // fork.updated: the version just updated to, cleared once "What's new" is clicked (update.js).
  // astrolabe.picked: FORK(tab-batch) the picked rows' tabs, which astrolabe-tab-batch reads and clears.
  // parked-end.ended, parked-end.ending: read only, whether the Parked row has anything to lead to and its count.
  // astrolabe.asks.open: read only, whether the tray is open on Parked.
  // fork.update_ready: read only, the build waiting for the app to quit (update.js, CAM-2829).
  // fork.held: read only, the held spaces and tabs, which the foot's Held line counts (FORK(held-close)).
  // astrolabe.sidebar: FORK(pane-rows) which of the footer's sidebar buttons are on (sheet-side look-fork.js reads it).
  const KEYS = ["astrolabe.sidebar", "parked-end.ending", "astrolabe.asks.open", "space.colors", "sidebar.width", "sidebar.collapsed", "herdr.pinned", "astrolabe.trouble", "astrolabe.projects", "astrolabe.session", "astrolabe.sessions", "name-sync.kept", "fork.updated", "fork.update_ready", "astrolabe.picked", "parked-end.ended", "fork.held"];
  for (const [f, src] of Object.entries({ main, tree })) {
    for (const [, , c] of src.matchAll(/(["'`])([a-z][a-z-]*\.[a-z_]+)\1/g)) expect(`${f}: ${c}`).toBe(`${f}: ${[...COMMANDS, ...KEYS].includes(c) ? c : "<not allowed>"}`);
  }
  // run() takes a literal command or clickFor's result; the parked list opens by its own command.
  // undo.action: the foot's Undo line, only what undo.js UNDOES names.
  // The one template: a project row's open, by the name the projects mod looks up itself (CAM-2610).
  for (const [, arg] of main.matchAll(/\brun\(\s*([^\s,)]+)/g)) expect(arg.startsWith('"') || arg === "c.command" || arg === "undo.action" || arg === "`astrolabe-projects.open:${q.name}`").toBe(true);
  expect(tree).not.toContain("mod.open");
  // Shared keys written: the space colors, the rail flag, this layout's sidebar width, the
  // cleared update line, the picked rows (PICKS_KEY, FORK(tab-batch)) and the used or stale undo (UNDO_KEY, null).
  expect([...main.matchAll(/\bsetShared\(\s*([^,]+),/g)].map((m) => m[1].trim()).sort()).toEqual(['"astrolabe.sidebar"', '"fork.updated"', '"sidebar.collapsed"', '"space.colors"', "PICKS_KEY", "PICKS_KEY", "STEPS_KEY", "UNDO_KEY", "UNDO_KEY", "key"]);
  expect(main).toContain('const widthKey = () => JSON.stringify(["sidebar.width", shared("layout")]);');
  // The overlays: the picked tabs' menu and, last, its dialogs (FORK(tab-batch)), sheet-side's space menu, the layout's pane menu, and astrolabe-projects' remove menu on a spaceless project's right-click (CAM-2610, herdr-app#235).
  expect([...main.matchAll(/\bopenOverlay\(([^)]*)\)/g)].map((m) => m[1])).toEqual(['{ mod: "astrolabe-tab-batch", kind: "popup", width: 280, height: BATCH_MENU_H, props: { part: "menu", tabs: batch, pane, name } }', '{ kind: "popup", ...paneMenu(a', '{ mod: "sheet-side", kind: "popup", width: 216, height: 260, props: { menu: "space", space: p.space.id } }', '{ mod: "astrolabe-projects", kind: "popup", width: 200, height: 84, props: { part: "project-menu", name: q.name } }', '{ mod: "astrolabe-tab-batch", kind: "dialog", ...size, modal: true, props: { part, tabs: inSight, name: inSight.length === 1 ? reads(inSight[0]']);
  // fork.js keeps exactly its imports: one native name, approvalCard, called with an id only.
  // FORK(review-items): agents and layout for the review items' group, which opens a file in the
  // Doc pane and focuses a terminal.
  expect(imports(fork)).toEqual(['import { div } from "gpui-kit";', 'import { h_flex, v_flex } from "gpui-base";', 'import { agents, layout, props, run, shared } from "herdr";', 'import { approvalCard, questionCard } from "herdr-native";']);
  expect([...fork.matchAll(/\b(?:approval|question)Card\(([^)]*)\)/g)].map((m) => m[1])).toEqual(["m.id", "m.id"]);
  expect([...fork.matchAll(/\brun\(\s*"([^"]+)"/g)].map((m) => m[1])).toEqual(["pane.split", "pane.split", "pane.focus", "pane.focus"]);
  // The tree never draws an approval card: neither file reaches fork.js's approval rows, the
  // needs-you view or the relay's state (fork.js's own approvalCard stays for the agents copies).
  for (const [f, src] of Object.entries({ main, tree })) {
    expect(`${f}: ${src.match(/\bfork\s*\.\s*(approvalGroup|approvalRow|needsPane|needsPanel|panelHeader|pendingCount)\b/)?.[0] ?? "clean"}`).toBe(`${f}: clean`);
    expect(`${f}: ${src.match(/\bfork\s*\[/)?.[0] ?? "clean"}`).toBe(`${f}: clean`);
  }
});
test("astrolabe-agents tree.js: chatActionFor flips known panes and opens new tabs for pane-less relay sessions", async () => {
  const { chatActionFor } = await treeJs();
  const terms = [
    { address: "t1", labels: { "astrolabe.session": "sess_1" } },
    { address: "t2", labels: {} },
    { address: "t3", labels: { "astrolabe.session": "bad id!" } },
  ];
  expect(chatActionFor({ address: "t1", pane: "p1" }, terms)).toEqual({
    label: "Flip to Chat",
    command: "session.flip",
    args: { pane: "p1", session: "sess_1" },
  });
  expect(chatActionFor({ address: "t1", pane: null }, terms)).toEqual({
    label: "Open in Chat",
    command: "tab.new",
    args: { mod: "astrolabe-session", props: { session: "sess_1" } },
  });
  expect(chatActionFor({ address: "t2", pane: "p2" }, terms)).toBeNull();
  expect(chatActionFor({ address: "t3", pane: "p3" }, terms)).toBeNull();
});

// FORK(astrolabe-sessions): the Chats section lists the relay's live sessions from shared
// "astrolabe.sessions". Any mod can write that key: ids are checked and text is cleaned.
test("astrolabe-agents tree.js: relayChats lists live relay sessions, Needs you first, and opens or focuses their Chat", async () => {
  const { relayChats, CHATS_MAX } = await treeJs();
  const sessions = [
    { id: "cc-idle", harness: "claude-code", space: "s1", mode: "ui", live: true, topic: "Old idle", state: "idle", createdAtMs: 1 },
    { id: "cc-new-idle", harness: "claude-code", space: "s1", mode: "ui", live: true, topic: "New idle", state: "idle", createdAtMs: 5 },
    { id: "pi-ask", harness: "pi", space: "s2", mode: "detached", live: true, topic: "Needs an answer", state: "blocked", createdAtMs: 2 },
    { id: "cc-start", harness: "claude-code", space: null, mode: "ui", live: true, state: "starting", createdAtMs: 3 },
    { id: "cc-term", harness: "claude-code", space: "s1", mode: "terminal", live: true, topic: "In a shell", state: "working", createdAtMs: 4 },
    { id: "cc-gone", harness: "claude-code", space: "s1", mode: "ui", live: false, topic: "Exited", state: "exited", createdAtMs: 9 },
    { id: "cc-labeled", harness: "claude-code", space: "s1", mode: "terminal", live: true, topic: "Has an agent row", state: "working", createdAtMs: 8 },
    { id: "bad id!", live: true, mode: "ui" },
    { id: "unattributed", live: true, mode: "ui" },
    { id: "cc-idle", harness: "pi", live: true, mode: "ui", topic: "Second copy of an id" },
    null,
  ];
  // The window's own shape: a Chat pane's entry names its session (src/window/fork_session.rs add_pane_session).
  const panes = [{ pane: "p9", mod: "astrolabe-session", session: "cc-idle" }, { pane: "p8", mod: "browser-prototype", session: "cc-new-idle" }, { pane: "p7", mod: "astrolabe-session", props: { session: "cc-new-idle" } }];
  const terminals = [{ address: "t1", labels: { "astrolabe.session": "cc-labeled" } }];
  const spaces = [{ id: "s1", name: "Work" }, { id: "s2", name: "Other" }];
  const rows = relayChats(sessions, panes, terminals, spaces);
  expect(rows.map((r: any) => r.id)).toEqual(["pi-ask", "cc-term", "cc-start", "cc-new-idle", "cc-idle"]);
  const by = Object.fromEntries(rows.map((r: any) => [r.id, r]));
  // Open in a Chat pane: focus it. Not open: a new Chat tab. Only an astrolabe-session pane counts.
  expect(by["cc-idle"].click).toEqual({ command: "pane.focus", args: { pane: "p9" } });
  expect(by["cc-new-idle"].click).toEqual({ command: "tab.new", args: { mod: "astrolabe-session", props: { session: "cc-new-idle" } } });
  expect(by["pi-ask"].click).toEqual({ command: "tab.new", args: { mod: "astrolabe-session", props: { session: "pi-ask" } } });
  // In a terminal the app doesn't hold: listed, opens nothing.
  expect(by["cc-term"]).toMatchObject({ inTerminal: true, click: null });
  // Status, title, harness and project.
  expect(by["pi-ask"]).toMatchObject({ status: "blocked", title: "Needs an answer", harness: "Pi", where: "Other" });
  expect(by["cc-start"]).toMatchObject({ status: "working", title: "New chat", harness: "Claude Code", where: "" });
  // A relay before state: idle. A space the app doesn't list: no project name.
  expect(relayChats([{ id: "x1", live: true, mode: "ui", space: "nope" }], [], [], spaces)[0]).toMatchObject({ status: "idle", where: "", harness: "" });
  // Hidden and reordering characters go; long topics are cut.
  const [odd] = relayChats([{ id: "x2", live: true, mode: "ui", topic: "a\u202eb\u0000c\n d" + "z".repeat(200) }], [], [], []);
  expect(odd.title.startsWith("a b c d")).toBe(true);
  expect(Array.from(odd.title).length).toBe(80);
  // At most CHATS_MAX rows; junk in place of a list draws nothing.
  const many = Array.from({ length: 30 }, (_, i) => ({ id: `s${i}`, live: true, mode: "ui", createdAtMs: i }));
  expect(relayChats(many, [], [], []).length).toBe(CHATS_MAX);
  for (const junk of [undefined, null, {}, "x", 3]) expect(relayChats(junk, [], [], [])).toEqual([]);
});

test("astrolabe-agents: the Chats section draws after the projects; a row opens or focuses its Chat", async () => {
  const scene = await busyScene();
  const ids = scene.nodes.map((n) => n.id).filter(Boolean);
  expect(ids.indexOf("relay-chats")).toBeGreaterThan(ids.indexOf("ag-p1"));
  expect(ids.indexOf("relay-chats")).toBeLessThan(ids.indexOf("outside-agents"));
  expect(ids.filter((id: string) => id.startsWith("chat-row-"))).toEqual(["chat-row-cc-new", "chat-row-pi-work", "chat-row-cc-open"]);
  expect(scene.row("chat-row-cc-new")).toContain("Not open");
  expect(scene.row("chat-row-cc-new")).toContain("Other");
  expect(scene.row("chat-row-pi-work")).toContain("New chat");
  const click = (id: string) => {
    const before = scene.runs.length;
    scene.nodes.find((n) => n.id === id).handlers.on_click({ button: "left" }, { stop_propagation() {}, notify() {} });
    return scene.runs.slice(before);
  };
  // Each click first lets the home view go (it may hold the very pane the row focuses).
  const main = ["astrolabe-projects.main", {}];
  expect(click("chat-row-cc-open")).toEqual([main, ["pane.focus", { pane: "pc" }]]);
  expect(click("chat-row-cc-new")).toEqual([main, ["tab.new", { mod: "astrolabe-session", props: { session: "cc-new" } }]]);
  // Nothing on the rail; nothing with no relay sessions.
  expect((await busyScene(60)).nodes.some((n) => n.id === "relay-chats")).toBe(false);
  expect((await treeScene()).nodes.some((n) => n.id === "relay-chats")).toBe(false);
});

test("astrolabe-agents: a chat's ✕ and menu close it, one at work asks first, and Undo opens it again", async () => {
  const kills: any[] = [];
  const chatPanes: any[] = [{ pane: "pc", tab: "t-pc", mod: "astrolabe-session", session: "cc-used" }];
  let answer: any = { code: 0, stdout: "", stderr: "" };
  const scene = await treeScene({
    exec: async (...a: any[]) => { kills.push(a.slice(0, 2)); return answer; },
    sessions: [
      { id: "acp-new", harness: "acp", space: "s1", mode: "ui", live: true, state: "idle", createdAtMs: 4 },
      { id: "cc-used", harness: "claude-code", space: "s1", mode: "ui", live: true, topic: "Used", state: "idle", createdAtMs: 3 },
      { id: "cc-busy", harness: "claude-code", space: "s1", mode: "ui", live: true, topic: "Busy", state: "working", createdAtMs: 2 },
      { id: "cc-term", harness: "claude-code", space: "s1", mode: "terminal", live: true, topic: "Shell", state: "idle", createdAtMs: 1 },
    ],
    chatPanes,
  });
  let wake = () => {}; // ends the wait for the relay to stop listing a closed chat
  const later = { notify() {}, sleep: () => new Promise<void>((done) => { wake = done; }) };
  const cx = { stop_propagation() {}, notify() {}, spawn: (f: any) => f(later) }; // as the app: only a spawned cx can wait
  const settle = async () => { for (let i = 0; i < 5; i++) await Promise.resolve(); };
  const node = (id: string) => scene.redraw().nodes.find((n: any) => n.id === id);
  const press = async (id: string) => { scene.view.overBox = id.replace("chat-close-", "chat-"); node(id).handlers.on_click({ button: "left", click_count: 1 }, cx); await settle(); };
  // Never written in: gone at once, with nothing to bring back.
  await press("chat-close-acp-new");
  expect(kills).toEqual([["astrolabe-ctl", ["kill", "acp-new"]]]);
  expect(node("chat-row-acp-new")).toBeUndefined();
  expect(scene.notes).toEqual([]);
  // Still listed later (it runs again): its row comes back.
  wake();
  await settle();
  expect(node("chat-row-acp-new")).toBeDefined();
  // Written in: its pane closes too, and Undo opens it again.
  await press("chat-close-cc-used");
  expect(scene.runs.at(-1)).toEqual(["pane.close", { pane: "pc" }]);
  expect(scene.notes.at(-1)).toMatchObject({ title: "Closed Used", verb: "Undo", action: { name: "astrolabe-agents.chat-back:cc-used" } });
  expect(scene.written["astrolabe.undo"].action).toBe("astrolabe-agents.chat-back:cc-used");
  expect(scene.view.chatRows.hear("chat-back:cc-used", cx)).toBe(true);
  expect(scene.runs.at(-1)).toEqual(["pane.focus", { pane: "pc" }]);
  expect(scene.written["astrolabe.undo"]).toBe(null);
  expect(node("chat-row-cc-used")).toBeDefined();
  // At work: it asks, and only the answer ends it.
  const before = kills.length;
  await press("chat-close-cc-busy");
  expect(kills.length).toBe(before);
  expect(scene.overlays.at(-1)).toMatchObject({ mod: "confirm", props: { no: "Keep it", yes: "Close chat", command: { name: "astrolabe-agents.chat-end:cc-busy" } } });
  // A failure brings the row back and says so.
  answer = { code: 1, stdout: "", stderr: "no answer" };
  scene.view.chatRows.hear("chat-end:cc-busy", cx);
  await settle();
  expect(node("chat-row-cc-busy")).toBeDefined();
  expect(scene.notes.at(-1)).toMatchObject({ level: "error", verb: "Try again", action: { name: "astrolabe-agents.chat-ask:cc-busy" } });
  // Try again asks again, as the chat is still at work.
  const asked = scene.overlays.length;
  scene.view.chatRows.hear("chat-ask:cc-busy", cx);
  expect(scene.overlays.length).toBe(asked + 1);
  // Its pane is all its space holds: closing that would ask to close the space, so it stays.
  answer = { code: 0, stdout: "", stderr: "" };
  scene.sp.push({ id: "lone", name: "Lone", tabs: [{ id: "t-lone" }] });
  chatPanes[0] = { pane: "pc", tab: "t-lone", mod: "astrolabe-session", session: "cc-used" };
  const ran = scene.runs.length;
  await press("chat-close-cc-used");
  expect(scene.runs.slice(ran)).toEqual([]);
  // Open twice there: one goes, one stays.
  wake();
  await settle();
  chatPanes[1] = { ...chatPanes[0], pane: "pd" };
  await press("chat-close-cc-used");
  expect(scene.runs.slice(ran)).toEqual([["pane.close", { pane: "pd" }]]);
  answer = { code: 1, stdout: "", stderr: "no answer" };
  // One in a terminal ends there: no ✕, no Close. An odd id reaches no command.
  scene.view.overBox = "chat-cc-term";
  expect(node("chat-close-cc-term").handlers?.on_click).toBeUndefined();
  const count = kills.length;
  scene.view.chatRows.hear("chat-end:--help me", cx);
  scene.view.chatRows.hear("chat-end:cc-term", cx);
  scene.view.chatRows.hear("chat-end:not-listed", cx);
  await settle();
  expect(kills.length).toBe(count);
  // The menu: open, a line, close. A pick from an older menu does nothing.
  const menu = () => { scene.view.chatRows.openMenu({ ...scene.view.chatRows.rows.get("acp-new"), open: () => {} }); return scene.runs.at(-1); };
  const [command, args]: any = menu();
  expect(command).toBe("pane.menu");
  expect(args.items.map((x: any) => x?.label ?? null)).toEqual(["Open chat", null, "Close chat"]);
  menu();
  answer = { code: 1, stdout: '{"error":"session acp-new not running"}', stderr: "" }; // it had ended already
  scene.view.chatRows.hear(`row-pick:${args.token}02`, cx);
  expect(kills.length).toBe(count);
  scene.view.chatRows.hear(`row-pick:${args.token + 1}02`, cx);
  await settle();
  expect(kills.at(-1)).toEqual(["astrolabe-ctl", ["kill", "acp-new"]]);
  expect(node("chat-row-acp-new")).toBeUndefined();
});

test("astrolabe-menu: a terminal pane's menu has Move to…, which opens move-pane", async () => {
  const { items } = await load("astrolabe-menu", ["items"], {
    terminals: () => [{ address: "t1", labels: {} }],
    panes: () => [{ pane: "p1" }],
  });
  const list = items({ tab: "pane", target: { pane: "p1", terminal: "t1" } }, null);
  expect(list).toContainEqual(["Move to…", "move-pane", { target: { pane: "p1", terminal: "t1" } }]);
  // Upstream's menu stays without it.
  const upstream = await load("menu", ["items"], { terminals: () => [{ address: "t1", labels: {} }], panes: () => [{ pane: "p1" }] });
  expect(upstream.items({ tab: "pane", target: { pane: "p1", terminal: "t1" } }, null).map((i: unknown[]) => i[1])).not.toContain("move-pane");
});

test("astrolabe-menu: an agent's pane menu pins and unpins it; a shell's has no pin (CAM-2610)", async () => {
  const menuOf = async (term: object) => (await load("astrolabe-menu", ["items"], {
    terminals: () => [{ address: "t1", ...term }], panes: () => [{ pane: "p1" }],
  })).items({ tab: "pane", target: { pane: "p1", terminal: "t1" } }, null);
  expect(await menuOf({ labels: {}, program: { agent: true } })).toContainEqual(["Pin to the top of its tab", "terminal.pin", { terminal: "t1", pinned: true }]);
  expect(await menuOf({ labels: { "herdr.pinned": "1" }, program: { agent: true } })).toContainEqual(["Unpin", "terminal.pin", { terminal: "t1", pinned: false }]);
  expect((await menuOf({ labels: {}, program: { shell: true } })).map((i: unknown[]) => i[1])).not.toContain("terminal.pin");
});

// FORK(attention): a row in error or with an attention note opens its menu with Dismiss; an approval
// doesn't; a dismissed error says so, dim.
test("astrolabe-agents: an error row's menu offers Dismiss; an approval's doesn't; a dismissed row says so", async () => {
  const workers = [
    { address: "e1", space: "s1", tab: "tE", parent: "", status: "blocked", reason: "error" },
    { address: "n1", space: "s1", tab: "tE", parent: "", status: "blocked", reason: "attention" },
    { address: "q1", space: "s1", tab: "tE", parent: "", status: "blocked", reason: "permission" },
    { address: "g1", space: "s1", tab: "tE", parent: "", status: "idle", dismissed: true },
  ];
  const scene = await treeScene({ folded: [], workers });
  const cx = { stop_propagation() {}, notify() {} };
  const targetOf = (id: string) => {
    scene.nodes.find((n) => n.id === `ag-${id}`).handlers.on_mouse_down({}, cx);
    return (scene.overlays.at(-1) as any).props.target;
  };
  expect(targetOf("e1")).toEqual({ pane: "p-e1", terminal: "e1", dismissable: true });
  expect(targetOf("n1")).toEqual({ pane: "p-n1", terminal: "n1", dismissable: true });
  expect(targetOf("q1")).toEqual({ pane: "p-q1", terminal: "q1" });
  expect(targetOf("g1")).toEqual({ pane: "p-g1", terminal: "g1" });
  expect(JSON.stringify(scene.nodes.find((n) => n.id === "ag-g1"))).toContain("Error · dismissed");
  expect(JSON.stringify(scene.nodes.find((n) => n.id === "ag-e1"))).not.toContain("dismissed");
});

// FORK(attention): Dismiss shows only when the sidebar row says the agent's error or note can be put away.
test("astrolabe-menu: a dismissable agent's pane menu starts with Dismiss; others have none", async () => {
  const menuOf = async (target: object) => (await load("astrolabe-menu", ["items"], {
    terminals: () => [{ address: "t1", labels: {}, program: { agent: true } }], panes: () => [{ pane: "p1" }],
  })).items({ tab: "pane", target: { pane: "p1", terminal: "t1", ...target } }, null);
  expect((await menuOf({ dismissable: true }))[0]).toEqual(["Dismiss", "agent.dismiss", { terminal: "t1" }]);
  expect((await menuOf({})).map((i: unknown[]) => i[1])).not.toContain("agent.dismiss");
  expect((await menuOf({ dismissable: "yes" })).map((i: unknown[]) => i[1])).not.toContain("agent.dismiss");
});

// FORK(text-menu)
test("astrolabe-menu: a press on a terminal starts with Copy, Paste, Select all and Find, for that terminal", async () => {
  const menuOf = async (selection: object | null, target: object) => (await load("astrolabe-menu", ["items"], {
    terminals: () => [{ address: "t1", labels: {}, selection }], panes: () => [{ pane: "p1" }],
  })).items({ tab: "pane", target: { pane: "p1", terminal: "t1", ...target } }, null);
  const list = await menuOf(null, { text: true });
  expect(list.slice(0, 4)).toEqual([
    ["Copy", "terminal.copy", { terminal: "t1" }, true],
    ["Paste", "terminal.paste", { terminal: "t1" }],
    ["Select all", "terminal.select_all", { terminal: "t1" }],
    ["Find…", "terminal.search", { terminal: "t1" }],
  ]);
  expect(list.at(-1)[1]).toBe("pane.close");
  expect((await menuOf({ start: {}, end: {} }, { text: true }))[0][3]).toBe(false);
  // The sidebar's row menu has none: its terminal may not be on screen.
  expect((await menuOf(null, {})).map((i: unknown[]) => i[1])).not.toContain("terminal.paste");
});

// FORK(text-menu): "Send right-clicks to pane" shows only where a program would use them; the way back always does.
test("astrolabe-menu: right-clicks can be sent to a program that takes the mouse, never to a shell or an agent", async () => {
  const itemOf = async (program: object, target: object, labels: object = {}) => (await load("astrolabe-menu", ["items"], {
    terminals: () => [{ address: "t1", labels, program }], panes: () => [{ pane: "p1" }],
  })).items({ tab: "pane", target: { pane: "p1", terminal: "t1", ...target } }, null).filter((i: unknown[]) => i[1] === "terminal.right_click");
  const [vim, shell, agent] = [{ key: "vim" }, { shell: true }, { agent: true }];
  const send = [["Send right-clicks to pane", "terminal.right_click", { terminal: "t1", to: "program" }]];
  const back = [["Use Herdr right-click menu", "terminal.right_click", { terminal: "t1", to: "menu" }]];
  expect(await itemOf(vim, { text: true, mouse: true })).toEqual(send);
  expect(await itemOf(vim, { text: true, mouse: false })).toEqual([]);
  expect(await itemOf(shell, { text: true, mouse: false })).toEqual([]);
  // An agent takes the mouse too, for clicks and scrolling.
  expect(await itemOf(agent, { text: true, mouse: true })).toEqual([]);
  // A sidebar row doesn't say, and anything but `true` is no.
  expect(await itemOf(vim, {})).toEqual([]);
  expect(await itemOf(vim, { mouse: "yes" })).toEqual([]);
  // While it is on: also at the prompt the program left behind, on an agent and from the sidebar.
  const on = { "herdr.right-click": "program" };
  for (const [program, target] of [[vim, { mouse: true }], [shell, { text: true, mouse: false }], [agent, { text: true, mouse: true }], [shell, {}]]) {
    expect(await itemOf(program, target, on)).toEqual(back);
  }
});

test("astrolabe-menu: a relay-backed terminal pane offers Flip to Chat", async () => {
  const { items } = await load("astrolabe-menu", ["items"], {
    terminals: () => [{ address: "t1", labels: { "astrolabe.session": "sess_abc" } }],
    panes: () => [{ pane: "p1" }],
  });
  const list = items({ tab: "pane", target: { pane: "p1", terminal: "t1" } }, null);
  expect(list).toContainEqual(["Flip to Chat", "session.flip", { pane: "p1", session: "sess_abc" }]);
});

// FORK(arrange)
test("astrolabe-menu: Equalize splits only for a pane with another beside it, for its own tab, with its key", async () => {
  const menu = async (tabs: string[], hidden = false) => {
    const { items, shortcut } = await load("astrolabe-menu", ["items", "shortcut"], {
      terminals: () => [{ address: "t1", labels: {} }], panes: () => tabs.map((tab, i) => ({ pane: `p${i + 1}`, tab, hidden: hidden && i > 0 })),
      keys: () => [{ section: "global", keys: "cmd-ctrl-=", action: "tab.arrange:equal" }], window: () => ({ platform: "macos" }),
    });
    const row = items({ tab: "pane", target: { pane: "p1", terminal: "t1" } }).find((i: unknown[]) => i[0] === "Equalize splits");
    return row && [...row, shortcut(row[1], row[2])];
  };
  expect(await menu(["one", "one"])).toEqual(["Equalize splits", "tab.arrange", { how: "equal", id: "one" }, "⌃⌘="]);
  expect(await menu(["one"])).toBeUndefined();
  expect(await menu(["one", "two"])).toBeUndefined();
  // FORK(scenes): the other one is off screen.
  expect(await menu(["one", "one"], true)).toBeUndefined();
});

// FORK(astrolabe): the popup's fixed height fits the tallest menu, measured from what render() draws
// (31 px rows, 9 px rules, 5 px padding), so an added item can't clip the menu silently.
test("astrolabe-menu: overlay.height fits every menu's rendered items", async () => {
  const { height } = JSON.parse(await readFile(new URL("../defaults/mods/astrolabe-menu/mod.json", import.meta.url), "utf8")).overlay;
  // A kept sub-agent in a tab: every pane item shows, Pin included (an agent), and right-clicks go to it.
  const env = {
    terminals: () => [{ address: "t1", labels: { "astrolabe.session": "sess_1", "herdr.right-click": "program" }, parent: "t0", program: { agent: true } }, { address: "t0", labels: {}, name: "lead" }],
    panes: () => [{ pane: "p1", tab: "tab1" }, { pane: "p2", tab: "tab1" }],
    props: () => current, theme: () => ({}), keys: () => [], window: () => ({ platform: "linux" }),
    closeOverlay() {}, openOverlay() {}, run: (...args: unknown[]) => { ran.push(args); },
    svg: element, h_flex: element, v_flex: element,
  };
  const ran: unknown[] = [];
  let current: unknown = null;
  // load() passes a bare `div` stand-in; render needs the element chain.
  const source = inlineTokens((await readFile(new URL("../defaults/mods/astrolabe-menu/main.js", import.meta.url), "utf8")).replace(/\r\n/g, "\n"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1");
  const Menu = new Function("View", "div", ...Object.keys(env), `${source}; return Menu;`)(class {}, element, ...Object.values(env));
  // Rows stack: a node with a height is that tall; else its children, plus its own padding and margins.
  const tall = (n: any): number => {
    if (!n || typeof n !== "object") return 0;
    const own = n.css.h ?? n.children.reduce((sum: number, c: any) => sum + tall(c), 0) + 2 * (n.css.p ?? n.css.py ?? 0);
    return own + 2 * (n.css.my ?? 0);
  };
  const cases = [
    { tab: "pane", target: { pane: "p1", terminal: "t1", text: true } },
    { tab: "pane", target: { pane: "p1", terminal: "t1", dismissable: true } },
    { tab: "tab", target: { id: "tab1" } },
    { tab: "space", target: { id: "w1" } },
    { tab: "global", target: {} },
  ];
  const drawn = cases.map((c) => {
    current = c;
    const menu = new Menu();
    menu.init({}, { focus_handle: () => ({ focus() {} }) });
    const root = menu.render({}).node;
    return { tab: c.tab, items: root.children.length, px: tall(root) };
  });
  // A terminal's menu: Copy, Paste, Select all, Find | two splits, Equalize, Zoom, Flip to Chat | Rename, Move to,
  // Pin, right-clicks, Send back | Close.
  expect(drawn[0].items).toBe(15);
  expect(drawn[0].px).toBe(15 * 31 + 3 * 9 + 8);
  // A sidebar row's has Dismiss, and no Copy or Paste. astrolabe-agents opens it at 409.
  expect(drawn[1].px).toBe(12 * 31 + 3 * 9 + 8);
  // Keys pass over Copy, which is off with nothing selected, and a click on it runs nothing.
  current = cases[0];
  const keyed = new Menu();
  keyed.init({}, { focus_handle: () => ({ focus() {} }) });
  const press = (key: string) => keyed.render({}).node.handlers.on_key_down({ key }, { notify() {} });
  expect(keyed.at).toBe(1);
  press("up");
  expect(keyed.at).toBe(14);
  press("down");
  expect(keyed.at).toBe(1);
  keyed.choose(0, {});
  expect(ran).toEqual([]);
  press("enter");
  expect(ran).toEqual([["terminal.paste", { terminal: "t1" }]]);
  // It is the tallest; the global menu has eight items and two rules.
  expect(Math.max(...drawn.map((d) => d.px))).toBe(drawn[0].px);
  expect(drawn[4].px).toBe(8 * 31 + 2 * 9 + 8);
  // The popup draws a 1 px border (`border_1()` in src/window.rs render_overlays), so
  // its content gets height - 2.
  for (const d of drawn) expect({ tab: d.tab, fits: d.px <= height - 2 }).toEqual({ tab: d.tab, fits: true });
});

// FORK(astrolabe): the clone leaves out upstream's checkout entries (CAM-2383).
test("astrolabe-menu: a space's menu has no worktree entry", async () => {
  const input = { tab: "space", target: { id: "w1" } };
  const labels = async (mod: string) => (await load(mod, ["items"])).items(input, "linked").map((i: unknown[]) => i[0]);
  const clone = await labels("astrolabe-menu");
  expect(clone).toContain("Rename");
  expect(clone).toContain("Close");
  expect(clone.filter((label: string) => /worktree/i.test(label))).toEqual([]);
  // Upstream's menu keeps them, so the same input does reach the entries.
  const upstream = await labels("menu");
  expect(upstream).toContain("New worktree");
  expect(upstream).toContain("Remove worktree");
});

// FORK(astrolabe): a tripwire, not the control. The relay is what refuses a mod's approve or deny:
// it accepts only the Herdr binary as the caller (peer_auth.rs) and an Approve only with the shown
// text. This catches the plain spellings in the shipped mods, so a new approve path is a red test
// before it is a relay refusal. It can't see user mods or a spelling built at runtime.
test("no shipped mod execs astrolabe-ctl to approve or deny, or talks to operator.sock", async () => {
  const { readdir } = await import("node:fs/promises");
  const root = new URL("../defaults/mods/", import.meta.url);
  const files = (await readdir(root, { recursive: true })).filter((f) => String(f).endsWith(".js"));
  expect(files.length).toBeGreaterThan(30);
  const bad: string[] = [];
  for (const f of files) {
    // Folio's Connect page tells the person this, beside the command it runs.
    const source = (await readFile(new URL(String(f), root), "utf8")).replace("It can’t run commands or approve anything through it.", "");
    if (source.includes("operator.sock")) bad.push(`${f}: names operator.sock`);
    if (/exec\w*\(\s*["'`]astrolabe-ctl["'`][\s\S]{0,200}?["'`](approve|deny)["'`]/.test(source)) bad.push(`${f}: execs astrolabe-ctl approve/deny`);
    if (/astrolabe-ctl/.test(source) && /\b(approve|deny)\b/.test(source)) bad.push(`${f}: names astrolabe-ctl and the word approve/deny`);
  }
  expect(bad).toEqual([]);
});

// FORK(astrolabe-net): the pane header's network pill (CAM-2607, CAM-2397).
async function loadSheetPaneFork(shown: unknown, host: { terminals?: () => unknown[]; spaces?: () => unknown[]; browsers?: () => unknown[]; run?: (...a: unknown[]) => unknown; zoom?: () => number } = {}) {
  const source = inlineTokens(await readFile(new URL("../defaults/mods/sheet-pane/fork.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  // A stand-in element that records each call, so the test reads what the pill would draw.
  const el = (): any => {
    const calls: unknown[][] = [];
    const proxy: any = new Proxy({}, {
      get: (_t, k) => k === "calls" ? calls : (...a: unknown[]) => {
        if (k === "when") { if (a[0]) (a[1] as (e: any) => any)(proxy); return proxy; }
        calls.push([k, ...a]); return proxy;
      },
    });
    return proxy;
  };
  return new Function("div", "svg", "h_flex", "props", "run", "openOverlay", "layout", "terminals", "spaces", "browsers", "BrowserBar", "shared", "settings", "panes",
    `${source}; return { endRoom, netLabel, showsNet, netPill, stillMarks, workingMark, sessionName, hoverButtons, takeOver, lookDraws, headMark, headSteps, headSized, flipButton };`)(el, el, el, () => null, host.run ?? (() => {}), () => {}, () => shown,
    host.terminals ?? (() => []), host.spaces ?? (() => []), host.browsers ?? (() => []), class {}, host.shared ?? (() => null), () => ({ zoom: host.zoom?.() ?? 1 }), host.panes ?? (() => []));
}

test("sheet-pane: an agent pane on the astrolabe layout gets a network pill once its posture is known", async () => {
  const astro = { terminal_menu: "astrolabe-menu" };
  const { netLabel, showsNet, netPill } = await loadSheetPaneFork(astro);
  expect(netLabel("off")).toEqual({ label: "Net: Off", tone: "muted" });
  expect(netLabel("pkg_mgrs")).toEqual({ label: "Net: Pkg Mgrs", tone: "accent" });
  expect(netLabel("allowlist", 4)).toEqual({ label: "Net: Allowlist (4)", tone: "accent" });
  expect(netLabel("all")).toEqual({ label: "Net: All", tone: "blocked" });
  for (const v of [undefined, null, "unknown", "anything"]) expect(netLabel(v)).toBeNull();

  const agent = { pane: "p1", terminal: "t1", program: { agent: true, shell: false } };
  expect(showsNet(agent, astro)).toBe(true);
  expect(showsNet({ ...agent, program: { agent: false, shell: true } }, astro)).toBe(false); // a shell
  expect(showsNet({ ...agent, terminal: null }, astro)).toBe(false); // a browser or mod pane
  expect(showsNet(agent, { terminal_menu: "menu" })).toBe(false); // another layout
  expect(showsNet(agent, null)).toBe(false);

  const t = { blocked: "#b", accent: "#a", muted: "#m", dim: "#d", border: "#line", surface: "#s" };
  for (const v of [undefined, null, "unknown", "anything"]) expect(netPill(t, agent, v)).toEqual([]);
  const [pill] = netPill(t, agent, "all");
  const calls = pill.calls.map((c: unknown[]) => c.map((a) => (typeof a === "string" || typeof a === "number" ? String(a) : "<el>")).join(" "));
  // The whole pill, in order: 20 px tall, 7 px sides, 4 px corners, an 11 px globe then the words.
  expect(calls).toEqual([
    "id ph-net-p1", "flex_none", "h 20", "px 7", "gap 5", "items_center", "rounded 4",
    "bg #s", "text_size 11", "font_medium", "text_color #b",
    "child <el>", "child Net: All",
  ]);
  expect(netPill(t, { ...agent, program: { agent: false } }, "all")).toEqual([]);
  const other = await loadSheetPaneFork({ terminal_menu: "menu" });
  expect(other.netPill(t, agent, "all")).toEqual([]);
  // The pill sits after the folder and before the status marks (Needs you, spinner, done dot).
  const main = await readFile(new URL("../defaults/mods/sheet-pane/main.js", import.meta.url), "utf8");
  const at = (needle: string) => { const i = main.indexOf(needle); expect(i).toBeGreaterThan(-1); return i; };
  expect(at("folder(p.cwd)))")).toBeLessThan(at(".children(netPill(t, p))"));
  expect(at(".children(netPill(t, p))")).toBeLessThan(at('st === "working"'));
});

test("needs-you deduplicates relay approvals, forms, and blocked herdr agents and builds operator.sock ctl args", async () => {
  const { parseStateSnapshot, dedupeNeedsYou, badgeTextForCount, buildCtlArgs } = await load("astrolabe-needs-you", [
    "parseStateSnapshot",
    "dedupeNeedsYou",
    "badgeTextForCount",
    "buildCtlArgs",
  ]);

  expect(parseStateSnapshot("{bad")).toBeNull();
  const snap = parseStateSnapshot(
    JSON.stringify({
      version: 1,
      relayPid: 42,
      port: 48110,
      pendingCount: 2,
      needsYou: [
        { id: "apr_1", sessionId: "ses_1", spaceId: "sp_1", kind: "egress", title: "Allow api.example.com", options: [{ id: "allow", label: "Allow" }] },
        { id: "apr_1", sessionId: "ses_1", spaceId: "sp_1", kind: "egress", title: "Duplicate ignored", options: [] },
      ],
      // The relay's StateSnapshot field names (astrolabe-protocol): `forms`, `version`.
      forms: [{ id: "frm_1", sessionId: "ses_2", spaceId: "sp_1", title: "Confirm deploy", inputKind: "text" }],
    }),
  );
  expect(snap.relayPid).toBe(42);
  expect(snap.version).toBe(1);
  expect(snap.forms.map((f: any) => f.id)).toEqual(["frm_1"]);

  const items = dedupeNeedsYou(snap.needsYou, snap.forms, [
    // Already represented by relay approval on ses_1 -> must not double-count.
    { status: "blocked", sessionId: "ses_1", title: "Pi", reason: "waiting" },
    // Independent blocked terminal agent -> included.
    { status: "blocked", sessionId: "ses_raw", title: "Claude", reason: "Needs bash approval", tab: "t9" },
    // Non-blocked agent -> ignored.
    { status: "working", sessionId: "ses_ok", title: "Working" },
  ]);
  expect(items.map((i: any) => i.id)).toEqual(["apr_1", "frm_1", "agent:ses_raw"]);
  // A form's card says what kind of input it wants (the relay sends inputKind, no prompt).
  expect(items[1].detail).toBe("text");
  expect(badgeTextForCount(0)).toBeNull();
  expect(badgeTextForCount(3)).toBe("3");
  expect(badgeTextForCount(120)).toBe("99+");

  expect(buildCtlArgs("pane-url", "ses_2")).toEqual(["pane-url", "session", "ses_2"]);
});

test("needs-you draws a relay approval only as the native approvalCard, named by id", async () => {
  // A chain stub: every builder call is recorded and returns the same recorder.
  const calls: [string, unknown[]][] = [];
  const chain: any = new Proxy(() => chain, { get: (_t, name) => (...args: unknown[]) => (calls.push([String(name), args]), chain) });
  const cards: unknown[][] = [];
  const env = {
    // A later parameter of the same name wins, so this replaces load()'s plain div stub.
    div: () => chain,
    approvalCard: (...args: unknown[]) => (cards.push(args), { card: args[0] }),
  };
  const { NeedsYou, dedupeNeedsYou } = await load("astrolabe-needs-you", ["NeedsYou", "dedupeNeedsYou"], env);
  const [item] = dedupeNeedsYou([{ id: "apr_1", sessionId: "s", kind: "tool", title: "Bash", detail: "rm -rf build", options: [{ id: "allow", label: "Allow" }] }], [], []);
  expect(new NeedsYou().renderCard(item, {})).toBe(chain);
  // The id, and only the id, goes to the card; nothing else of the item reaches it.
  expect(cards).toEqual([["apr_1"]]);
  expect(calls.filter(([name]) => name === "child").map(([, args]) => args)).toEqual([[{ card: "apr_1" }]]);
  // No JS path approves: the mod names no approval API and builds nothing the relay checks.
  const source = await readFile(new URL("../defaults/mods/astrolabe-needs-you/main.js", import.meta.url), "utf8");
  for (const word of ["astrolabeResolve", "shown", "option_label", "\"approve\"", "\"deny\""]) {
    expect(source.includes(word)).toBe(false);
  }
});

// FORK(astrolabe): the agents list's needs-you pane draws approvals too (CAM-2029): only as native cards.
test("agents: the needs-you pane draws a relay approval only as the native approvalCard, named by id", async () => {
  const read = (p: string) => readFile(new URL("../defaults/mods/" + p, import.meta.url), "utf8");
  const source = await read("../shared/agents-fork.js");
  for (const word of ["astrolabeResolve", "option_label", "\"approve\"", "\"deny\""]) {
    expect(source.includes(word)).toBe(false);
  }
  const calls: [string, unknown[]][] = [];
  const chain: any = new Proxy(() => chain, { get: (_t, name) => (...args: unknown[]) => (calls.push([String(name), args]), chain) });
  const cards: unknown[][] = [];
  const src = source.replace(/^import [^;]*;\n/gm, "").replace(/^export /gm, "");
  const shared = (k: string) => (k === "astrolabe.state" ? { needsYou: [{ id: "apr_1", title: "Bash", detail: "rm -rf build" }, { title: "no id" }] } : undefined);
  const env = { div: () => chain, approvalCard: (...args: unknown[]) => (cards.push(args), { card: args[0] }), props: () => ({ view: "needs-you" }), shared, run: () => null };
  const f = new Function(...Object.keys(env), src + "; return { needsPane, approvalGroup, approvalRow };")(...Object.values(env));
  expect(f.needsPane()).toBe(true);
  const g = f.approvalGroup();
  expect(g.members.map((m: { id: string }) => m.id)).toEqual(["apr_1"]);
  f.approvalRow(g.members[0]);
  expect(cards).toEqual([["apr_1"]]);
});

test("needs-you Jump to terminal uses valid pane.focus / tab.select commands (never unknown tab.focus)", async () => {
  const { dedupeNeedsYou, buildFocusCommand } = await load("astrolabe-needs-you", ["dedupeNeedsYou", "buildFocusCommand"]);
  const items = dedupeNeedsYou([], [], [
    { status: "blocked", address: "t1", pane: "p1", tab: "c1", space: "s2", title: "Claude", reason: "question" },
    { status: "blocked", address: "t2", tab: "c2", space: "s2", title: "Codex", reason: "permission" },
    { status: "blocked", tab: "c3", space: "s2", title: "Pi", reason: "auth" },
    { status: "blocked", title: "Orphan", reason: "error" },
  ]);

  expect(buildFocusCommand(items[0])).toEqual({ command: "pane.focus", args: { pane: "p1" } });
  expect(buildFocusCommand(items[1])).toEqual({ command: "pane.focus", args: { terminal: "t2" } });
  expect(buildFocusCommand(items[2])).toEqual({ command: "tab.select", args: { id: "c3" } });
  expect(buildFocusCommand(items[3])).toBeNull();

  const source = await readFile(new URL("../defaults/mods/astrolabe-needs-you/main.js", import.meta.url), "utf8");
  expect(source).not.toContain("tab.focus");
});

test("astrolabe-channel enforces Coordinator read-only policy and records no worktree state", async () => {
  const { defaultChannel, compileCoordinatorPolicy, createThreadRecord } = await load(
    "astrolabe-channel",
    ["defaultChannel", "compileCoordinatorPolicy", "createThreadRecord"],
  );

  const ch = defaultChannel("sp_1", "Astrolabe", "/Users/cameron/Projects/astrolabe");
  // Even if channel JSON is tampered to enable writes, compiled Coordinator policy remains strictly read-only.
  ch.coordinator.readOnly = false;
  ch.coordinator.sandboxMode = "workspace-write";
  ch.coordinator.disabledTools = [];

  const compiled = compileCoordinatorPolicy(ch);
  expect(compiled.readOnly).toBe(true);
  expect(compiled.sandboxMode).toBe("read-only");
  expect(compiled.disabledTools).toEqual(["write", "edit", "bash", "bg_run"]);

  const childThread = createThreadRecord({ threadId: "th_1", harness: "pi", worktreePath: "/wt/1", threadChild: true });
  expect(childThread.threadChild).toBe(true);
  expect(childThread.approvalTtlMs).toBe(15 * 60 * 1000);

  // The app tracks no worktree (CAM-2383): neither record keeps one, even when handed a path.
  expect(ch).not.toHaveProperty("ownedTreePaths");
  expect(ch).not.toHaveProperty("keptDirtyWorktrees");
  expect(childThread).not.toHaveProperty("worktreePath");
});

// FORK(astrolabe): no Astrolabe mod makes, tracks, removes or prompts about a worktree (CAM-2383).
test("no Astrolabe mod has worktree code", async () => {
  const { readdir } = await import("node:fs/promises");
  const root = new URL("../defaults/mods/", import.meta.url);
  const files = (await readdir(root, { recursive: true })).map(String).filter((f) => f.startsWith("astrolabe-") && f.endsWith(".js"));
  expect(files.length).toBeGreaterThan(4);
  const code = async (f: string) => (await readFile(new URL(f, root), "utf8")).replace(/^\s*\/\/.*$/gm, "");
  const worktree = /worktree|ownedTree|keptDirty/i;
  // Control: the same read and pattern find upstream's worktree mod.
  expect(await code("worktree/main.js")).toMatch(worktree);
  const bad: string[] = [];
  // A worktree is also a part someone can draw on a Studio board, and in the names of three Cadence guards (astrolabe-range): a name, not code.
  for (const f of files) if (worktree.test((await code(f)).replace("worktree:Worktree,", "").replace(/(?:enforce|warn-subagent)-worktree|warn-worktree-location/g, ""))) bad.push(f);
  expect(bad).toEqual([]);
});

test("astrolabe-channel WebKit URL safety gate blocks unsafe schemes/hosts, flags punycode, and enforces profile: agent", async () => {
  const { inspectAgentUrl, openAgentUrl } = await load("astrolabe-channel", ["inspectAgentUrl", "openAgentUrl"]);

  // Disallowed schemes.
  for (const bad of ["file:///etc/passwd", "javascript:alert(1)", "data:text/html,hi", "ssh://example.com"]) {
    const res = inspectAgentUrl(bad, { toolName: "open_url", serverName: "mcp-web" });
    expect(res.allowed).toBe(false);
    expect(res.reason).toBe("disallowed_scheme");
  }

  // Loopback, RFC1918, link-local, and CGNAT targets.
  for (const ssrf of [
    "http://127.0.0.1:48110/session/1",
    "http://localhost:3000/",
    "http://[::1]:8080/",
    "https://100.64.0.5/admin",
    "http://169.254.169.254/latest/meta-data/",
    "http://192.168.1.1/",
    "http://10.0.0.1/",
  ]) {
    const res = inspectAgentUrl(ssrf, { toolName: "open_url", serverName: "mcp-web" });
    expect(res.allowed).toBe(false);
    expect(res.reason).toBe("blocked_host");
  }

  // Punycode / IDN homograph requires confirmation and includes attribution.
  const opened: any[] = [];
  const notices: any[] = [];
  const puny = openAgentUrl(
    "https://xn--pple-43d.com/login",
    { toolName: "browser_open", serverName: "github-mcp" },
    { open: (p: any) => opened.push(p), notify: (n: any) => notices.push(n) },
  );
  expect(puny.opened).toBe(false);
  expect(puny.verdict.requiresConfirmation).toBe(true);
  expect(puny.verdict.punycodeWarning).toContain("browser_open/github-mcp");
  expect(opened.length).toBe(0);

  // Safe external URL opens strictly in profile: "agent".
  const safe = openAgentUrl(
    "https://docs.rs/tokio/latest/tokio/",
    { toolName: "browser_open", serverName: "docs-mcp" },
    { open: (p: any) => opened.push(p), notify: (n: any) => notices.push(n) },
  );
  expect(safe.opened).toBe(true);
  expect(opened).toEqual([{ url: "https://docs.rs/tokio/latest/tokio/", profile: "agent" }]);
});

test("move-pane ranks the same repo, then a parent folder, then a sibling repo", async () => {
  const { scoreFolder } = await load("move-pane", ["scoreFolder"]);
  const src = { home: "/Users/me", real: "/Users/me/code/app-wt/feat", key: "/Users/me/code/app" };
  // A worktree shares its main repo's key.
  expect(scoreFolder({ home: "/Users/me", real: "/Users/me/code/app", key: "/Users/me/code/app" }, src)[0]).toBe(3);
  expect(scoreFolder({ home: "/Users/me", real: "/Users/me/code/app-wt", key: null }, src)[0]).toBe(2);
  expect(scoreFolder({ home: "/Users/me", real: "/Users/me/code/api", key: "/Users/me/code/api" }, src)[0]).toBe(1);
  // Home and / never count as a parent; an unanswered folder scores nothing.
  expect(scoreFolder({ home: "/Users/me", real: "/Users/me", key: null }, src)[0]).toBe(0);
  expect(scoreFolder({ home: "/Users/me", real: "/", key: null }, src)[0]).toBe(0);
  expect(scoreFolder(null, src)[0]).toBe(0);
  // Two folders right under home aren't siblings worth suggesting.
  const loose = { home: "/Users/me", real: "/Users/me/notes", key: null };
  expect(scoreFolder({ home: "/Users/me", real: "/Users/me/music", key: null }, loose)[0]).toBe(0);
  // A deeper parent beats a shallower one.
  const deep = scoreFolder({ home: "/Users/me", real: "/Users/me/code/app-wt", key: null }, src);
  const shallow = scoreFolder({ home: "/Users/me", real: "/Users/me/code", key: null }, src);
  expect(deep[1]).toBeGreaterThan(shallow[1]);
});

// A stand-in app for move-pane: park drops the pane, select moves focus, keep adds a
// pane (place "tab": a new tab in the focused space) and, like core, refuses a space
// on another machine. space.new opens a focused space with a shell tab. Every step
// lands at once; `keep` stands in for a different outcome of terminal.keep.
// `late`: the first keep stays pending (where focus was when it was sent) instead of
// landing. Like core, a keep sent while one is pending is refused, and the pending
// one then lands at the next sleep. `pend` makes any landing pending the same way.
function moveWorld({ selectTab = true, park = true, late = false, keep = null as null | ((a: any, st: any) => void) } = {}) {
  const st = {
    spaces: [
      { id: "s1", name: "app", machine: null, folder: "/a", tabs: [{ id: "tb1", name: "one", panes: 2 }, { id: "tb2", name: "two", panes: 1 }] },
      { id: "s2", name: "api", machine: null, folder: "/b", tabs: [{ id: "tb3", name: "three", panes: 1 }, { id: "tb5", name: "five", panes: 0 }] },
    ],
    panes: [{ pane: "p1", tab: "tb1", terminal: "t1" }, { pane: "p2", tab: "tb1", terminal: "t2" }, { pane: "p3", tab: "tb2", terminal: "t3" }, { pane: "p4", tab: "tb3", terminal: "t4" }],
    focus: { space: "s1", tab: "tb1", pane: "p1" },
  };
  const calls: string[] = [];
  const notes: any[] = [];
  let n = 0;
  let target = "p1";
  let pending: null | (() => void) = null;
  let landing = false;
  const run = (name: string, a: any) => {
    calls.push(name);
    if (name === "terminal.park" && park) st.panes = st.panes.filter((p) => p.terminal !== a.terminal);
    if (name === "space.select") st.focus = { ...st.focus, space: a.id, tab: st.spaces.find((s) => s.id === a.id)!.tabs[0].id };
    if (name === "tab.select" && selectTab) st.focus = { ...st.focus, tab: a.id };
    if (name === "space.new") {
      const id = `sn${++n}`;
      st.spaces.push({ id, name: "new", machine: a.machine ?? null, folder: a.folder, tabs: [{ id: `sh${n}`, name: "shell", panes: 1 }] });
      st.panes.push({ pane: `shp${n}`, tab: `sh${n}`, terminal: `shell${n}` });
      st.focus = { space: id, tab: `sh${n}`, pane: `shp${n}` };
    }
    if (name === "space.close") st.spaces = st.spaces.filter((s) => s.id !== a.id);
    if (name === "tab.close") {
      for (const s of st.spaces) s.tabs = s.tabs.filter((t) => t.id !== a.id);
      st.panes = st.panes.filter((p) => p.tab !== a.id);
    }
    if (name !== "terminal.keep") return;
    if (pending) { landing = true; return; } // refused: a change is in progress
    const focus = { ...st.focus };
    const land = keep ? () => keep(a, st) : () => {
      const machine = a.terminal.includes("/") ? a.terminal.split("/")[0] : null;
      if ((st.spaces.find((s) => s.id === focus.space)!.machine ?? null) !== machine) return; // refused
      let tab = focus.tab;
      if (a.place === "tab") {
        tab = `kt${++n}`;
        st.spaces.find((s) => s.id === focus.space)!.tabs.push({ id: tab, name: "kept", panes: 1 });
      }
      st.panes.push({ pane: `kp${n}`, tab, terminal: a.terminal });
    };
    if (late) { late = false; pending = land; } else land();
  };
  const env = {
    run, notify: (x: any) => notes.push(x), props: () => ({ target: { pane: target } }), closeOverlay: () => {},
    panes: () => st.panes, spaces: () => st.spaces, focused: () => st.focus,
  };
  const cx = { sleep: async () => { if (landing && pending) { const f = pending; pending = null; landing = false; f(); } } };
  return { st, calls, notes, env, cx, aim: (p: string) => { target = p; }, pend: (f: () => void) => { pending = f; } };
}

async function mover(w: ReturnType<typeof moveWorld>) {
  const { MovePane, source } = await load("move-pane", ["MovePane", "source"], w.env);
  const m = new MovePane();
  Object.assign(m, { src: source(), filter: "", ranks: null, sorted: false });
  return m;
}

test("move-pane: New tab and New space lead, tabs group by space with this space first, suggestions on top", async () => {
  const w = moveWorld();
  // This pane's space (app) listed second: its tab still comes first.
  w.st.spaces.reverse();
  const m = await mover(w);
  expect(m.actions().map((a: any) => [a.kind, a.off])).toEqual([["new-tab", null], ["new-space", null]]);
  expect(m.rows().map((r: any) => r.kind === "tab" ? r.tab : r.kind)).toEqual(["new-tab", "new-space", "tb2", "tb3", "tb5"]);
  // Selection starts on the first tab, not on an action.
  expect(m.first()).toBe(2);
  // Ranked: a suggestion leads the tabs and leaves its space's group; the actions stay first.
  Object.assign(m, { ranks: new Map([["tb3", [3, 2]]]), sorted: true });
  expect(m.rows().map((r: any) => r.tab ?? r.kind)).toEqual(["new-tab", "new-space", "tb3", "tb2", "tb5"]);
  expect(m.tabs()[0]).toMatchObject({ tab: "tb3", suggested: true, spaceName: "api" });
  // The filter narrows tabs only; with no match nothing is selected, so Enter moves nothing.
  m.filter = "thr";
  expect(m.rows().map((r: any) => r.tab ?? r.kind)).toEqual(["new-tab", "new-space", "tb3"]);
  m.filter = "zzz";
  expect(m.rows().map((r: any) => r.kind)).toEqual(["new-tab", "new-space"]);
  expect(m.first()).toBe(-1);
  // A tab's mark is the host's most urgent status for it.
  m.filter = "";
  (w.st.spaces[1].tabs[1] as any).status = "blocked";
  expect(m.tabs().find((r: any) => r.tab === "tb2").status).toBe("blocked");
});

test("move-pane: the dialog starts on the first tab, and a filter with no match makes Enter do nothing", async () => {
  const w = moveWorld();
  const on: Record<string, (e: any, cx: any) => void> = {};
  let typed = "";
  const InputState = { new: () => ({ on: (n: string, f: any) => { on[n] = f; }, focus: () => {}, value: () => typed }) };
  const { MovePane } = await load("move-pane", ["MovePane"], { ...w.env, InputState, checking: () => true });
  const m = new MovePane();
  m.init({}, { focus_handle: () => ({}) });
  const went: any[] = [];
  m.go = (r: any) => went.push(r);
  const cx = { notify: () => {} };
  expect(m.at).toBe(2); // tb2, after New tab and New space
  on.submit({}, cx);
  expect(went.map((r) => r.tab)).toEqual(["tb2"]);
  typed = "zzz";
  on.change({}, cx);
  expect(m.at).toBe(-1);
  on.submit({}, cx);
  expect(went).toHaveLength(1);
  typed = "thr";
  on.change({}, cx);
  on.submit({}, cx);
  expect(went.map((r) => r.tab)).toEqual(["tb2", "tb3"]);
  // A tab opens above the selection between the last draw and Enter: Enter still takes it.
  typed = "";
  on.change({}, cx);
  w.st.spaces[0].tabs.unshift({ id: "tb0", name: "zero", panes: 1 });
  on.submit({}, cx);
  expect(went.at(-1).tab).toBe("tb2");
  // The selected tab closes before Enter: the first tab, never New space.
  w.st.spaces[0].tabs = w.st.spaces[0].tabs.filter((x: any) => x.id !== "tb2");
  on.submit({}, cx);
  expect(went.at(-1).kind).toBe("tab");
  expect(went.at(-1).tab).toBe("tb0");
});

test("move-pane: the selection follows its row as tabs come and go, and never falls onto an action", async () => {
  const w = moveWorld();
  const m = await mover(w);
  m.pick(m.first());
  m.settle(m.rows(), m.tabs().length, m.live());
  expect(m.rows()[m.at].tab).toBe("tb2");
  // A tab opens above it: still tb2.
  w.st.spaces[0].tabs.splice(1, 0, { id: "tb9", name: "nine", panes: 1 });
  m.settle(m.rows(), m.tabs().length, m.live());
  expect(m.rows()[m.at].tab).toBe("tb2");
  // Filtered to tb3 alone, then tb3 closes: nothing is selected, not New space.
  m.filter = "thr";
  m.pick(m.first());
  m.settle(m.rows(), m.tabs().length, m.live());
  expect(m.rows()[m.at].tab).toBe("tb3");
  w.st.spaces[1].tabs = w.st.spaces[1].tabs.filter((x: any) => x.id !== "tb3");
  m.settle(m.rows(), m.tabs().length, m.live());
  expect(m.at).toBe(-1);
  // The selected tab closes while others remain: the first tab, not an action.
  m.filter = "";
  m.pick(m.first());
  m.settle(m.rows(), m.tabs().length, m.live());
  const gone = m.rows()[m.at].tab;
  for (const sp of w.st.spaces) sp.tabs = sp.tabs.filter((x: any) => x.id !== gone);
  m.settle(m.rows(), m.tabs().length, m.live());
  expect(m.at).toBe(2);
  expect(m.rows()[m.at].kind).toBe("tab");
  // An action reached on purpose stays selected.
  m.filter = "";
  m.pick(0);
  m.settle(m.rows(), m.tabs().length, m.live());
  expect(m.rows()[m.at].kind).toBe("new-tab");
});

test("move-pane: New space names the folder under the real home as ~, and any other folder in full", async () => {
  const local = moveWorld();
  local.st.spaces[0].folder = "/Users/me/src/app";
  const { MovePane, source } = await load("move-pane", ["MovePane", "source"], { ...local.env, home: () => "/Users/me" });
  const m = new MovePane();
  Object.assign(m, { src: source(), filter: "", ranks: null, sorted: false });
  expect(m.actions()[1].where).toBe("in ~/src/app");
  // Another machine's folder is never read against this computer's home.
  local.st.spaces[0].machine = "vps";
  m.src = source();
  expect(m.actions()[1].where).toBe("in /Users/me/src/app");
  local.st.spaces[0].machine = null;
  // No home() (it throws): the folder shows in full.
  const bare = await load("move-pane", ["MovePane", "source"], { ...local.env, home: () => { throw new Error("no home"); } });
  const b = new bare.MovePane();
  Object.assign(b, { src: bare.source(), filter: "", ranks: null, sorted: false });
  expect(b.actions()[1].where).toBe("in /Users/me/src/app");
  const { tilde } = await load("move-pane", ["tilde"]);
  expect(tilde("/Users/me/src/app", "/Users/me")).toBe("~/src/app");
  expect(tilde("/Users/me", "/Users/me/")).toBe("~");
  expect(tilde("/Users/Shared/app", "/Users/me")).toBe("/Users/Shared/app");
  expect(tilde("/Users/meta/app", "/Users/me")).toBe("/Users/meta/app");
  expect(tilde("/home/me/app", null)).toBe("/home/me/app");
});

test("move-pane: a pane alone in its tab shows New tab dim with why, and Enter never reaches it", async () => {
  const w = moveWorld();
  w.aim("p3"); // tb2 holds one pane; app has two tabs
  const m = await mover(w);
  expect(m.actions().map((a: any) => [a.kind, a.off])).toEqual([["new-tab", "already alone in its tab"], ["new-space", null]]);
  expect(m.rows()[0].kind).toBe("new-space");
  expect(m.first()).toBe(1);
  // Alone in its space too: both actions dim, only tabs to pick.
  w.st.spaces[0].tabs = [{ id: "tb2", name: "two", panes: 1 }];
  const solo = await mover(w);
  expect(solo.actions().every((a: any) => a.off)).toBe(true);
  expect(solo.rows().every((r: any) => r.kind === "tab")).toBe(true);
});

test("move-pane parks the pane, reaches the tab, and keeps it there", async () => {
  const w = moveWorld();
  const m = await mover(w);
  await m.move(w.cx, m.rows().find((r: any) => r.tab === "tb2"), "right");
  expect(w.st.panes.find((p) => p.terminal === "t1")?.tab).toBe("tb2");
  expect(w.calls).toEqual(["terminal.park", "space.select", "tab.select", "terminal.keep", "pane.focus"]);
  expect(w.notes).toEqual([]);
  expect(m.parked).toBe(false);
});

test("move-pane puts the terminal back in its own space when the tab can't be reached", async () => {
  const w = moveWorld({ selectTab: false });
  const m = await mover(w);
  await m.move(w.cx, m.rows().find((r: any) => r.tab === "tb5"), "right");
  const back = w.st.panes.find((p) => p.terminal === "t1");
  expect(w.st.spaces.find((s) => s.tabs.some((t) => t.id === back?.tab))?.id).toBe("s1");
  expect(w.notes.map((x) => x.body)).toEqual(["couldn't reach api / five. Put t1 back as a tab in app."]);
  expect(m.parked).toBe(false);
});

test("park-pane leaves a terminal on another machine alone", async () => {
  const calls: string[] = [];
  const notes: any[] = [];
  const { act } = await load("park-pane", ["act"], {
    run: (n: string) => calls.push(n), notify: (x: any) => notes.push(x),
    focused: () => ({ pane: "p1" }), panes: () => [{ pane: "p1", tab: "tb1", terminal: "vps/t1" }],
    spaces: () => [{ id: "s1", machine: "vps", tabs: [{ id: "tb1" }] }],
  });
  act();
  expect(calls).toEqual([]);
  expect(notes[0].level).toBe("warning");
});

test("move-pane moves nothing when the park never lands, and close() keeps a parked terminal", async () => {
  const w = moveWorld({ park: false });
  const m = await mover(w);
  await m.move(w.cx, m.rows().find((r: any) => r.tab === "tb2"), "right");
  expect(w.calls).toEqual(["terminal.park"]);
  expect(w.notes.map((x) => x.body)).toEqual(["t1 didn't leave its pane; nothing moved."]);
  expect(m.parked).toBe(false);

  // Esc mid-move, after the park landed: close() gives the terminal a pane again.
  const v = moveWorld();
  const c = await mover(v);
  v.env.run("terminal.park", { terminal: "t1" });
  c.parked = true;
  await c.close(v.cx);
  expect(v.st.panes.some((p) => p.terminal === "t1")).toBe(true);
});

test("move-pane's new-tab and new-space keep it there; new-space closes its shell tab", async () => {
  const w = moveWorld();
  const m = await mover(w);
  await m.move(w.cx, m.rows().find((r: any) => r.kind === "new-tab"), "right");
  const tab = w.st.panes.find((p) => p.terminal === "t1")!.tab;
  expect(w.st.spaces[0].tabs.map((t) => t.id)).toContain(tab);
  expect(tab).not.toBe("tb1");
  expect(w.calls).toEqual(["terminal.park", "space.select", "terminal.keep", "pane.focus"]);
  expect(w.notes).toEqual([]);

  const v = moveWorld();
  const s = await mover(v);
  await s.move(v.cx, s.rows().find((r: any) => r.kind === "new-space"), "right");
  const made = v.st.spaces.find((x) => x.id.startsWith("sn"))!;
  expect(made.tabs.map((t) => t.id)).toEqual([v.st.panes.find((p) => p.terminal === "t1")!.tab]);
  expect(v.st.panes.some((p) => p.terminal.startsWith("shell"))).toBe(false);
  expect(v.calls).toEqual(["terminal.park", "space.new", "terminal.keep", "tab.close", "pane.focus"]);
  expect(v.notes).toEqual([]);
});

test("move-pane's rollback says where the terminal is when the move's own keep landed after all", async () => {
  // The move's keep into api / three is slow; rollback's keep (from app) is refused
  // as a change is in progress, and then the first keep lands.
  const w = moveWorld({ late: true });
  const m = await mover(w);
  await m.move(w.cx, m.rows().find((r: any) => r.tab === "tb3"), "right");
  expect(w.calls.filter((c) => c === "terminal.keep").length).toBe(2);
  expect(w.st.panes.find((p) => p.terminal === "t1")?.tab).toBe("tb3");
  expect(w.notes.map((x) => x.body)).toEqual(["t1 didn't get a pane at api / three, but t1 landed in api / three after all."]);
  expect(m.parked).toBe(false);
  expect(m.keeping).toBe(false);
});

test("move-pane's close() shows the terminal's own machine before keeping a remote one", async () => {
  const w = moveWorld();
  w.st.spaces.push({ id: "vps/s9", name: "far", machine: "vps", folder: "/r", tabs: [{ id: "vps/tb9", name: "nine", panes: 1 }] });
  w.st.panes.push({ pane: "vps/p9", tab: "vps/tb9", terminal: "vps/t9" });
  w.aim("vps/p9");
  const m = await mover(w);
  w.env.run("terminal.park", { terminal: "vps/t9" });
  m.parked = true; // focus is still on a local space
  await m.close(w.cx);
  const back = w.st.panes.find((p) => p.terminal === "vps/t9");
  expect(w.st.spaces.find((s) => s.tabs.some((t) => t.id === back?.tab))?.id).toBe("vps/s9");
  expect(w.calls.slice(-2)).toEqual(["space.select", "terminal.keep"]);
});

test("the tray brings a parked terminal back in a space on this computer", async () => {
  const calls: [string, any][] = [], notes: any[] = [];
  let all: any[] = [{ id: "s1", machine: null }, { id: "vps/s2", machine: "vps" }], focus = "vps/s2", closed = 0;
  const source = inlineTokens(await readFile(new URL("../defaults/mods/astrolabe-asks/tray.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  const Tray = new Function("run", "notify", "focused", "spaces", `${source}; return Tray;`)(
    (n: string, a: any) => calls.push([n, a]), (x: any) => notes.push(x), () => ({ space: focus }), () => all);
  const tray = Object.assign(Object.create(Tray.prototype), { view: { closePanel: () => { closed++; } } });
  tray.back({ id: "t2" });
  expect(calls).toEqual([["space.select", { id: "s1" }], ["terminal.keep", { terminal: "t2", place: "tab" }]]);
  expect(closed).toBe(1);
  // With no space on this computer it says so, sends nothing and stays open.
  calls.length = 0;
  all = [{ id: "vps/s2", machine: "vps" }];
  tray.back({ id: "t2" });
  expect([calls.length, closed, notes[0].level]).toEqual([0, 1, "warning"]);
  // The focused space gone counts as not local: still no keep into a remote space.
  focus = "gone";
  all = [{ id: "vps/s2", machine: "vps" }, { id: "s3", machine: null }];
  tray.back({ id: "t2" });
  expect(calls).toEqual([["space.select", { id: "s3" }], ["terminal.keep", { terminal: "t2", place: "tab" }]]);
  calls.length = 0;
  tray.back({ id: "a-session", ended: 5 });
  expect(calls).toEqual([["parked-end.restore:a-session", undefined]] as any);
});

test("park-pane says Parked only once the park applies, and reports one that doesn't", async () => {
  for (const lands of [true, false]) {
    let ps = [{ pane: "p1", tab: "tb1", terminal: "t1", name: "build" }];
    const notes: any[] = [];
    const { act, settle } = await load("park-pane", ["act", "settle"], {
      run: (n: string) => { if (n === "terminal.park" && lands) ps = []; },
      notify: (x: any) => notes.push(x), focused: () => ({ pane: "p1" }), panes: () => ps,
      spaces: () => [{ id: "s1", machine: null, tabs: [{ id: "tb1" }] }], terminals: () => [],
    });
    const parking = act();
    expect(notes).toEqual([]);
    expect(await settle({ sleep: async () => {} }, parking)).toBe(lands);
    expect(notes.map((x) => x.title)).toEqual([lands ? "Parked build" : "Park pane"]);
    if (lands) expect(notes[0].verb).toBe("Undo");
    if (lands) expect(notes[0].action).toEqual({ name: "terminal.keep", args: { terminal: "t1", place: "tab" } });
    else expect(notes[0].body).toContain("hasn't parked yet");
  }
});

test("park-pane's background copy and overlay mode both park the focused terminal without a toggle race", async () => {
  let ps = [{ pane: "p1", tab: "tb1", terminal: "t1", name: "build" }];
  const calls: string[] = [];
  const closed: string[] = [];
  const notes: any[] = [];
  let sendCmd: ((cmd: string) => void) | null = null;
  const env = {
    run: (n: string) => calls.push(n), notify: (x: any) => notes.push(x), focused: () => ({ pane: "p1" }), panes: () => ps,
    spaces: () => [{ id: "s1", machine: null, tabs: [{ id: "tb1" }] }], props: () => ({ overlay: "o1" }),
    closeOverlay: (id: string) => closed.push(id), checking: () => false, terminals: () => [],
    nextCommand: () => new Promise<string>((resolve) => { sendCmd = resolve; }),
  };
  const { ParkPane } = await load("park-pane", ["ParkPane"], env);
  const tasks: Promise<unknown>[] = [];
  let sleeps = 0;
  const cx = {
    spawn: (f: (cx: any) => Promise<unknown>) => tasks.push(f(cx)),
    timer: { after: (_ms: number, f: () => void) => f() },
    sleep: async () => { if (++sleeps === 3) ps = []; },
  };
  const pp = new ParkPane();
  pp.init({}, cx);
  expect(calls).toEqual(["terminal.park"]);
  await Promise.all(tasks);
  expect(notes.map((x) => x.title)).toEqual(["Parked build"]);
  expect(closed).toEqual(["o1"]);

  // Background copy listens on `nextCommand()` for "park" and opens/closes no popup.
  calls.length = 0;
  closed.length = 0;
  notes.length = 0;
  tasks.length = 0;
  sleeps = 0;
  ps = [{ pane: "p1", tab: "tb1", terminal: "t1", name: "build" }];
  let bgReads = 0;
  const { ParkPane: Bg } = await load("park-pane", ["ParkPane"], {
    ...env,
    props: () => ({ background: true }),
    nextCommand: () => bgReads++ === 0 ? Promise.resolve("park") : new Promise<string>(() => {}),
  });
  new Bg().init({}, cx);
  await new Promise((r) => setTimeout(r, 0));
  await Promise.all(tasks.slice(1));
  expect(calls).toEqual(["terminal.park"]);
  expect(notes.map((x) => x.title)).toEqual(["Parked build"]);
  expect(closed).toEqual([]);

  // Under herdr-app check, init parks nothing and closes at once.
  calls.length = 0;
  closed.length = 0;
  const { ParkPane: Checked } = await load("park-pane", ["ParkPane"], { ...env, checking: () => true });
  new Checked().init({}, cx);
  expect(calls).toEqual([]);
  expect(closed).toEqual(["o1"]);
});

test("park-pane's popup closed before the park settles still toasts its Undo, once", async () => {
  let ps = [{ pane: "p1", tab: "tb1", terminal: "t1", name: "build" }];
  const notes: any[] = [];
  const { act, settle, ParkPane } = await load("park-pane", ["act", "settle", "ParkPane"], {
    run: () => {}, notify: (x: any) => notes.push(x), focused: () => ({ pane: "p1" }), panes: () => ps, terminals: () => [],
    spaces: () => [{ id: "s1", machine: null, tabs: [{ id: "tb1" }] }],
  });
  const pp = new ParkPane();
  pp.parking = act();
  // A second Cmd+W toggles the popup closed mid-wait.
  await pp.close();
  expect(notes.map((x) => x.title)).toEqual(["Parking build…"]);
  // Undo pressed before the park lands does nothing; the toast says so.
  expect(notes[0].body).toContain("Once its pane goes, Undo brings it back");
  expect(notes[0].action).toEqual({ name: "terminal.keep", args: { terminal: "t1", place: "tab" } });
  ps = [];
  await settle({ sleep: async () => {} }, pp.parking);
  await pp.close();
  expect(notes.length).toBe(1);
});

// Cameron, 2026-12-25: closing empty tabs filled the list and sent a notice each.
test("park-pane closes a shell nobody used, parks a used one without a notice, and tells about the rest", async () => {
  const zsh = { address: "t1", pid: 7, name: "", status: null, program: { shell: true }, foreground: { pid: 7, argv: ["-zsh"] } };
  const go = async (over: any = {}) => {
    const { term = zsh, text = "\n~/code \n❯ \n\n", ps = " 1\n 1\n 42\n", tabs = [{ id: "tb1" }, { id: "tb2" }], panes: more = [], pane = "zsh", during = () => {}, code = 0 } = over;
    const world: any = { panes: [{ pane: "p1", tab: "tb1", terminal: "t1", name: pane, title: "t1" }, ...more], focus: "p1", terms: [term, ...(over.more ?? [])] };
    const calls: any[] = [], notes: any[] = [], tasks: Promise<unknown>[] = [];
    let closed = 0;
    const { ParkPane } = await load("park-pane", ["ParkPane"], {
      run: (...a: any[]) => { calls.push(a); if (a[0] === "terminal.park") world.panes = []; }, notify: (x: any) => notes.push(x.title), focused: () => ({ pane: world.focus }),
      panes: () => world.panes, terminals: () => world.terms, spaces: () => [{ id: "s1", machine: null, tabs }],
      props: () => ({ overlay: "o1" }), closeOverlay: () => { closed++; }, checking: () => false,
      hc: async (args: string[]) => { expect(args.slice(0, 2)).toEqual(["read", "t1"]); during(world); return { code, stdout: text }; },
      exec: async () => ({ code: 0, stdout: ps }),
    });
    new ParkPane().init({}, { spawn: (f: any) => tasks.push(f({ sleep: async () => {} })), timer: { after: (_ms: number, f: () => void) => f() } });
    await Promise.all(tasks);
    expect(closed).toBe(1);
    return { calls, notes };
  };
  const closes = { calls: [["tab.close", { id: "tb1", quiet: true }]], notes: [] }, quiet = { calls: [["terminal.park", { terminal: "t1" }]], notes: [] };
  const told = { ...quiet, notes: ["Parked zsh"] };
  expect(await go()).toEqual(closes);
  // Beside another pane only the pane goes.
  expect((await go({ panes: [{ pane: "p2", tab: "tb1", mod: "files" }] })).calls).toEqual([["pane.close", { pane: "p1" }]]);
  expect(await go({ text: "Last login: Fri Dec 25 on ttys001\n❯\n" })).toEqual(closes);
  expect(await go({ text: "me@mac repo % \n" })).toEqual(closes);
  expect(await go({ text: "~/code\n❯❯❯\n" })).toEqual(closes);
  // Used, unreadable, blank or with a job in the background: never ended.
  expect(await go({ text: "❯ make\nok\n❯\n" })).toEqual(quiet);
  // One command whose folder or variables would be lost, and one typed but not sent.
  for (const text of ["~ $ cd work\n~/work $ \n", "me@mac ~ % export A=1\nme@mac ~ % \n", "~/code\n❯ git sta\n", "❯cd work\n❯\n", "~ $export A=1\n~ $\n"]) expect(await go({ text })).toEqual(quiet);
  for (const over of [{ code: 1 }, { text: "\n\n" }, { ps: " 1\n 7\n" }]) expect(await go(over)).toEqual(quiet);
  // Named, running something, an agent, pinned or a parent of one: parked, and said.
  for (const term of [{ ...zsh, name: "deploys" }, { ...zsh, foreground: { pid: 9, argv: ["bun", "dev"] } }, { ...zsh, foreground: { pid: 7, argv: ["bash", "x.sh"] } },
    { ...zsh, foreground: { pid: 7, argv: ["sh", "-c", "x"] } }, { ...zsh, status: "idle" }, { ...zsh, labels: { "herdr.pinned": "1" } }]) expect(await go({ term })).toEqual(told);
  expect(await go({ more: [{ address: "t2", parent: "t1" }] })).toEqual(told);
  // A pane with no title says the program, never the terminal's id.
  expect((await go({ pane: "", term: { ...zsh, program: { name: "sleep" }, foreground: { pid: 9, argv: ["sleep", "9"] } } })).notes).toEqual(["Parked sleep"]);
  // Something started, or another pane took the focus, while it was read.
  expect(await go({ during: (w: any) => { w.terms = [{ ...zsh, foreground: { pid: 9, argv: ["vim"] } }]; } })).toEqual(told);
  expect(await go({ during: (w: any) => { w.focus = "p2"; } })).toEqual({ calls: [], notes: [] });
});

test("move-pane's close() gives the recovery command when the terminal's machine has no space", async () => {
  const w = moveWorld();
  w.st.spaces.push({ id: "vps/s9", name: "far", machine: "vps", folder: "/r", tabs: [{ id: "vps/tb9", name: "nine", panes: 1 }] });
  w.st.panes.push({ pane: "vps/p9", tab: "vps/tb9", terminal: "vps/t9" });
  w.aim("vps/p9");
  const m = await mover(w);
  w.env.run("terminal.park", { terminal: "vps/t9" });
  w.st.spaces = w.st.spaces.filter((s) => s.machine !== "vps");
  m.parked = true;
  await m.close(w.cx);
  expect(w.calls).toEqual(["terminal.park"]);
  expect(w.notes[0].body).toContain("herdr-app do terminal.keep --terminal vps/t9 --place tab");
});

test("move-pane's rollback: a late keep into the target tab in the source space is reported as landed", async () => {
  // Rollback reaches the same space (app), so only the tab says the move's keep won.
  const w = moveWorld({ late: true });
  const m = await mover(w);
  await m.move(w.cx, m.rows().find((r: any) => r.tab === "tb2"), "right");
  expect(w.st.panes.find((p) => p.terminal === "t1")?.tab).toBe("tb2");
  expect(w.notes.map((x) => x.body)).toEqual(["t1 didn't get a pane at app / two, but t1 landed in app / two after all."]);
});

// The move's own keep is pending into tab tb7 (in space s7, or in no listed space);
// rollback finds every space gone and makes one, and its own keep is refused.
async function rollbackIntoNewSpace(listed: boolean) {
  const w = moveWorld();
  const m = await mover(w);
  w.env.run("terminal.park", { terminal: "t1" });
  w.st.spaces = []; // every space on its machine is gone: rollback makes one
  w.pend(() => {
    if (listed) w.st.spaces.push({ id: "s7", name: "far", machine: null, folder: "/f", tabs: [{ id: "tb7", name: "seven", panes: 1 }] });
    w.st.panes.push({ pane: "late", tab: "tb7", terminal: "t1" });
  });
  await m.rollback(w.cx, "x");
  return w;
}

test("move-pane's rollback closes its own new space when the terminal landed elsewhere", async () => {
  const w = await rollbackIntoNewSpace(true);
  expect(w.calls.filter((c) => c === "terminal.keep").length).toBe(1); // rollback's, refused
  expect(w.calls).toContain("space.close");
  expect(w.st.spaces.map((s) => s.id)).toEqual(["s7"]);
  expect(w.notes.map((x) => x.body)).toEqual(["x, but t1 landed in far after all."]);
});

test("move-pane's rollback keeps its new space when it can't tell where the terminal landed, or the space is in use", async () => {
  // Landed in a tab no listed space holds: the new space might be where it is.
  const w = await rollbackIntoNewSpace(false);
  expect(w.notes.map((x) => x.body)).toEqual(["x. t1 has a pane again."]);
  expect(w.calls).not.toContain("space.close");
  expect(w.calls).not.toContain("tab.close");
  expect(w.st.spaces.map((s) => s.id)).toEqual(["sn1"]);

  // Landed elsewhere, but something else opened a tab in the new space: only its shell tab goes.
  const v = moveWorld();
  const m = await mover(v);
  v.env.run("terminal.park", { terminal: "t1" });
  v.st.spaces = [];
  v.pend(() => {
    v.st.spaces.find((s) => s.id === "sn1")!.tabs.push({ id: "mine", name: "mine", panes: 1 });
    v.st.spaces.push({ id: "s7", name: "far", machine: null, folder: "/f", tabs: [{ id: "tb7", name: "seven", panes: 1 }] });
    v.st.panes.push({ pane: "late", tab: "tb7", terminal: "t1" });
  });
  await m.rollback(v.cx, "x");
  expect(v.calls).not.toContain("space.close");
  expect(v.st.spaces.find((s) => s.id === "sn1")!.tabs.map((t) => t.id)).toEqual(["mine"]);
});

test("move-pane's close() gives the recovery command when the move's keep was refused and focus is on another machine", async () => {
  // Every keep is refused (its tab closed under it), and nothing is pending.
  const w = moveWorld({ keep: () => {} });
  w.st.spaces.push({ id: "vps/s9", name: "far", machine: "vps", folder: "/r", tabs: [{ id: "vps/tb9", name: "nine", panes: 1 }] });
  w.st.panes.push({ pane: "vps/p9", tab: "vps/tb9", terminal: "vps/t9" });
  w.aim("vps/p9");
  const m = await mover(w);
  w.env.run("terminal.park", { terminal: "vps/t9" });
  w.env.run("terminal.keep", { terminal: "vps/t9", place: "right" }); // the move's keep, refused
  m.parked = m.keeping = true;
  w.st.focus = { space: "s1", tab: "tb1", pane: "p1" }; // focus is on this computer
  await m.close(w.cx);
  expect(w.calls).not.toContain("space.select");
  expect(w.notes.map((x) => x.body)).toEqual(["Stopped mid-move. If vps/t9 stays paneless (running), recover: herdr-app do terminal.keep --terminal vps/t9 --place tab"]);
});

test("move-pane's close() doesn't switch space while the move's own keep is pending", async () => {
  const w = moveWorld({ late: true });
  w.st.spaces.push(
    { id: "vps/s9", name: "far", machine: "vps", folder: "/r", tabs: [{ id: "vps/tb9", name: "nine", panes: 1 }] },
    { id: "vps/s10", name: "farther", machine: "vps", folder: "/r2", tabs: [{ id: "vps/tb10", name: "ten", panes: 1 }] },
  );
  w.st.panes.push({ pane: "vps/p9", tab: "vps/tb9", terminal: "vps/t9" });
  w.aim("vps/p9");
  const m = await mover(w);
  // Once the keep is sent, focus goes to a local space and the app closes the dialog.
  let closed = false;
  const cx = {
    sleep: async () => {
      if (closed || !w.calls.includes("terminal.keep")) return;
      closed = true;
      w.st.focus = { space: "s1", tab: "tb1", pane: "p1" };
      await m.close(cx);
      throw new Error("cancelled");
    },
  };
  await expect(m.move(cx, m.rows().find((r: any) => r.tab === "vps/tb10"), "right")).rejects.toThrow("cancelled");
  const after = w.calls.slice(w.calls.indexOf("terminal.keep") + 1);
  expect(after).toEqual(["terminal.keep"]); // a backup keep, refused while the first is pending
  // Focus is on another machine, and the mod can't tell a pending keep from a refused
  // one, so close() gives the hedged recovery hint, even though this keep then lands.
  expect(w.notes.map((x) => x.level)).toEqual(["warning"]);
  expect(w.notes[0].body).toBe(
    "Stopped mid-move. If vps/t9 stays paneless (running), recover: herdr-app do terminal.keep --terminal vps/t9 --place tab",
  );
  await w.cx.sleep();
  expect(w.st.panes.find((p) => p.terminal === "vps/t9")?.tab).toBe("vps/tb10");
  expect(w.st.focus.space).toBe("s1");
});

// FORK(astrolabe): needs-you's copies (CAM-2019). Only the background copy badges and takes commands.
test("needs-you: a copy's role comes from its props, and open splits a pane copy", async () => {
  const { copyRole, paneSplitArgs } = await load("astrolabe-needs-you", ["copyRole", "paneSplitArgs"]);
  expect(copyRole({ background: true })).toBe("background");
  expect(copyRole({ view: "pane" })).toBe("pane");
  expect(copyRole(null)).toBe("block");
  expect(copyRole({})).toBe("block");
  // A layout's own pane id is not a pane copy, and a truthy string is not the background.
  expect(copyRole({ pane: "p1" })).toBe("block");
  expect(copyRole({ background: "yes" })).toBe("block");
  // The pane is the agents list's own needs-you view (agents/fork.js needsPane), CAM-2029.
  expect(paneSplitArgs()).toEqual({ direction: "right", mod: "agents", props: { view: "needs-you" } });
});

test("needs-you: open finds the shown tab's needs-you pane, by mod, name and tab", async () => {
  const { openNeedsPane } = await load("astrolabe-needs-you", ["openNeedsPane"]);
  const all = [
    { pane: "p1", mod: null, name: "Needs you", tab: "tab1" },
    { pane: "p2", mod: "agents", name: null, tab: "tab1" },
    { pane: "p3", mod: "agents", name: "Needs you", tab: "tab2" },
    { pane: "p4", mod: "agents", name: "Needs you", tab: "tab1" },
  ];
  expect(openNeedsPane(all, "tab1")?.pane).toBe("p4");
  expect(openNeedsPane(all, "tab3")).toBeNull();
});

test("needs-you: commandAction reads open and refresh, payload or not", async () => {
  const { commandAction } = await load("astrolabe-needs-you", ["commandAction"]);
  expect(commandAction("open")).toBe("open");
  expect(commandAction("open:/tmp/x")).toBe("open");
  expect(commandAction("refresh")).toBe("refresh");
  expect(commandAction("form:ses_1")).toBe("form");
  expect(commandAction("approve")).toBeNull();
  expect(commandAction(null)).toBeNull();
  // form's payload is a relay session id and nothing else.
  const { commandSession } = await load("astrolabe-needs-you", ["commandSession"]);
  expect(commandSession("form:ses_1")).toBe("ses_1");
  for (const bad of ["form", "form:", "form:a b", "form:../x", "form:a:b", "form:-h", "form:--x", `form:${"a".repeat(129)}`]) expect(commandSession(bad)).toBeNull();
});

// A copy with stand-ins for the host: reads come from `files` in order, badges are recorded.
async function needsYouCopy(role: string, files: Array<string | null | Promise<string | null> | (() => Promise<string | null>)>, agentsNow: () => unknown[] = () => []) {
  const badges: unknown[] = [];
  const shared: Record<string, unknown> = {};
  const env = {
    readTextFile: async () => { const f = files.shift(); return (typeof f === "function" ? await f() : await f) ?? null; },
    agents: () => agentsNow(),
    setBadge: (t: unknown) => badges.push(t),
    setShared: (k: string, v: unknown) => { shared[k] = v; },
    notify: (n: unknown) => toasts.push(n),
  };
  const toasts: unknown[] = [];
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], env);
  const c = new NeedsYou();
  Object.assign(c, { role, statePath: "/s/state.json", raw: undefined, reads: 0, published: null, snapshot: null, toasted: null });
  return { c, badges, shared, toasts };
}

// FORK(astrolabe): an approval can't go unseen (CAM-2541). An unanswered one times out as a no,
// so the background copy, on every layout, badges it, toasts it once and publishes it for Asks;
// a state file that won't parse counts as one waiting and is never "all clear".
test("needs-you: a new relay approval is badged, toasted once and published; an unreadable file counts", async () => {
  const one = JSON.stringify({ needsYou: [{ id: "a1", kind: "tool", title: "Bash" }] });
  const two = JSON.stringify({ needsYou: [{ id: "a1", kind: "tool", title: "Bash" }, { id: "a2", kind: "egress", title: "x.example", sessionId: "unattributed" }] });
  const { c, badges, shared, toasts } = await needsYouCopy("background", [one, two, two + " ", "{half", JSON.stringify({ needsYou: [] })]);
  await c.reload();
  expect(badges).toEqual(["1"]);
  expect(toasts).toEqual([{ title: "Needs you", body: "Approval waiting: Bash", level: "warning" }]);
  // Only the new one toasts; an unattributed egress ask is still listed and counted.
  await c.reload();
  expect(badges.at(-1)).toBe("2");
  expect(toasts.at(-1)).toEqual({ title: "Needs you", body: "Approval waiting: x.example", level: "warning" });
  // The same items again: no second toast.
  await c.reload();
  expect(toasts.length).toBe(2);
  expect((shared["astrolabe.state"] as any).needsYou.map((i: any) => i.id)).toEqual(["a1", "a2"]);
  // Half-written: the last good read's two, plus one for the file, unreadable for Asks.
  await c.reload();
  expect(badges.at(-1)).toBe("3");
  expect(shared["astrolabe.state"]).toMatchObject({ pendingCount: 3, unreadable: true });
  await c.reload();
  expect(badges.at(-1)).toBeNull();
  expect(shared["astrolabe.state"]).toMatchObject({ pendingCount: 0, unreadable: false });
});

// FORK(astrolabe-sessions): the relay's sessions go to their own shared key, checked, and never
// into "astrolabe.state", so the sidebar's Chats read no approval state.
test("needs-you: the background copy publishes the relay's sessions alone in astrolabe.sessions", async () => {
  const state = JSON.stringify({
    needsYou: [],
    sessions: {
      "cc-1": { harness: "claude-code", space: "s1", mode: "ui", live: true, pane: { kind: "session_page", path: "/session/cc-1" }, network: {}, topic: "Fix it", state: "working", createdAtMs: 7 },
      "pi-2": { harness: "pi", space: null, mode: "terminal", live: false, pane: null, network: {} },
      "bad id": { live: true },
      unattributed: { live: true },
      "cc-3": "not an entry",
      "cc-4": { live: "yes", topic: 5, createdAtMs: "x" },
      "cc-5": { live: true, topic: 5, createdAtMs: "x", harness: 3 },
    },
  });
  const { c, shared } = await needsYouCopy("background", [state, "{half", null]);
  await c.reload();
  expect(shared["astrolabe.sessions"]).toEqual([
    { id: "cc-1", harness: "claude-code", space: "s1", mode: "ui", live: true, topic: "Fix it", state: "working", createdAtMs: 7 },
    { id: "cc-5", harness: null, space: null, mode: null, live: true, topic: null, state: null, createdAtMs: 0 },
  ]);
  expect(shared["astrolabe.state"]).not.toHaveProperty("sessions");
  // A half-written file keeps the last good list; no file (no relay) lists none.
  await c.reload();
  expect((shared["astrolabe.sessions"] as any[]).map((x) => x.id)).toEqual(["cc-1", "cc-5"]);
  await c.reload();
  expect(shared["astrolabe.sessions"]).toEqual([]);
  // An old relay with no sessions map: none.
  const { parseStateSnapshot } = await load("astrolabe-needs-you", ["parseStateSnapshot"]);
  expect(parseStateSnapshot(JSON.stringify({ needsYou: [] })).sessions).toEqual([]);
  expect(parseStateSnapshot(JSON.stringify({ sessions: [{ id: "x" }] })).sessions).toEqual([]);
  // Exited sessions never fill the cap: 300 dead ones before a live one still list it.
  const map: Record<string, unknown> = {};
  for (let i = 0; i < 300; i++) map[`dead-${i}`] = { live: false };
  map["cc-live"] = { live: true };
  expect(parseStateSnapshot(JSON.stringify({ sessions: map })).sessions.map((x: any) => x.id)).toEqual(["cc-live"]);
});

test("needs-you: a read that fails keeps the last good items, marked unreadable, and re-toasts nothing", async () => {
  const one = JSON.stringify({ needsYou: [{ id: "a1", kind: "tool", title: "Bash" }] });
  const { c, badges, shared, toasts } = await needsYouCopy("background", [one, async () => { throw new Error("EIO"); }, "{half", one]);
  await c.reload();
  expect(toasts.length).toBe(1);
  // The read throws: still one approval, plus one for the read, and never "all clear".
  await c.reload();
  expect(badges.at(-1)).toBe("2");
  expect(shared["astrolabe.state"]).toMatchObject({ unreadable: true, pendingCount: 2 });
  expect((shared["astrolabe.state"] as any).needsYou.map((i: any) => i.id)).toEqual(["a1"]);
  // Half-written: the same.
  await c.reload();
  expect((shared["astrolabe.state"] as any).needsYou.map((i: any) => i.id)).toEqual(["a1"]);
  // Good again: no second toast for the same approval.
  await c.reload();
  expect(shared["astrolabe.state"]).toMatchObject({ unreadable: false, pendingCount: 1 });
  expect(toasts.length).toBe(1);
});

test("needs-you: nothing is published before the first read, and a toast shows no hidden characters", async () => {
  const { c, shared, toasts } = await needsYouCopy("background", [JSON.stringify({ needsYou: [{ id: "a1", title: "rm \u202e-rf\u200b /tmp/x" }, { id: "" }, { id: "x".repeat(257) }], forms: [{ id: "" }] })]);
  c.publish();
  expect(shared).toEqual({});
  await c.reload();
  expect(toasts).toEqual([{ title: "Needs you", body: "Approval waiting: rm -rf /tmp/x", level: "warning" }]);
  // An empty or overlong id is no approval or form, as in Asks.
  expect((shared["astrolabe.state"] as any).pendingCount).toBe(1);
});

test("needs-you: several approvals at once get one toast with the count", async () => {
  const many = JSON.stringify({ needsYou: [{ id: "a1" }, { id: "a2" }, { id: "a3" }] });
  const { c, toasts } = await needsYouCopy("background", [many]);
  await c.reload();
  expect(toasts).toEqual([{ title: "Needs you", body: "3 approvals waiting", level: "warning" }]);
});

test("needs-you: the background copy reads state.json again every few ticks, so a missed folder event can't hide an approval", async () => {
  let every: (() => void) | null = null;
  let reads = 0;
  const env = { props: () => ({ background: true }), home: () => "/h", checking: () => false, readTextFile: async () => (reads++, null), agents: () => [],
    setBadge() {}, setShared() {}, notify() {}, nextCommand: () => new Promise(() => {}), watchFolder: () => new Promise(() => {}) };
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], env);
  const cx = { notify() {}, spawn(f: (cx: unknown) => unknown) { f(cx); }, timer: { after() {}, every(_ms: number, f: () => void) { every = f; } } };
  new NeedsYou().init(null, cx);
  await new Promise((r) => setTimeout(r, 0));
  const start = reads;
  for (let i = 0; i < 10; i++) every!();
  expect(reads - start).toBe(2);
});

test("needs-you: a form opens the relay's page only for a session the state file lists", async () => {
  const execs: unknown[][] = [];
  const runs: unknown[][] = [];
  const toasts: unknown[] = [];
  let out = JSON.stringify({ ok: true, data: { url: "http://127.0.0.1:48110/session/ses_2" } });
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], {
    exec: async (...a: unknown[]) => (execs.push(a), { code: 0, stdout: out }),
    run: (...a: unknown[]) => runs.push(a),
    notify: (n: unknown) => toasts.push(n),
  });
  const c = new NeedsYou();
  c.snapshot = { needsYou: [], forms: [{ id: "frm_1", sessionId: "ses_2" }] };
  await c.openForm("ses_other");
  await c.openForm(null);
  expect(execs).toEqual([]);
  expect(toasts.length).toBe(2);
  await c.openForm("ses_2");
  expect(execs).toEqual([["astrolabe-ctl", ["pane-url", "session", "ses_2"]]]);
  expect(runs).toEqual([["browser.open", { url: "http://127.0.0.1:48110/session/ses_2", profile: "agent" }]]);
  // While the file is half-written, the last good read's forms still open.
  c.raw = "{half";
  c.snapshot = null;
  c.good = { needsYou: [], forms: [{ id: "frm_1", sessionId: "ses_2" }] };
  await c.openForm("ses_2");
  expect(runs.length).toBe(2);
  c.raw = "{}";
  c.snapshot = c.good;
  runs.length = 1;
  // Only the relay's own loopback page opens; anything else says it could not.
  out = JSON.stringify({ ok: true, data: { url: "http://127.0.0.1:1@example.com/x" } });
  await c.openForm("ses_2");
  expect(runs.length).toBe(1);
  expect(toasts.at(-1)).toMatchObject({ level: "warning" });
});

test("needs-you: a form that can't open says so on its card, not in silence", async () => {
  let answer = { code: 3, stdout: "", stderr: "relay is not running" };
  const runs: unknown[] = [];
  const env = { props: () => ({}), home: () => "/h", checking: () => true, run: (...a: unknown[]) => runs.push(a), exec: async () => answer };
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], env);
  const c = new NeedsYou();
  c.init(null, {});
  const cx = { notify() {}, spawn(f: (cx: unknown) => unknown) { f(cx); } };
  const open = c.opens.of("frm_1");
  open.start(cx, "ses_2");
  await new Promise((r) => setTimeout(r, 0));
  expect(open.error).toEqual({ says: "The relay's form page could not be opened: astrolabe-ctl did not answer.", details: "relay is not running" });
  answer = { code: 0, stdout: '{"ok":true,"data":{"url":"http://127.0.0.1:48110/session/ses_2"}}', stderr: "" };
  open.retry(cx);
  await new Promise((r) => setTimeout(r, 0));
  expect([open.state, runs.length]).toEqual(["ready", 1]);
});

test("needs-you: an unchanged state.json skips the parse, the redraw and the badge", async () => {
  const same = JSON.stringify({ needsYou: [{ id: "a1", kind: "tool" }] });
  const { c, badges } = await needsYouCopy("background", [same, same, JSON.stringify({ needsYou: [] })]);
  expect(await c.reload()).toBe(true);
  expect(await c.reload()).toBe(false);
  expect(badges).toEqual(["1"]);
  expect(await c.reload()).toBe(true);
  expect(badges).toEqual(["1", null]);
});

test("needs-you: the background tick recounts agents that turn blocked, once per change", async () => {
  let blocked = false;
  const { c, badges, shared } = await needsYouCopy("background", [null], () => (blocked ? [{ status: "blocked", address: "t1" }] : []));
  await c.reload();
  c.publish();
  expect(badges).toEqual([null]);
  blocked = true;
  c.publish();
  c.publish();
  expect(badges).toEqual([null, "1"]);
  expect((shared["astrolabe.state"] as { pendingCount: number }).pendingCount).toBe(1);
});

test("needs-you: a copy on screen never badges or publishes", async () => {
  for (const role of ["block", "pane"]) {
    const { c, badges, shared } = await needsYouCopy(role, [JSON.stringify({ needsYou: [{ id: "a1" }] })], () => [{ status: "blocked", address: "t1" }]);
    expect(await c.reload()).toBe(true);
    c.publish();
    expect(badges).toEqual([]);
    expect(shared).toEqual({});
  }
});

test("needs-you: an older read never overwrites a newer one", async () => {
  let first!: (v: string) => void, second!: (v: string) => void;
  const older = new Promise<string>((r) => (first = r));
  const newer = new Promise<string>((r) => (second = r));
  const { c } = await needsYouCopy("block", [older, newer]);
  const a = c.reload();
  const b = c.reload();
  second(JSON.stringify({ needsYou: [{ id: "new" }] }));
  expect(await b).toBe(true);
  first(JSON.stringify({ needsYou: [{ id: "old" }] }));
  expect(await a).toBe(false);
  expect(c.snapshot.needsYou[0].id).toBe("new");
});

test("needs-you: a missing state folder retries the watch with a back-off instead of stopping", async () => {
  const watches: number[] = [];
  const waits: number[] = [];
  const env = {
    props: () => ({}),
    home: () => "/h",
    checking: () => false,
    readTextFile: async () => null,
    agents: () => [],
    watchFolder: () => {
      watches.push(1);
      return watches.length <= 2 ? Promise.reject(new Error("/h/.local/state/astrolabe: No such file or directory")) : new Promise(() => {});
    },
  };
  const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], env);
  const cx = { notify() {}, spawn(f: (cx: unknown) => unknown) { f(cx); }, timer: { after(ms: number, done: () => void) { waits.push(ms); done(); }, every() {} } };
  new NeedsYou().init(null, cx);
  for (let i = 0; i < 20 && watches.length < 3; i++) await new Promise((r) => setTimeout(r, 0));
  expect(watches.length).toBe(3);
  expect(waits).toEqual([5000, 10000]);
});

test("needs-you: only the background copy starts the badge tick", async () => {
  for (const [p, want] of [[{ background: true }, [2000]], [{ view: "pane" }, []], [{}, []]] as const) {
    const ticks: number[] = [];
    const env = { props: () => p, home: () => "/h", checking: () => false, readTextFile: async () => null, agents: () => [],
      setBadge() {}, setShared() {}, nextCommand: () => new Promise(() => {}), watchFolder: () => new Promise(() => {}) };
    const { NeedsYou } = await load("astrolabe-needs-you", ["NeedsYou"], env);
    const cx = { notify() {}, spawn(f: (cx: unknown) => unknown) { f(cx); }, timer: { after() {}, every(ms: number) { ticks.push(ms); } } };
    new NeedsYou().init(null, cx);
    expect(ticks).toEqual([...want]);
  }
});

// FORK(astrolabe-still): nothing turns on the astrolabe layout (CAM-2542).
test("sheet-pane: a working agent's mark is a still dot on the astrolabe layout and upstream's spinner elsewhere", async () => {
  const t = { working: "#w", dim: "#d" };
  const names = (el: any) => el.calls.map((c: unknown[]) => String(c[0]));
  const astro = await loadSheetPaneFork({ terminal_menu: "astrolabe-menu" });
  expect(astro.stillMarks()).toBe(true);
  const still = names(astro.workingMark(t));
  expect(still).not.toContain("spin");
  expect(still).toContain("bg");
  const other = await loadSheetPaneFork({ terminal_menu: "menu" });
  expect(other.stillMarks()).toBe(false);
  expect(names(other.workingMark(t))).toContain("spin");
  // The header reaches it by its seam, and no spinner is left in main.js for the astrolabe layout.
  const main = await readFile(new URL("../defaults/mods/sheet-pane/main.js", import.meta.url), "utf8");
  expect(main).toContain('.when(st === "working", el => el.child(workingMark(t))) // FORK(astrolabe-still)');
  expect(main).not.toContain(".spin(");
  // The browser bar's loading mark is still on the astrolabe layout too.
  const browser = await readFile(new URL("../defaults/mods/sheet-pane/browser.js", import.meta.url), "utf8");
  const loading = browser.slice(browser.indexOf("Boolean(b?.loading)"), browser.indexOf(".spin(900)", browser.indexOf("Boolean(b?.loading)")));
  expect(loading).toContain('layout()?.terminal_menu === "astrolabe-menu"');
  expect(loading).toContain("pb-loading-");
});

// FORK(astrolabe-parts): the header's marks when the theme names the look's colors.
test("sheet-pane: the look's header fills Needs you, words the Chat link and colors working by project; other themes and painted programs keep upstream's marks", async () => {
  const theme = JSON.parse(await readFile(new URL("../defaults/themes/astrolabe-dark.json", import.meta.url), "utf8")).colors;
  const plain = JSON.parse(await readFile(new URL("../defaults/themes/artificer-dark.json", import.meta.url), "utf8")).colors;
  const steps = { t1: [{ name: "Find", state: "done" }, { name: "Fix it", state: "now" }] };
  let zoom = 1;
  const { headMark, headSteps, headSized, lookDraws, flipButton } = await loadSheetPaneFork({ terminal_menu: "astrolabe-menu" }, { zoom: () => zoom, spaces: () => [{ id: "s1", tabs: [{ id: "c1" }] }], shared: (k: string) => (k === "astrolabe.steps" ? steps : null) });
  const pane = (status: string, extra = {}) => ({ pane: "p1", terminal: "t1", tab: "c1", status, ...extra });
  const [needs] = headMark(theme, pane("blocked"));
  expect(needs.calls).toContainEqual(["bg", theme.needs_fill]);
  expect(needs.calls).toContainEqual(["child", "Needs you"]);
  const [working] = headMark(theme, pane("working"));
  expect(working.calls).toContainEqual(["bg", theme.hue1]);
  expect(headMark(theme, pane("done")).length).toBe(1);
  expect(headMark(theme, pane("idle"))).toEqual([]);
  // FORK(astrolabe-steps): the agent's step line, only with the look and only for a terminal with steps.
  expect(headSteps(theme, pane("working"))[0].calls).toContainEqual(["tooltip", "1 of 2 steps done · On: Fix it"]);
  // Named under their marks once the header has room for two or more.
  expect(headSteps(theme, pane("working"), 460)[0].calls).toContainEqual(["w", 176]);
  zoom = 1.5; // the width is in window px
  expect(headSteps(theme, pane("working"), 460)[0].calls).not.toContainEqual(["w", 176]);
  zoom = 1;
  let redraws = 0;
  const view: { headWidth?: number } = {};
  for (const width of [400, 440, 460, 470, 700]) headSized(view, width, { notify: () => redraws++ });
  expect([view.headWidth, redraws]).toEqual([700, 3]); // room for one, for two, then for five
  expect(headSteps(theme, pane("working"), 400)[0].calls).toContainEqual(["tooltip", "1 of 2 steps done · On: Fix it"]);
  for (const [t, p] of [[plain, pane("working")], [theme, pane("working", { terminal: "t2" })], [theme, pane("working", { terminal: null })], [theme, pane("working", { program_background: "#000000" })]] as const) {
    expect(headSteps(t, p)).toEqual([]);
  }
  // Another layout has no sidebar to keep the list fresh.
  const main = await loadSheetPaneFork({}, { spaces: () => [], shared: () => steps });
  expect(main.headSteps(theme, pane("working"))).toEqual([]);
  // Upstream's own marks draw for any other theme, and on a program's own background.
  for (const [t, p] of [[plain, pane("blocked")], [theme, pane("blocked", { program_background: "#000000" })]] as const) {
    expect([lookDraws(t, p), headMark(t, p)]).toEqual([false, []]);
  }
  const words = (t: object, p: object) => flipButton(t, p)[0].calls.filter((c: unknown[]) => c[0] === "child").map((c: unknown[]) => c[1]);
  expect([words(theme, { pane: "p1", mod: "astrolabe-session" }), words(plain, { pane: "p1", mod: "astrolabe-session" })]).toEqual([["Terminal view"], ["Terminal view"]]);
});

// FORK(astrolabe-parts): the same tabs, toggles and clicks whatever the theme.
test("astrolabe-tabs: a theme with the look's colors draws the same tabs, toggles and clicks", async () => {
  const theme = JSON.parse(await readFile(new URL("../defaults/themes/astrolabe-dark.json", import.meta.url), "utf8")).colors;
  const panes = [tp("p1", "t1", { terminal: "1", cwd: "/a", focused: true, program: { key: "claude", agent: true } })];
  const plain = await tabRowScene({ panes }), look = await tabRowScene({ panes, theme });
  const kept = (ids: (string | null)[]) => ids.filter((id) => id && !/^(tab-marks-|tab-sq-|cost-pace)/.test(id));
  expect(kept(look.ids)).toEqual(kept(plain.ids));
  // Under the look a tab's slot takes the clicks, so the edges around the chip work.
  expect(look.calls.some((c: any) => /^tab-(?!slot-|close-)/.test(c.from ?? ""))).toBe(false);
  const onTab = look.calls.map((c: any) => ({ ...c, from: c.from?.replace(/^tab-slot-/, "tab-") }));
  // Element by element: the stand-in presses them in the order they were made, and the slot comes after its ✕.
  const byElement = (calls: any[]) => calls.slice().sort((a, b) => String(a.from).localeCompare(String(b.from)));
  expect(byElement(onTab)).toEqual(byElement(plain.calls));
  expect(look.ids.some((id) => id?.startsWith("tab-sq-"))).toBe(false); // one dash, not a square per agent
});

// FORK(astrolabe-head): the pane header as the design draws it (CAM-2609).
test("sheet-pane: on the astrolabe layout an agent pane reads its session name, and other layouts keep upstream's", async () => {
  const astro = { terminal_menu: "astrolabe-menu" };
  const terms = [{ address: "t1", name: "fix-login" }, { address: "t2", name: null }, { address: "t3" }];
  const sp = [{ id: "s1", tabs: [{ id: "c1", name: "auth-fix", named: true }, { id: "c2", name: "2", named: false }] }];
  const { sessionName } = await loadSheetPaneFork(astro, { terminals: () => terms, spaces: () => sp });
  const agent = (extra: object) => ({ pane: "p1", terminal: "t2", tab: "c2", program: { agent: true, name: "Claude Code" }, name: null, branch: null, ...extra });
  // The pane's own name, then the terminal's, then a named tab's, then the branch.
  expect(sessionName(agent({ name: "mine", terminal: "t1", tab: "c1", branch: "b" }))).toBe("mine");
  expect(sessionName(agent({ terminal: "t1", tab: "c1", branch: "b" }))).toBe("fix-login");
  expect(sessionName(agent({ tab: "c1", branch: "b" }))).toBe("auth-fix");
  // A tab nobody named is only its position: the branch, then upstream's name.
  expect(sessionName(agent({ branch: "rate-limit" }))).toBe("rate-limit");
  expect(sessionName(agent({}))).toBeNull();
  // One line, no hidden characters.
  expect(sessionName(agent({ name: "a\u202eb\nc" }))).toBe("a b c");
  expect(sessionName(agent({ name: "\u3164\u2800", branch: "real" }))).toBe("real");
  // Shells, browsers and mod panes, and other layouts: null, so upstream names them.
  expect(sessionName(agent({ name: "x", program: { agent: false, shell: true, name: "zsh" } }))).toBeNull();
  expect(sessionName(agent({ name: "x", terminal: null }))).toBeNull();
  // A fork mod pane with no name of its own reads as the mod's title, not its id.
  const modPane = (mod: string, name: string | null = null) => ({ pane: "p2", terminal: null, mod, title: mod, name });
  expect(sessionName(modPane("astrolabe-doc"))).toBe("Doc");
  expect(sessionName(modPane("astrolabe-queue"))).toBe("Work queue");
  expect(sessionName(modPane("astrolabe-doc", "Renamed"))).toBeNull();
  expect(sessionName(modPane("some-user-mod"))).toBeNull();
  expect(sessionName(modPane("toString"))).toBeNull();
  const other = await loadSheetPaneFork({ terminal_menu: "menu" }, { terminals: () => terms, spaces: () => sp });
  expect(other.sessionName(agent({ name: "x" }))).toBeNull();
  expect(other.sessionName(modPane("astrolabe-doc"))).toBeNull();
  const main = await readFile(new URL("../defaults/mods/sheet-pane/main.js", import.meta.url), "utf8");
  expect(main).toContain("const name = sessionName(p) || p.name ||");
});

test("sheet-pane: no hover buttons on the astrolabe layout; other layouts keep all five", async () => {
  const astro = await loadSheetPaneFork({ terminal_menu: "astrolabe-menu" });
  expect(astro.hoverButtons()).toBe(false);
  const other = await loadSheetPaneFork({ terminal_menu: "menu" });
  expect(other.hoverButtons()).toBe(true);
  // Both headers gate their hover buttons on it.
  const main = await readFile(new URL("../defaults/mods/sheet-pane/main.js", import.meta.url), "utf8");
  const fork = await readFile(new URL("../defaults/mods/sheet-pane/fork.js", import.meta.url), "utf8");
  expect(main).toContain(".when(this.hovered && hoverButtons(), el => el");
  expect(fork).toContain(".when(view.hovered && hoverButtons(), el => el");
});

// FORK(fill-tab): the window draws the button over the header (src/window/fork_fill.rs).
test("sheet-pane: a header keeps its end free for the fill button only where the window draws one", async () => {
  const p = { pane: "p1", tab: "a", movable: true, zoomed: false };
  let all: any[] = [p, { pane: "p2", tab: "a" }, { pane: "p3", tab: "b" }];
  const astro = await loadSheetPaneFork({ terminal_menu: "astrolabe-menu" }, { panes: () => all });
  expect([astro.endRoom(p, 14), astro.endRoom(p, 8, true), astro.endRoom({ ...p, movable: false }, 8, true)]).toEqual([42, 76, 42]);
  expect(astro.endRoom({ ...p, zoomed: true, movable: false }, 14)).toBe(92);
  const other = await loadSheetPaneFork({ terminal_menu: "menu" }, { panes: () => all });
  expect(other.endRoom(p, 14)).toBe(14);
  all = [p, { pane: "p3", tab: "b" }];
  expect(astro.endRoom(p, 14)).toBe(14); // alone in its tab
  const mod = (file: string) => readFile(new URL(`../defaults/mods/sheet-pane/${file}`, import.meta.url), "utf8");
  for (const [file, call] of [["main.js", ".pr(endRoom(p, 14))"], ["trouble.js", ".pr(endRoom(p, 14))"], ["fork.js", ".pr(endRoom(p, 8, true))"]]) expect(await mod(file)).toContain(call);
});

test("sheet-pane: Take over shows on an agent-driven browser pane on the astrolabe layout and only turns access off", async () => {
  const runs: unknown[][] = [];
  let list: unknown[] = [{ browser: "b1", agent_access: true }];
  const host = { browsers: () => list, run: (...a: unknown[]) => runs.push(a) };
  const { takeOver } = await loadSheetPaneFork({ terminal_menu: "astrolabe-menu" }, host);
  const t = { accent: "#a", hover: "#h" };
  const p = { pane: "p3", browser: "b1", terminal: null };
  const [btn] = takeOver(t, p);
  const click = btn.calls.find((c: unknown[]) => c[0] === "on_click")[1];
  click(null, { stop_propagation() {} });
  expect(runs).toEqual([["browser.agent_access", { browser: "b1", on: false }]]);
  expect(btn.calls.some((c: unknown[]) => c[0] === "child" && c[1] === "Take over")).toBe(true);
  // No agent access, a terminal pane, or another layout: no button.
  list = [{ browser: "b1", agent_access: false }];
  expect(takeOver(t, p)).toEqual([]);
  list = [{ browser: "b1", agent_access: true }];
  expect(takeOver(t, { pane: "p1", terminal: "t1" })).toEqual([]);
  const other = await loadSheetPaneFork({ terminal_menu: "menu" }, host);
  expect(other.takeOver(t, p)).toEqual([]);
  // Nothing in it turns access on.
  const fork = await readFile(new URL("../defaults/mods/sheet-pane/fork.js", import.meta.url), "utf8");
  expect(fork).not.toMatch(/agent_access",\s*\{[^}]*on:\s*true/);
});

// FORK(astrolabe-machines): the footer's machines menu (CAM-2542).
async function loadMachinesFork(shown: unknown, hcCalls: string[][], answers: { code: number; stdout?: string; stderr?: string }[] = []) {
  const source = (await readFile(new URL("../defaults/mods/sheet-side/machines-fork.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");
  // Shared state, as the app keeps it: one value per key for every mod, across menus.
  const store = new Map<string, unknown>();
  const shared = (k: string) => store.get(k);
  const setShared = (k: string, v: unknown) => store.set(k, v);
  const hc = async (args: string[]) => { hcCalls.push(args); return answers.shift() ?? { code: 0, stdout: "{}" }; };
  const coreMachines = async () => [];
  const api = new Function("checking", "hc", "layout", "setShared", "shared", "coreMachines", "console",
    `${source}; return { astrolabeMenu, rebuilt, stateWords, withMachineState, reconnect, loginCommand };`)(
    () => false, hc, () => shown, setShared, shared, coreMachines, { log: () => {} });
  return { ...api, store };
}

test("sheet-side machines menu: states, the login hint and Connect show on the astrolabe layout only", async () => {
  const astro = { terminal_menu: "astrolabe-menu" };
  const calls: string[][] = [];
  const m = await loadMachinesFork(astro, calls);
  const replaced = { name: "vps", state: "unreachable", why: 'a different core answers there ("abc")', target: "vps.host" };
  expect(m.rebuilt(replaced)).toBe(true);
  expect(m.rebuilt({ ...replaced, why: "no route to host" })).toBe(false);
  expect(m.stateWords({ state: "connected" })).toBe(null);
  expect(m.stateWords({ state: "needs_login" })).toBe("needs a login");
  expect(m.stateWords(replaced)).toBe("rebuilt");
  expect(m.stateWords({ state: "unreachable", why: "timeout" })).toBe("unreachable");
  expect(m.stateWords(undefined)).toBe("asleep");
  expect(m.stateWords(null, { removed: true })).toBe("removed");

  const row = (label: string) => ({ label, icon: "server", action: () => {} });
  const items = [row("This computer"), row("box"), row("vps"), row("pi"), row("Add machine"), row("Manage machines")];
  const view: any = { coreMachines: [{ name: "box", state: "needs_login" }, replaced, { name: "pi", state: "connected" }] };
  const out = m.withMachineState(view, items, [null, "box", "vps", "pi"]);
  expect(out.map((i: any) => [i.label, i.hint ?? ""])).toEqual([
    ["This computer", ""],
    ["box", "needs a login"],
    ["Copy: hc machine login box", ""],
    ["vps", "rebuilt"],
    ["Connect to the new vps", ""],
    ["pi", ""],
    ["Add machine", ""],
    ["Manage machines", ""],
  ]);
  // Copy writes the command and says so; it doesn't close the menu.
  let copied = "";
  out[2].action({ write_to_clipboard: (s: string) => { copied = s; } });
  expect(copied).toBe("hc machine login box");
  expect(m.withMachineState(view, items, [null, "box", "vps", "pi"])[2].label).toBe("Copied");

  // A stored Connect for a machine that is connected again is dropped, as spaces.js drops it:
  // a healthy machine never offers a remove.
  // A stored record without a usable machine is ignored, and one left busy by a closed menu can run again.
  m.store.set("astrolabe.machines.reconnecting", { x: { machine: { name: "y", target: "h" } }, z: { machine: { name: "z" } }, w: { machine: { name: "w", target: "w.host" }, busy: true, removed: true } });
  const fresh: any = {};
  expect(m.withMachineState(fresh, [row("This computer")], [null]).map((i: any) => i.label)).toEqual(["This computer", "w", "Connect to the new w"]);
  expect(fresh.repairs.w.busy).toBe(false);
  m.store.delete("astrolabe.machines.reconnecting");
  const healed: any = { coreMachines: [{ name: "pi", state: "connected" }], repairs: { pi: { machine: { name: "pi", target: "pi.host" }, removed: false, busy: false } } };
  const healedOut = m.withMachineState(healed, [row("This computer"), row("pi"), row("Add machine")], [null, "pi"]);
  expect(healedOut.map((i: any) => [i.label, i.hint ?? ""])).toEqual([["This computer", ""], ["pi", ""], ["Add machine", ""]]);
  expect(healed.repairs.pi).toBeUndefined();
  expect(m.store.get("astrolabe.machines.reconnecting")).toEqual({});

  // Other layouts get upstream's menu untouched.
  const plain = await loadMachinesFork({ terminal_menu: "menu" }, []);
  expect(plain.withMachineState({ coreMachines: view.coreMachines }, items, [null, "box", "vps", "pi"])).toBe(items);
});

test("sheet-side machines menu: Connect is spaces.js's remove-then-add, with words passed to hc, resumable", async () => {
  const astro = { terminal_menu: "astrolabe-menu" };
  const calls: string[][] = [];
  const m = await loadMachinesFork(astro, calls, [{ code: 0 }, { code: 1, stdout: '{"error":{"message":"host key changed"}}' }]);
  const machine = { name: "vps", state: "unreachable", why: 'a different core answers there ("abc")', target: "me@vps; rm -rf ~", via: false, session: "s1" };
  const view: any = {};
  let notified = 0;
  const spawn = (body: (cx: any) => Promise<void>) => body({ notify: () => { notified++; } });
  await new Promise<void>((done) => m.reconnect(view, machine, { spawn: (b: any) => spawn(b).then(done) }));
  expect(calls).toEqual([
    ["machine", "rm", "vps", "--json"],
    ["machine", "add", "me@vps; rm -rf ~", "--name", "vps", "--session", "s1", "--json"],
  ]);
  expect(notified).toBe(1);
  // The add failed after the remove: the repair is kept, marked removed, with the error.
  expect(view.repairs.vps).toMatchObject({ removed: true, busy: false, error: "host key changed" });
  expect((m.store.get("astrolabe.machines.reconnecting") as any).vps.removed).toBe(true);
  // A new menu (a new popup, or after a restart) still has the row: the state is shared, not the popup's.
  const reopened = m.withMachineState({}, [{ label: "This computer" }, { label: "Add machine" }], [null]);
  expect(reopened.map((i: any) => i.label)).toEqual(["This computer", "vps", "Connect failed: host key changed", "Add machine"]);
  // The machine is gone from the core, yet the menu keeps a row to finish it.
  const out = m.withMachineState(view, [{ label: "This computer" }, { label: "Add machine" }], [null]);
  expect(out.map((i: any) => [i.label, i.hint ?? ""])).toEqual([
    ["This computer", ""], ["vps", "removed"], ["Connect failed: host key changed", ""], ["Add machine", ""],
  ]);
  // Retrying skips the remove.
  calls.length = 0;
  await new Promise<void>((done) => out[2].action({ spawn: (b: any) => spawn(b).then(done) }));
  expect(calls).toEqual([["machine", "add", "me@vps; rm -rf ~", "--name", "vps", "--session", "s1", "--json"]]);
  expect(view.repairs.vps).toBeUndefined();
  // The menu file reaches hc for machine rm and add only, and runs no shell.
  const src = await readFile(new URL("../defaults/mods/sheet-side/machines-fork.js", import.meta.url), "utf8");
  expect(src).not.toMatch(/\bexec\w*\(|\brun\(|hc send|"send"/);
  expect([...src.matchAll(/\["machine", "([a-z]+)"/g)].map((x) => x[1]).sort()).toEqual(["add", "rm"]);
});

// FORK(astrolabe-doc): the Doc pane's rules and its reach (CAM-2389).
const docModule = () => import(new URL("../defaults/mods/astrolabe-doc/doc.js", import.meta.url).href);

test("astrolabe-doc: the outline lists headings with offsets, skipping front matter and fenced code", async () => {
  const { outline } = await docModule();
  const md = "---\ntitle: x\n---\n# Fix the refresh race\n\n## Problem\n```sh\n# not a heading\n```\n## [Steps](a.md) ##\n~~~\n## nor this\n~~~\n### Risks";
  const heads = outline(md);
  expect(heads.map((h: any) => [h.level, h.text])).toEqual([[1, "Fix the refresh race"], [2, "Problem"], [2, "Steps"], [3, "Risks"]]);
  expect(md.slice(heads[0].offset).startsWith("# Fix")).toBe(true);
  expect(md.slice(heads[3].offset).startsWith("### Risks")).toBe(true);
});

test("astrolabe-doc: wikilinks become links the pane catches, outside code; embeds stay", async () => {
  const { withWikilinks, linkTarget } = await docModule();
  expect(withWikilinks("See [[session-tokens]] and [[ADR-014 token storage|ADR-014]].")).toBe("See [session-tokens](<wikilink:session-tokens>) and [ADR-014](<wikilink:ADR-014%20token%20storage>).");
  expect(withWikilinks("`[[code]]` ![[pic.png]] [[note#Part]]")).toBe("`[[code]]` ![[pic.png]] [note](<wikilink:note>)");
  expect(withWikilinks("```\n[[fenced]]\n```")).toBe("```\n[[fenced]]\n```");
  expect(linkTarget("wikilink:ADR-014%20token%20storage", "/v/plans/a.md")).toEqual({ note: "ADR-014 token storage" });
});

test("astrolabe-doc: a link opens a markdown note here, a web address outside, and nothing else", async () => {
  const { linkTarget, noteFile } = await docModule();
  const file = "/vault/plans/auth-fix.md";
  expect(linkTarget("session-tokens.md", file)).toEqual({ file: "/vault/plans/session-tokens.md" });
  expect(linkTarget("../adr/ADR-014.md#why", file)).toEqual({ file: "/vault/adr/ADR-014.md" });
  expect(linkTarget("file:///vault/x%20y.md", file)).toEqual({ file: "/vault/x y.md" });
  expect(linkTarget("https://example.com/a", file)).toEqual({ url: "https://example.com/a" });
  for (const bad of ["javascript:alert(1)", "mailto:a@b", "notes.txt", "", "wikilink:../../etc/passwd", "wikilink:%E0%A4%A", "data:text/plain,x.md"]) expect(`${bad}: ${JSON.stringify(linkTarget(bad, file))}`).toBe(`${bad}: null`);
  // A note name is a whole file name: no folder, no pattern.
  expect(noteFile("ADR-014 token storage")).toBe("ADR-014 token storage.md");
  expect(noteFile("sub/thing.md")).toBe("thing.md");
});

test("astrolabe-doc: the root is the nearest vault, else the project folder, else the file's folder", async () => {
  const { vaultRoot, upFrom, shown } = await docModule();
  expect(vaultRoot("/h/Work/plans/a.md", ["/h/Work", "/h"], "/h/code")).toEqual({ root: "/h/Work", vault: "Work" });
  expect(vaultRoot("/h/code/app/plans/a.md", [], "/h/code/app")).toEqual({ root: "/h/code/app", vault: null });
  expect(vaultRoot("/tmp/x/a.md", [], "/h/code/app")).toEqual({ root: "/tmp/x", vault: null });
  expect(upFrom("/h/me/v/plans/a.md", "/h/me")).toEqual(["/h/me/v/plans", "/h/me/v", "/h/me"]);
  expect(upFrom("/a/b.md", null)).toEqual(["/a", "/"]);
  expect(shown("/h/Work/plans/a.md", "/h/Work")).toBe("plans/a.md");
  expect(shown("/elsewhere/a.md", "/h/Work")).toBe("/elsewhere/a.md");
  const { tilde } = await docModule();
  expect(tilde("/h/me/Work", "/h/me")).toBe("~/Work");
  expect(tilde("/h/me", "/h/me/")).toBe("~");
  expect(tilde("/h/meow", "/h/me")).toBe("/h/meow");
});

test("astrolabe-doc: text goes to the agent only while it waits for a message", async () => {
  const { sendRefusal, agentOf } = await docModule();
  const agent = (status: string, reason: string | null = null) => agentOf([{ address: "t7", tab_name: "auth-fix", pane_name: null, status, reason, program: { name: "Claude Code" } }], "t7");
  expect(sendRefusal(agent("idle"))).toBeNull();
  expect(sendRefusal(agent("done"))).toBeNull();
  // A prompt on screen, or one that may come mid-turn: the Enter would answer it.
  expect(sendRefusal(agent("blocked"))).toContain("waiting on a prompt");
  expect(sendRefusal(agent("idle", "permission"))).toContain("waiting on a prompt");
  expect(sendRefusal(agent("working"))).toContain("is working");
  expect(sendRefusal(agent("unknown"))).toContain("isn't ready");
  expect(sendRefusal(null)).toContain("has ended");
  expect(agentOf([], "t7")).toBeNull();
  expect(agent("idle")?.name).toBe("auth-fix");
  // A numbered tab is no name: the terminal title stands in.
  expect(agentOf([{ address: "t1", tab_name: "3", pane_name: null, title: "Review", status: "idle", program: { name: "Claude Code" } }], "t1").name).toBe("Review");
});

test("astrolabe-doc: a send needs the same agent in the same state as at the click", async () => {
  const { sameAgent, agentOf } = await docModule();
  const a = (over: Record<string, unknown> = {}) => agentOf([{ address: "t7", tab_name: "x", status: "idle", app: "claude-code", since: 5, ...over }], "t7");
  expect(sameAgent(a(), a())).toBe(true);
  expect(sameAgent(a(), a({ since: 6 }))).toBe(false);
  expect(sameAgent(a(), a({ app: "pi" }))).toBe(false);
  expect(sameAgent(a(), a({ status: "done" }))).toBe(false);
  expect(sameAgent(a(), null)).toBe(false);
});

test("astrolabe-doc: a message drops control bytes and invisible marks; containment is by whole folder", async () => {
  const { clean, commentMessage, approveMessage, inside } = await docModule();
  expect(clean("a\u001b[201~\r!rm\u0007 b\u202ec\u200bd\u0085e\n\tf")).toBe("a[201~!rm bcde\n\tf");
  expect(commentMessage("p\u001b.md", "x\u001b", "y\r")).toBe("Comment on p.md:\n> x\n\ny");
  expect(approveMessage("plans/\u001b[201~a.md")).toBe("Plan approved: plans/[201~a.md. Go ahead.");
  expect(clean("a\u{E0041}\u{E007F}b\u00adc\u3164d")).toBe("abcd");
  expect(inside("/v/a.md", "/v")).toBe(true);
  expect(inside("/v", "/v")).toBe(true);
  expect(inside("/vault2/a.md", "/v")).toBe(false);
  expect(inside("/etc/passwd", "/v")).toBe(false);
  expect(inside("", "/v")).toBe(false);
});

test("astrolabe-doc: a comment quotes the highlight; Approve plan is a plain message; plans are found by place or front matter", async () => {
  const { commentMessage, approveMessage, isPlan, tabAgent } = await docModule();
  expect(commentMessage("plans/auth-fix.md", "Cover the logout path.", " Step 3 first. ")).toBe("Comment on plans/auth-fix.md:\n> Cover the logout path.\n\nStep 3 first.");
  expect(commentMessage("a.md", "one\ntwo", "x")).toBe("Comment on a.md:\n> one\n> two\n\nx");
  expect(commentMessage("a.md", null, "x")).toBe("Comment on a.md:\n\nx");
  expect(commentMessage("a.md", "quote", "   ")).toBeNull();
  expect(approveMessage("plans/a.md")).toBe("Plan approved: plans/a.md. Go ahead.");
  expect(isPlan("/r/plans/a.md", "")).toBe(true);
  expect(isPlan("/r/docs/2026-12-04-plan-auth.md", "")).toBe(true);
  expect(isPlan("/r/docs/a.md", "---\ntype: plan\n---\n# A")).toBe(true);
  expect(isPlan("/r/docs/planet.md", "# A")).toBe(false);
  expect(tabAgent([{ address: "t1", tab: "a" }, { address: "t2", tab: "a", focused: true }, { address: "t3", tab: "b" }], "a")).toBe("t2");
  expect(tabAgent([], "a")).toBeNull();
});

test("astrolabe-doc: a bare pane lists markdown files newest first", async () => {
  const { recentDocs } = await docModule();
  expect(recentDocs("10.5 /r/a.md\n2000 /r/b c.markdown\n3 /r/x.txt\njunk\n")).toEqual([{ time: 2000, file: "/r/b c.markdown" }, { time: 10.5, file: "/r/a.md" }]);
});

// The Doc pane may type into an agent's terminal, so its reach is an allowlist: `hc send` only
// (never `hc keys`, which presses keys on a prompt), behind sendRefusal, and no approval command.
// The plan gate's rules (CAM-3220, CAM-3221): the strip, the answer's fields, and what changed.
const planModule = () => import(new URL("../defaults/mods/astrolabe-doc/plan.js", import.meta.url).href);

test("astrolabe-doc plan: line changes pair removed lines with added ones and count each run once", async () => {
  const { lineChanges, foldSame } = await planModule();
  const v1 = "# Retry\n1. three times\n2. log\n3. two writes\n\nOut of scope";
  const v2 = "# Retry\n1. once\n2. log\n3. first write\n4. trouble pane\n\nOut of scope";
  const r = lineChanges(v1, v2);
  expect(r.marks).toEqual(["same", "changed", "same", "changed", "added", "same", "same"]);
  expect(r.changes).toBe(2);
  expect(r.rows.filter((x: any) => x.kind !== "same")).toEqual([
    { kind: "changed", before: "1. three times", after: "1. once" },
    { kind: "changed", before: "3. two writes", after: "3. first write" },
    { kind: "added", before: null, after: "4. trouble pane" },
  ]);
  // Trailing spaces and a final newline are no change; indentation is (a step moved under
  // another); a removed tail is a removed row; CRLF reads as LF.
  expect(lineChanges("a\nb", "a\nb  \n").changes).toBe(0);
  expect(lineChanges("a\nb\n", "a\nb").rows.length).toBe(2);
  expect(lineChanges("1. a\n2. b", "1. a\n   2. b").marks).toEqual(["same", "changed"]);
  expect(lineChanges("a\nb", "a").rows.at(-1)).toEqual({ kind: "removed", before: "b", after: null });
  expect(lineChanges("a\r\nb", "a\nb").changes).toBe(0);
  // A first version: every line is new. Nothing at all: no rows.
  expect(lineChanges("", "x\ny")).toMatchObject({ marks: ["added", "added"], changes: 1 });
  expect(lineChanges(null, null)).toEqual({ marks: [], rows: [], changes: 0, tooBig: false });
  // Only blank lines moved: rows show it, the count doesn't.
  expect(lineChanges("a\nb", "a\n\nb").changes).toBe(0);
  // Too long to compare: no marks rather than a slow pane.
  const big = Array.from({ length: 2001 }, (_, i) => String(i)).join("\n");
  expect(lineChanges(big, "x")).toEqual({ marks: ["same"], rows: [], changes: 0, tooBig: true });
  // The longest plan it compares, one line edited in the middle, stays quick.
  const long = Array.from({ length: 2000 }, (_, i) => `step ${i}`);
  const edited = long.map((l, i) => (i % 500 === 250 ? l + " (edited)" : l));
  const t0 = performance.now();
  expect(lineChanges(long.join("\n"), edited.join("\n")).changes).toBe(4);
  expect(performance.now() - t0).toBeLessThan(1500);
  // So does one rewritten whole; one where every line repeats is said to be too long.
  expect(lineChanges(long.join("\n"), long.map((l) => `new ${l}`).join("\n")).changes).toBe(1);
  const repeats = (n: number) => Array.from({ length: 1000 }, (_, i) => `row ${i % n}`).join("\n");
  expect(lineChanges(repeats(7), repeats(9)).tooBig).toBe(true);
  // Long same runs fold, keeping one line of context next to a change.
  const rows = lineChanges("1\n2\n3\n4\n5\nx\n6\n7\n8\n9", "1\n2\n3\n4\n5\ny\n6\n7\n8\n9").rows;
  expect(foldSame(rows).map((x: any) => x.kind === "fold" ? `fold ${x.count}` : x.kind)).toEqual(["fold 4", "same", "changed", "same", "fold 3"]);
  expect(foldSame(lineChanges("a\nb", "a\nc").rows).map((x: any) => x.kind)).toEqual(["same", "changed"]);
});

test("astrolabe-doc plan: an answer keeps notes with text, cut to the bridge's limits", async () => {
  const { answerFields, QUOTE_MAX, NOTE_MAX, NOTES_MAX } = await planModule();
  expect([QUOTE_MAX, NOTE_MAX, NOTES_MAX]).toEqual([400, 2000, 50]);
  expect(answerFields("approve", [{ quote: "q", text: "t" }])).toEqual({ choice: "approve" });
  // The word joiners an untrusted file is drawn with are not part of the quote.
  expect(answerFields("approve_notes", [{ quote: " three\u2060 times ", text: " Once. " }, { quote: "x", text: "  " }, { text: "General." }]))
    .toEqual({ choice: "approve_notes", notes: [{ quote: "three times", text: "Once." }, { text: "General." }] });
  expect(answerFields("approve_notes", [])).toEqual({ choice: "approve" });
  expect(answerFields("feedback")).toEqual({ choice: "feedback" });
  expect(answerFields("feedback", [{ text: "Smaller steps." }])).toEqual({ choice: "feedback", notes: [{ text: "Smaller steps." }] });
  // Cut to the bridge's limits by characters, never inside an emoji.
  const one = answerFields("feedback", [{ quote: "q".repeat(500), text: "a".repeat(1999) + "😀😀" }]).notes[0];
  expect([one.quote.length, Array.from(one.text).length, one.text.endsWith("😀")]).toEqual([400, 2000, true]);
  // At most 50 notes, and never past the app's 64 KiB answer: the last ones are left out.
  expect(answerFields("feedback", Array.from({ length: 60 }, () => ({ text: "short" }))).notes.length).toBe(50);
  const big = answerFields("feedback", Array.from({ length: 50 }, () => ({ quote: "é".repeat(400), text: "é".repeat(2000) }))).notes;
  expect(big.length).toBeLessThan(50);
  expect(new TextEncoder().encode(JSON.stringify(big)).length).toBeLessThanOrEqual(60000);
  // Characters the person never saw (tag text, bidi marks, controls) don't go back as their words.
  expect(answerFields("feedback", [{ quote: "ok\u{E0041}\u202Eevil\u200B", text: "line\u0007\nnext\tend\rlast" }]).notes)
    .toEqual([{ quote: "okevil", text: "line\nnext\tend\nlast" }]);
  expect(answerFields("resume")).toBeNull();
  expect(answerFields("approve_notes", [{ quote: 3, text: null }, null, "x"])).toEqual({ choice: "approve" });
  expect(answerFields("feedback", null)).toEqual({ choice: "feedback" });
});

test("astrolabe-doc plan: the strip names each state, and only an open plan takes an answer", async () => {
  const { reviewStrip, canAnswer, noteFate } = await planModule();
  expect(reviewStrip("open", { minutes: 4 })).toEqual({ level: "wait", title: "Waiting for your answer", detail: "4m" });
  expect([90, 60 * 50].map((minutes) => reviewStrip("open", { minutes }).detail)).toEqual(["1h", "2d"]);
  expect(reviewStrip("open", { minutes: 0.2 }).detail).toBe("just now");
  expect(reviewStrip("open", { changes: 3 })).toEqual({ level: "wait", title: "Revised plan", detail: "3 changes since you read it · just now" });
  expect(reviewStrip("open", { changes: 1, minutes: 3 }).detail).toBe("1 change since you read it · 3m");
  expect(reviewStrip("open", { changes: 0 }).detail).toBe("nothing changed since you read it · just now");
  expect(reviewStrip("answered", { notes: 2, choice: "approve" }).title).toBe("Approved · 2 notes");
  expect(reviewStrip("answered", { choice: "feedback" }).title).toBe("Feedback sent");
  expect(reviewStrip("answered").title).toBe("Answered"); // from another pane
  for (const s of ["superseded", "orphaned", "expired", "closed", "stuck", "refused", "gone", "delivered"]) expect(`${s}: ${Boolean(reviewStrip(s)?.title)}`).toBe(`${s}: true`);
  expect(reviewStrip(null)).toBeNull();
  expect(["open", "answered", "superseded", "expired"].filter(canAnswer)).toEqual(["open"]);
  expect(noteFate({ quote: "Three  times" }, "wrap three times with backoff")).toBe("still there");
  expect(noteFate({ quote: "three times" }, "retry once")).toBe("changed");
  expect(noteFate({ text: "general" }, "x")).toBe("general");
  expect(noteFate({ quote: "three\u2060 times" }, "three times")).toBe("still there");
  expect(noteFate({ quote: "\u200b" }, "abc")).toBe("general");
  expect(reviewStrip("open", { minutes: NaN }).detail).toBe("just now");
});

test("astrolabe-doc: the pane uses only its allowed imports, commands and hc verbs", async () => {
  const read = (p: string) => readFile(new URL("../defaults/mods/astrolabe-doc/" + p, import.meta.url), "utf8");
  const code = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const files: Record<string, string> = {};
  for (const f of ["main.js", "doc.js", "fold.js", "link.js", "html.js", "look.js", "phrases.js", "picks.js", "plan.js", "review.js", "versions.js"]) files[f] = code(await read(f));
  files["times.js"] = code(await readFile(new URL("../defaults/shared/times.js", import.meta.url), "utf8"));
  const imports = (src: string) => [...src.matchAll(/import\s*\{([^}]*)\}\s*from\s*"([^"]+)"/g)].map((m) => [m[2], m[1].split(",").map((x) => x.trim()).filter(Boolean)]);
  expect(imports(files["doc.js"])).toEqual([]);
  expect(imports(files["fold.js"])).toEqual([]);
  expect(imports(files["picks.js"])).toEqual([["./fold.js", ["paragraphs", "sentenceEnds"]]]);
  expect(imports(files["html.js"])).toEqual([]);
  expect(imports(files["look.js"])).toEqual([["./doc.js", ["isDark"]]]);
  expect(imports(files["phrases.js"])).toEqual([]);
  expect(imports(files["plan.js"])).toEqual([["astrolabe/times.js", ["age"]]]);
  expect(imports(files["times.js"])).toEqual([]);
  expect(Object.fromEntries(imports(files["link.js"]))).toEqual({ herdr: ["run"] });
  // The app's script engine has no TextEncoder: a call throws, and the click does nothing.
  for (const [f, s] of Object.entries(files)) expect(`${f}: ${s.includes("TextEncoder")}`).toBe(`${f}: false`);
  const { byteLength } = await planModule();
  for (const s of ["", "plain", "é—“q”", "😀 ok", "\ud83d"]) expect(byteLength(s)).toBe(new TextEncoder().encode(s).length);
  // review.js answers only through reviewAnswer: it runs no command and types into no terminal.
  expect(Object.fromEntries(imports(files["review.js"])).herdr.sort()).toEqual(["appHome", "readTextFile", "reviewAnswer", "reviewFile", "reviewItems", "terminals", "writeTextFile"]);
  expect(imports(files["versions.js"])).toEqual([["./plan.js", ["lineChanges"]]]);
  const herdr = Object.fromEntries(imports(files["main.js"])).herdr;
  expect(herdr.sort()).toEqual(["agents", "appHome", "checking", "copyShown", "exec", "hc", "home", "mermaidSvg", "props", "readTextFile", "run", "setShared", "settings", "shared", "spaces", "terminals", "theme", "watchFolder", "writeTextFile"]);
  const runs = Object.entries(files).flatMap(([f, s]) => [...s.matchAll(/\brun\(\s*"([^"]+)"/g)].map((m) => `${f}:${m[1]}`));
  expect(runs.sort()).toEqual(["link.js:pane.split", "main.js:browser.open", "main.js:pane.split"]);
  expect(files["main.js"].match(/\bhc\(/g)?.length).toBe(1);
  expect(files["main.js"]).toContain('hc(["send", agent.terminal, message])');
  for (const [f, s] of Object.entries(files)) for (const banned of ['"keys"', "send_key", "approval", "terminal.paste"]) expect(`${f}: ${s.includes(banned)}`).toBe(`${f}: false`);
  // The send sits behind the refusal, checked again inside the task.
  const deliver = files["main.js"].slice(files["main.js"].indexOf("deliver(message"), files["main.js"].indexOf("send(cx) {"));
  const at = (needle: string) => { const i = deliver.indexOf(needle); expect(`${needle}: ${i > -1}`).toBe(`${needle}: true`); return i; };
  const send = at('hc(["send"');
  expect(at("if (refusal)")).toBeLessThan(send);
  expect(at("sendRefusal(now)")).toBeLessThan(send);
  expect(at("sameAgent(agent, now)")).toBeLessThan(send);
  expect(at("if (again)")).toBeLessThan(send);
});

test("astrolabe-doc: only the astrolabe layout routes markdown clicks to the Doc pane", async () => {
  const layouts = ["astrolabe", "main", "terminals", "win98"];
  for (const name of layouts) {
    let json: any;
    try { json = JSON.parse(await readFile(new URL(`../defaults/layouts/${name}.json`, import.meta.url), "utf8")); } catch { continue; }
    expect(`${name}: ${JSON.stringify(json.link_handlers ?? [])}`).toBe(`${name}: ${name === "astrolabe" ? '["astrolabe-doc","browser-links"]' : "[]"}`);
  }
  const manifest = JSON.parse(await readFile(new URL("../defaults/mods/astrolabe-doc/mod.json", import.meta.url), "utf8"));
  expect(manifest.link_handlers).toEqual([{ kind: "file", pattern: "(?i)\\.(md|markdown)$" }]);
});

test("astrolabe-doc: a click on a local markdown path splits a Doc pane beside its agent; anything else passes", async () => {
  const source = (await readFile(new URL("../defaults/mods/astrolabe-doc/link.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/export function/g, "function");
  const calls: any[] = [];
  const { handleLink } = new Function("run", `${source}; return { handleLink };`)((command: string, args: unknown) => calls.push({ command, args }));
  const src = { terminal: "t7", machine: null, cwd: "/repo", pane: "p7", tab: "tab1", space: "s1" };
  expect(handleLink({ link: { kind: "file", raw: "plans/a.md", path: "/repo/plans/a.md" }, source: src })).toBe("handled");
  expect(calls).toEqual([{ command: "pane.split", args: { direction: "right", pane: "p7", mod: "astrolabe-doc", props: { file: "/repo/plans/a.md", agent: "t7", folder: "/repo", on: null } } }]);
  expect(handleLink({ link: { kind: "file", raw: "x.md", path: null }, source: src })).toBe("pass");
  expect(handleLink({ link: { kind: "url", raw: "https://a", url: "https://a" }, source: src })).toBe("pass");
  expect(handleLink({ link: { kind: "file", raw: "x.md", path: "/x.md" }, source: { ...src, pane: null } })).toBe("pass");
  expect(calls.length).toBe(1);
});

test("astrolabe-doc: Read lifts front matter into chips, titles callouts and marks ==highlights==", async () => {
  const { forReading, MAX_PROPS } = await docModule();
  const doc = ["---", "status: in progress", 'date: "2026-12-11"', "tags:", "  - a", "---", "# T", "", "> [!warning]- Mind the gap", "> body", "",
    "> [!tip]", "", "a ==hot== b `==code==` c ==", "```", "==fence==", "> [!note] in code", "```"].join("\n");
  const r = forReading(doc);
  expect(r.props).toEqual([{ key: "status", value: "in progress" }, { key: "date", value: "2026-12-11" }]);
  expect(r.text.split("\n")).toEqual(["# T", "", "> **Warning: Mind the gap**", ">", "> body", "", "> **Tip**", ">", "",
    "a <mark>hot</mark> b `==code==` c ==", "```", "==fence==", "> [!note] in code", "```"]);
  // No front matter, or an unclosed one, is left alone; the chips stop at the cap.
  expect(forReading("---\nx: 1").props).toEqual([]);
  expect(forReading("---\nx: 1").text).toBe("---\nx: 1");
  const many = ["---", ...Array.from({ length: MAX_PROPS + 3 }, (_v, i) => `k${i}: v`), "---"].join("\n");
  expect(forReading(many).props.length).toBe(MAX_PROPS);
  expect(forReading("---\nlong: " + "x".repeat(80) + "\n---").props[0].value.length).toBe(60);
  // Addresses, indented code and CRLF files.
  expect(forReading("[l](http://a?x==1&y==2) ==m==").text).toBe("[l](http://a?x==1&y==2) <mark>m</mark>");
  expect(forReading("    code ==y==").text).toBe("    code ==y==");
  expect(forReading("---\r\nk: v\r\n---\r\n# T").props).toEqual([{ key: "k", value: "v" }]);
});

test("astrolabe-doc: Read swaps mermaid blocks for their drawings, and says why one didn't draw", async () => {
  const { mermaidBlocks, withDiagrams, withoutDiagrams, svgDataUrl, diagramColors, DIAGRAM_ALT } = await docModule();
  const doc = ["# T", "```mermaid", "flowchart TD", "  A --> B", "```", "", "````md", "```mermaid", "inside", "```", "````", "", "~~~ Mermaid", "bad", "~~~", "```mermaid", "```"].join("\n");
  // Only top-level mermaid fences with text count; one inside another fence is its text.
  expect(mermaidBlocks(doc)).toEqual(["flowchart TD\n  A --> B", "bad"]);
  const url = svgDataUrl("<svg a='(1)'>x!*</svg>");
  expect(url).toBe("data:image/svg+xml;utf8,%3Csvg%20a%3D%27%281%29%27%3Ex%21%2A%3C%2Fsvg%3E");
  const drawn = (s) => (s === "bad" ? { error: "unknown *header*\nat line 1." } : s.startsWith("flowchart") ? { url } : null);
  const out = withDiagrams(doc, drawn).split("\n");
  expect(out.slice(0, 2)).toEqual(["# T", `![${DIAGRAM_ALT}](${url})`]);
  expect(out.slice(3, 9)).toEqual(["````md", "```mermaid", "inside", "```", "````", ""]);
  expect(out.slice(9)).toEqual(["~~~ Mermaid", "bad", "~~~", "", "*Diagram didn't draw: unknown \\*header\\*. Showing the text.*", "```mermaid", "```"]);
  // Not drawn yet: the text stays.
  expect(withDiagrams(doc, () => null)).toBe(doc);
  // A copied part gets its diagram text back; an image the pane didn't draw is left as is.
  expect(withoutDiagrams(`a\n![${DIAGRAM_ALT}](${url})\n![x](${url})`, (u) => (u === url ? "flowchart TD\n  A --> B" : null)))
    .toBe(`a\n\`\`\`mermaid\nflowchart TD\n  A --> B\n\`\`\`\n![x](${url})`);
  expect(diagramColors({ surface: "#1f2020", raised: "#343843", accent: "#dbbb6f", dim: "#b3ada3", foreground: "#eee" }, "Inter"))
    .toEqual({ dark: true, fill: "#343843", border: "#dbbb6f", line: "#b3ada3", text: "#eee", background: "#1f2020", font: "Inter" });
  expect(diagramColors({ surface: "#fafafa" }).dark).toBe(false);
});

test("astrolabe-doc: code colors start on, and come from the half of the theme that reads on the page", async () => {
  const { lookOf, codeColors } = await import(new URL("../defaults/mods/astrolabe-doc/look.js", import.meta.url).href);
  for (const odd of [undefined, null, "off", 3, {}, { code: "no" }]) expect(lookOf(odd).code).toBe(true);
  expect(lookOf({ code: false }).code).toBe(false);
  const ansi = Object.fromEntries(Array.from({ length: 16 }, (_, i) => [`ansi${i}`, `#0000${i.toString(16).padStart(2, "0")}`]));
  const of = (surface: string) => Object.fromEntries(codeColors({ ...ansi, surface, dim: "#dddddd", muted: "#cccccc" }));
  expect(of("#313540")).toMatchObject({ comment: "#dddddd", keyword: "#00000d", string: "#00000a" });
  expect(of("#f5ead0")).toMatchObject({ comment: "#dddddd", keyword: "#000005", string: "#000002" });
  // A theme that names no such color leaves it to the app rather than passing nothing.
  expect(codeColors({ surface: "#000000" })).toEqual([]);
});

test("astrolabe-doc: word colors start off; a kind pressed while off shows alone, and the last one out turns them off", async () => {
  const { KINDS, lookOf, toggleKind, wordColors } = await import(new URL("../defaults/mods/astrolabe-doc/look.js", import.meta.url).href);
  const all = KINDS.map(([kind]: string[]) => kind);
  for (const odd of [undefined, null, 3, {}, { words: "yes", kinds: "noun" }]) expect(lookOf(odd)).toMatchObject({ words: false, kinds: all, stock: false, code: true });
  expect(lookOf({ words: true, kinds: ["adverb", "pronoun", 3, "noun"] })).toMatchObject({ words: true, kinds: ["noun", "adverb"], stock: false, code: true });
  let look = toggleKind(lookOf(null), "verb");
  expect(look).toMatchObject({ words: true, kinds: ["verb"], stock: false, code: true });
  look = toggleKind(look, "noun");
  expect(look.kinds).toEqual(["verb", "noun"]);
  look = toggleKind(toggleKind(look, "verb"), "noun");
  expect(look).toMatchObject({ words: false, kinds: all, stock: false, code: true });
  expect(wordColors({ surface: "#313540" })[1]).toEqual(["verb", "Verbs", "#00c8f9"]);
  expect(wordColors({ surface: "#f5ead0" })[1]).toEqual(["verb", "Verbs", "#0077a5"]);
});

test("astrolabe-doc: the text size steps through its sizes, stops at the ends and resets", async () => {
  const { BODY, SIZES, answered, lookOf, sizeCommand, stepSize } = await import(new URL("../defaults/mods/astrolabe-doc/look.js", import.meta.url).href);
  for (const odd of [undefined, {}, { size: "15" }, { size: 17 }, { size: 400 }]) expect(lookOf(odd).size).toBe(BODY);
  expect(lookOf({ size: 16 }).size).toBe(16);
  const walk = (by: number) => { const sizes = []; for (let look = lookOf({ stock: true }); look; look = stepSize(look, by)) { expect(look.stock).toBe(true); sizes.push(look.size); } return sizes; };
  expect(walk(1)).toEqual(SIZES.filter((s: number) => s >= BODY));
  expect(walk(-1)).toEqual([13, 12, 11]);
  const press = (size: number, command: string) => sizeCommand(lookOf({ size }), command)?.size ?? null;
  expect(["bigger-text", "smaller-text", "reset-text-size", "focus"].map((c) => press(16, c))).toEqual([18, 15, 13, null]);
  expect([press(22, "bigger-text"), press(11, "smaller-text"), press(13, "reset-text-size")]).toEqual([null, null, null]);
  // Two panes hear each press: one acts, and goes on acting while the key is held.
  expect(answered(null, "a", 1000)).toBe(false);
  expect(answered({ by: "a", at: 1000 }, "b", 1001)).toBe(true);
  expect(answered({ by: "a", at: 1000 }, "a", 1030)).toBe(false);
  expect(answered({ by: "a", at: 1000 }, "b", 1500)).toBe(false);
  expect(answered({ by: "a", at: 9000 }, "b", 1000)).toBe(false);
});

test("astrolabe-doc: the styles are whole looks, and Customize changes one thing at a time", async () => {
  const { OPTIONS, SIZES, STYLES, columnWidth, lookOf, styleOf, textBox, textParts } = await import(new URL("../defaults/mods/astrolabe-doc/look.js", import.meta.url).href);
  const t = { accent: "#aa0000", border: "#222222", dim: "#333333", hover: "#ffffff0e" };
  expect(styleOf(lookOf(undefined))).toBe("Standard");
  for (const [name, style] of Object.entries(STYLES) as [string, any][]) {
    // Every value of a style is one the menu offers, so it survives being saved and read back.
    expect(styleOf(lookOf({ ...style, stock: true }))).toBe(name);
    expect(Object.keys(style).sort()).toEqual(["size", ...OPTIONS.map(([field]: any) => field)].sort());
    expect(SIZES).toContain(style.size);
  }
  expect(styleOf(lookOf({ ...STYLES.Book, quote: "Filled" }))).toBe(null);
  expect(lookOf({ font: "Comic Sans", line: 3, table: null })).toEqual(lookOf({}));
  // Standard asks for nothing the app doesn't already do.
  const standard = lookOf({});
  expect(textParts(standard, t)).toEqual([["code", "size", 13], ["paragraph", "gap", 0.75]]);
  expect(textParts(lookOf({ size: 16 }), t)).toEqual([["code", "size", 16], ["paragraph", "gap", 0.75 * 16 / 13]]);
  expect([textBox(standard, "Mono"), columnWidth(standard)]).toEqual([{ family: null, line: null }, 680]);
  const strong = textParts(lookOf(STYLES.Strong), t);
  expect(strong).toContainEqual(["quote", "fill", "#ffffff0e"]);
  expect(strong).toContainEqual(["heading1", "size", 30.1]);
  expect(strong).toContainEqual(["heading", "color", "#aa0000"]);
  expect(strong).toContainEqual(["table", "lines", "#333333"]);
  // A theme that keeps its accent for "needs you" names a hue for the rest.
  expect(textParts(lookOf(STYLES.Strong), { ...t, hue2: "#b9a0e8" })).toContainEqual(["heading", "color", "#b9a0e8"]);
  expect(textParts(lookOf({ hstyle: "Line" }), t)).toContainEqual(["heading2", "line", "#222222"]);
  expect(textBox(lookOf({ font: "Mono", line: "Loose" }), "JetBrains Mono")).toEqual({ family: "JetBrains Mono", line: 1.85 });
  expect(["Narrow", "Normal", "Full"].map((width) => columnWidth(lookOf({ width })))).toEqual([544, 680, null]);
});

test("astrolabe-doc: chat gets the look worked out, in theme color names, unless it is off or Standard", async () => {
  const { CHAT_KEY, STYLES, chatText, lookOf } = await import(new URL("../defaults/mods/astrolabe-doc/look.js", import.meta.url).href);
  expect(lookOf({}).chat).toBe(true);
  expect(chatText(lookOf({}), "Mono")).toBe(null);
  expect(chatText(lookOf({ ...STYLES.Strong, chat: false }), "Mono")).toBe(null);
  const strong = chatText(lookOf(STYLES.Strong), "Mono");
  expect(strong).toMatchObject({ size: 14, family: null, line: null });
  expect(strong.parts.filter(([, , v]: any) => typeof v === "string")).toEqual([["heading", "color", "tint"], ["table", "lines", "dim"], ["list", "color", "tint"], ["quote", "fill", "hover"], ["quote", "bar", "tint"]]);
  // The native view and the mod that hosts it read the same key.
  for (const f of ["src/fork/text_look.rs", "defaults/mods/astrolabe-session/main.js"]) expect(await readFile(new URL(`../${f}`, import.meta.url), "utf8")).toContain(`"${CHAT_KEY}"`);
  // A look picked before chat could follow it reaches chat when a Doc pane opens, not only on the next pick.
  expect(await readFile(new URL("../defaults/mods/astrolabe-doc/main.js", import.meta.url), "utf8")).toContain("this.tellChat(this.look());");
});

test("astrolabe-doc: stock phrases start off, and the list is clean", async () => {
  const at = (f: string) => new URL(`../defaults/mods/astrolabe-doc/${f}`, import.meta.url).href;
  const { lookOf } = await import(at("look.js"));
  expect([undefined, {}, { stock: "yes" }, { stock: true }].map((v) => lookOf(v).stock)).toEqual([false, false, false, true]);
  const lines = (await import(at("phrases.js"))).STOCK_PHRASES.split("\n");
  expect(lines.length).toBeGreaterThan(50);
  expect(lines).toEqual([...new Set(lines)].sort());
  // One word alone would flag its plain sense too, unless it is a compound.
  for (const line of lines) expect(line).toMatch(/^[a-z][a-z']*([ -][a-z']+)+$/);
});

test("astrolabe-doc: copied HTML keeps only the pane’s own diagram drawings as inline SVG images", async () => {
  const { toHtml, inline } = await import(new URL("../defaults/mods/astrolabe-doc/html.js", import.meta.url).href);
  const svg = "data:image/svg+xml;utf8,%3Csvg%2F%3E";
  const mine = (u: string) => u === svg;
  expect(toHtml(`![d](${svg})`, mine)).toBe(`<p><img src="${svg}" alt="d"></p>`);
  // A data image the doc wrote itself, any other data address, and any data image outside a
  // conversion that names drawings, are no image and no link: only text is kept.
  for (const other of ["data:image/svg+xml;utf8,%3Csvg%20x%2F%3E", "data:image/png;base64,AAAA", "data:text/html,x"]) expect(toHtml(`![d](${other})`, mine)).not.toContain("data:");
  expect(inline(`![d](${svg})`)).not.toContain("data:");
});

test("astrolabe-doc: Copy as HTML turns the doc into safe HTML", async () => {
  const { toHtml, inline } = await import(new URL("../defaults/mods/astrolabe-doc/html.js", import.meta.url).href);
  const doc = ["---", "a: 1", "---", "# Plan *one*", "", "Some **bold**, _it_, ~~gone~~, ==hot== and `x<y`.", "next line", "",
    "- one", "  - nested", "- [x] done", "", "1. first", "2. second", "", "> [!warning] Careful", "> body", "",
    "| a | b |", "|---|:-:|", "| 1 | 2 |", "", "```js", "if (a < b) {}", "```", "", "---", "", "<script>alert(1)</script>",
    "[ok](https://x.dev/a?b=1&c=2) [bad](javascript:alert(1)) [[Note|shown]] ![i](img.png) https://auto.dev"].join("\n");
  expect(toHtml(doc).split("\n")).toEqual([
    "<h1>Plan <em>one</em></h1>",
    "<p>Some <strong>bold</strong>, <em>it</em>, <del>gone</del>, <mark>hot</mark> and <code>x&lt;y</code>.<br>",
    "next line</p>",
    "<ul><li>one<ul><li>nested</li></ul></li><li><input type=\"checkbox\" disabled checked> done</li></ul>",
    "<ol><li>first</li><li>second</li></ol>",
    "<blockquote><p><strong>Careful</strong></p>",
    "<p>body</p></blockquote>",
    "<table><thead><tr><th>a</th><th>b</th></tr></thead><tbody><tr><td>1</td><td>2</td></tr></tbody></table>",
    "<pre><code class=\"language-js\">if (a &lt; b) {}</code></pre>",
    "<hr>",
    "<p>&lt;script&gt;alert(1)&lt;/script&gt;<br>",
    "<a href=\"https://x.dev/a?b=1&amp;c=2\">ok</a> bad shown <img src=\"img.png\" alt=\"i\"> <a href=\"https://auto.dev\">https://auto.dev</a></p>",
  ]);
  expect(inline('a "q" & b')).toBe("a &quot;q&quot; &amp; b");
  // Emphasis never reaches inside an address or a tag; an image's alt can't open markup.
  expect(inline("[f](/p/__init__.py) and https://x.dev/__tests__/a")).toBe('<a href="/p/__init__.py">f</a> and <a href="https://x.dev/__tests__/a">https://x.dev/__tests__/a</a>');
  expect(inline("![ https://x/onerror=alert;// ](https://e.invalid/a.png)")).toBe('<img src="https://e.invalid/a.png" alt=" https://x/onerror=alert;// ">');
  expect(inline("it's")).toBe("it&#39;s");
  expect(toHtml("| a | b |\n|---|---|\n| `x|y` | c\\|d |")).toBe("<table><thead><tr><th>a</th><th>b</th></tr></thead><tbody><tr><td><code>x|y</code></td><td>c|d</td></tr></tbody></table>");
  expect(toHtml("")).toBe("");
});

test("astrolabe-doc: tabs open, come forward, cap at eight and close to a neighbor", async () => {
  const { placeTab, dropTab, MAX_TABS } = await docModule();
  expect(placeTab([], -1, "/a", "here")).toEqual({ tabs: ["/a"], active: 0 });
  expect(placeTab(["/a", "/b"], 0, "/c", "here")).toEqual({ tabs: ["/c", "/b"], active: 0 });
  expect(placeTab(["/a", "/b"], 0, "/c", "new")).toEqual({ tabs: ["/a", "/b", "/c"], active: 2 });
  expect(placeTab(["/a", "/b"], 0, "/b", "here")).toEqual({ tabs: ["/a", "/b"], active: 1 });
  const full = Array.from({ length: MAX_TABS }, (_v, i) => `/${i}`);
  expect(placeTab(full, 0, "/x", "new")).toEqual({ tabs: [...full.slice(1), "/x"], active: MAX_TABS - 1 });
  expect(placeTab(full, MAX_TABS - 1, "/x", "new").tabs.length).toBe(MAX_TABS);
  expect(dropTab(["/a", "/b", "/c"], 1, 1)).toEqual({ tabs: ["/a", "/c"], active: 1 });
  expect(dropTab(["/a", "/b", "/c"], 2, 2)).toEqual({ tabs: ["/a", "/b"], active: 1 });
  expect(dropTab(["/a", "/b", "/c"], 2, 0)).toEqual({ tabs: ["/b", "/c"], active: 1 });
  expect(dropTab(["/a", "/b", "/c"], 0, 2)).toEqual({ tabs: ["/a", "/b"], active: 0 });
  expect(dropTab(["/a"], 0, 0)).toEqual({ tabs: [], active: -1 });
  expect(dropTab(["/a"], 0, 3)).toEqual({ tabs: ["/a"], active: 0 });
});

test("astrolabe-doc: the session journal comes from the transcript label, sits first and is never capped away", async () => {
  const { journalsOf, withJournal, placeTab, MAX_TABS } = await docModule();
  const id = "0f8fad5b-d9cb-469f-a165-70867728950e";
  expect(journalsOf(`/Users/c/.claude/projects/-Users-c-repo/${id}.jsonl`, "/Users/c")).toEqual([`/Users/c/.local/state/cadence/sessions/${id}/journal.md`, `/Users/c/.claude/cadence/sessions/${id}/journal.md`]);
  expect(journalsOf(` /h/.claude/projects/x/${id}.jsonl\n`, "/h//")).toEqual([`/h/.local/state/cadence/sessions/${id}/journal.md`, `/h/.claude/cadence/sessions/${id}/journal.md`]);
  // A home that is not a plain absolute path leaves only today's path.
  const long = "/" + "a".repeat(1024);
  const ctl = (...c: number[]) => "/h" + String.fromCharCode(...c) + "x";
  for (const home of [undefined, null, "", "/", "rel/h", "/h/../x", "/h\n/x", long, ctl(0), ctl(0x1b), ctl(0x7f), ctl(0x202e), ctl(0x2066), ctl(0x200f)])
    expect(`${home}: ${journalsOf(`/h/.claude/projects/x/${id}.jsonl`, home)}`).toBe(`${home}: /h/.claude/cadence/sessions/${id}/journal.md`);
  for (const bad of [null, 7, "", `relative/projects/x/${id}.jsonl`, `/h/projects/../x/${id}.jsonl`, `/h/.claude/sessions/x/${id}.jsonl`,
    `/h/.claude/projects/x/not-a-session.jsonl`, `/h/.claude/projects/x/${id}.json`, `/projects/x/${id}.jsonl`, `/h/projects/x/${id}.jsonl\n/evil`])
    expect(journalsOf(bad, "/h")).toEqual([]);
  const j = "/j/journal.md";
  expect(withJournal(["/a", "/b"], 1, j)).toEqual({ tabs: [j, "/a", "/b"], active: 2 });
  expect(withJournal([], -1, j)).toEqual({ tabs: [j], active: -1 });
  expect(withJournal(["/a", j], 0, j)).toEqual({ tabs: [j, "/a"], active: 1 });
  expect(withJournal([j, "/a"], 1, j)).toEqual({ tabs: [j, "/a"], active: 1 });
  const eight = Array.from({ length: MAX_TABS }, (_v, i) => `/${i}`);
  expect(withJournal(eight, 0, j)).toEqual({ tabs: [j, "/0", ...eight.slice(2)], active: 1 });
  // The cap closes the oldest other tab, never the journal; "here" never replaces it.
  const full = [j, ...Array.from({ length: MAX_TABS - 1 }, (_v, i) => `/${i}`)];
  const placed = placeTab(full, 0, "/x", "new", MAX_TABS, j);
  expect([placed.tabs[0], placed.tabs.includes("/0"), placed.tabs.length, placed.active]).toEqual([j, false, MAX_TABS, MAX_TABS - 1]);
  expect(placeTab([j], 0, "/x", "here", MAX_TABS, j)).toEqual({ tabs: [j, "/x"], active: 1 });
});

// The Doc pane's state: opening another doc drops the editor and goes back to Read.
test("astrolabe-doc: show() opens the next doc in Read, in a tab, and drops the editor", async () => {
  const doc = await docModule();
  const source = inlineTokens(await readFile(new URL("../defaults/mods/astrolabe-doc/main.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/export default class (\w+)/, "class $1");
  const ran: any[] = [];
  const herdr = { props: () => ({}), home: () => "/h", readTextFile: async () => "", writeTextFile: async () => null, watchFolder: () => new Promise(() => {}),
    exec: async () => ({ code: 0, stdout: "", stderr: "" }), hc: async () => ({ code: 0 }), agents: () => [], terminals: () => [], theme: () => ({}), settings: () => ({}), checking: () => true, run: (command: string, args: unknown) => { ran.push({ command, args }); } };
  const ui = { View: class {}, div: () => ({}), svg: () => ({}), v_flex: () => ({}), h_flex: () => ({}), Editor: {}, EditorState: {}, TextView: {}, InputState: { new: () => ({ on() {} }) }, Input: {}, Popover: {}, ScrollHandle: { new: () => ({ scroll_to_item() {} }) } };
  const store = new Map<string, string>();
  const localStorage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v), removeItem: (k: string) => store.delete(k) };
  const env = { OtherTabs: class { look() {} }, Find: class { hear() { return false; } changed() {} area(el: any) { return el; } mark(view: any) { return view; } }, Picker: class { start() {} focus() {} }, ...ui, ...herdr, ...doc, localStorage };
  const Doc = new Function(...Object.keys(env), `${source}; return Doc;`)(...Object.values(env));
  const view = new Doc();
  let released = 0;
  const cx = { spawn: () => {}, notify: () => {}, timer: { every: () => {} } };
  view.init({}, cx);
  Object.assign(view, { file: "/r/a.md", text: "# A", mode: "Edit", editor: { release: () => released++ }, tabs: ["/r/a.md"], active: 0 });
  view.show("/r/b.md", cx, "here");
  expect([view.file, view.mode, view.editor, released, view.tabs, view.active]).toEqual(["/r/b.md", "Read", null, 1, ["/r/b.md"], 0]);
  view.open("/r/c.md", cx, "new");
  expect([view.file, view.tabs, view.active]).toEqual(["/r/c.md", ["/r/b.md", "/r/c.md"], 1]);
  // A doc already in a tab comes forward instead of opening twice.
  view.open("/r/b.md", cx, "new");
  expect([view.file, view.tabs, view.active]).toEqual(["/r/b.md", ["/r/b.md", "/r/c.md"], 0]);
  // Closing the shown tab shows its neighbor; closing the last one lists the folder's docs.
  view.closeTab(0, cx);
  expect([view.file, view.tabs, view.active]).toEqual(["/r/c.md", ["/r/c.md"], 0]);
  // Closing the shown tab from the doc list goes back to the next doc.
  view.open("/r/d.md", cx, "new");
  view.addTab(cx);
  expect(view.picking).toBe(true);
  view.closeTab(1, cx);
  expect([view.file, view.tabs, view.picking]).toEqual(["/r/c.md", ["/r/c.md"], false]);
  view.closeTab(0, cx);
  expect([view.file, view.tabs, view.active, view.picking]).toEqual([null, [], -1, true]);
  view.open("/r/a.md", cx);
  expect([view.file, view.tabs, view.picking]).toEqual(["/r/a.md", ["/r/a.md"], false]);
  // A relative path never opens.
  view.open("notes.md", cx);
  expect(view.file).toBe("/r/a.md");
  // Open beside splits a second Doc pane on the same doc and agent.
  Object.assign(view, { agent: "t9", folder: "/r", on: null });
  view.openBeside("/r/a.md");
  expect(ran).toEqual([{ command: "pane.split", args: { direction: "right", mod: "astrolabe-doc", props: { file: "/r/a.md", agent: "t9", folder: "/r", on: null, untrusted: false } } }]);
  // The rail folds away and stays folded for this pane; a new view reads the same choice.
  expect(view.railOpen).toBe(true);
  view.toggleRail(cx);
  expect([view.railOpen, store.get("rail")]).toEqual([false, "closed"]);
  const again = new Doc();
  again.init({}, cx);
  expect(again.railOpen).toBe(false);
  again.toggleRail(cx);
  expect([again.railOpen, store.has("rail")]).toEqual([true, false]);
});

test("astrolabe-doc: a new session in the terminal swaps the journal tab", async () => {
  const A = "0f8fad5b-d9cb-469f-a165-70867728950e", B = "1f8fad5b-d9cb-469f-a165-70867728950e";
  const doc = await docModule();
  const source = inlineTokens(await readFile(new URL("../defaults/mods/astrolabe-doc/main.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/export default class (\w+)/, "class $1");
  let label = `/h/.claude/projects/r/${A}.jsonl`;
  const readable = new Set<string>();
  const herdr = { props: () => ({}), home: () => "/h", readTextFile: async (p: string) => { if (!readable.has(p)) throw new Error("none"); return ""; }, writeTextFile: async () => null, watchFolder: () => new Promise(() => {}),
    exec: async () => ({ code: 0, stdout: "", stderr: "" }), hc: async () => ({ code: 0 }), agents: () => [], terminals: () => [{ address: "t1", labels: { transcript_path: label } }], theme: () => ({}), settings: () => ({}), checking: () => true, run: () => null };
  const ui = { View: class {}, div: () => ({}), svg: () => ({}), v_flex: () => ({}), h_flex: () => ({}), Editor: {}, EditorState: {}, TextView: {}, InputState: { new: () => ({ on() {} }) }, Input: {}, Popover: {}, ScrollHandle: { new: () => ({ scroll_to_item() {} }) } };
  const store = new Map<string, string>();
  const localStorage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => store.set(k, v), removeItem: (k: string) => store.delete(k) };
  const env = { OtherTabs: class { look() {} }, Find: class { hear() { return false; } changed() {} area(el: any) { return el; } mark(view: any) { return view; } }, Picker: class { start() {} focus() {} }, ...ui, ...herdr, ...doc, localStorage };
  const Doc = new Function(...Object.keys(env), `${source}; return Doc;`)(...Object.values(env));
  const view = new Doc();
  const pending: Promise<unknown>[] = [];
  const cx = { spawn: (f: any) => { pending.push(f(cx)); }, notify: () => {}, timer: { every: () => {} } };
  view.init({}, cx);
  Object.assign(view, { agent: "t1", file: "/r/a.md", text: "# A", tabs: ["/r/a.md"], active: 0 });
  const settle = async () => { while (pending.length) await pending.shift(); };
  const oa = `/h/.claude/cadence/sessions/${A}/journal.md`;
  const ja = `/h/.local/state/cadence/sessions/${A}/journal.md`, jb = `/h/.local/state/cadence/sessions/${B}/journal.md`;
  // Neither path reads: no journal tab.
  view.findJournal(cx); await settle();
  expect([view.journal, view.tabs]).toEqual([null, ["/r/a.md"]]);
  // Only the old path reads: it is used.
  readable.add(oa);
  view.findJournal(cx); await settle();
  expect([view.journal, view.tabs, view.file]).toEqual([oa, [oa, "/r/a.md"], "/r/a.md"]);
  // The old journal on screen is replaced once the new path reads.
  view.open(oa, cx); await settle();
  readable.add(ja);
  view.findJournal(cx); await settle();
  expect([view.journal, view.tabs, view.file]).toEqual([ja, [ja, "/r/a.md"], ja]);
  // Both read: the new path wins.
  Object.assign(view, { journal: null, tabs: ["/r/a.md"], active: 0, file: "/r/a.md" });
  view.findJournal(cx); await settle();
  expect([view.journal, view.tabs, view.active]).toEqual([ja, [ja, "/r/a.md"], 1]);
  readable.add(jb);
  // The old journal on screen gives way to the new session's.
  view.open(ja, cx); await settle();
  label = `/h/.claude/projects/r/${B}.jsonl`;
  // An unsaved edit to it that fails to save keeps it and its tab; the next poll tries again.
  view.dirty = true; view.save = async () => false;
  view.findJournal(cx); await settle();
  expect([view.journal, view.tabs, view.file]).toEqual([ja, [ja, "/r/a.md"], ja]);
  view.dirty = false;
  view.findJournal(cx); await settle();
  expect([view.journal, view.tabs, view.file]).toEqual([jb, [jb, "/r/a.md"], jb]);
});

// The Doc pane with a file store behind readTextFile and writeTextFile (null when absent; a write
// refuses unless the file still holds the expected text), and an editor that takes typed text.
async function journalPane(opts: { home: string; label: string; on?: string; remoteHome?: string; execFirst?: "throw" | "code1"; failRead?: boolean; checking?: boolean; afterWrite?: () => void; files: Map<string, string> }) {
  const doc = await docModule();
  const source = inlineTokens(await readFile(new URL("../defaults/mods/astrolabe-doc/main.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;\n/gm, "").replace(/export default class (\w+)/, "class $1");
  const reads: string[] = [], writes: { p: string; ok: boolean }[] = [], execs: unknown[] = [];
  const herdr = {
    props: () => ({ on: opts.on }), home: () => opts.home,
    readTextFile: async (p: string) => { reads.push(p); if (opts.failRead) throw new Error("denied"); return opts.files.get(p) ?? null; },
    writeTextFile: async (p: string, t: string, e: string | null) => {
      const ok = (opts.files.get(p) ?? null) === e; writes.push({ p, ok });
      if (!ok) throw new Error("The file changed outside Herdr.");
      opts.files.set(p, t); opts.afterWrite?.(); return null;
    },
    watchFolder: () => new Promise(() => {}), hc: async () => ({ code: 0 }), agents: () => [], mermaidSvg: async () => "",
    exec: async (cmd: string, args: string[], o: unknown) => {
      execs.push([cmd, args, o]);
      if (execs.length === 1 && opts.execFirst === "throw") throw new Error("no route");
      if (execs.length === 1 && opts.execFirst === "code1") return { code: 1, stdout: "/wrong", stderr: "" };
      return { code: 0, stdout: opts.remoteHome ?? "", stderr: "" }; },
    terminals: () => [{ address: "t1", labels: { transcript_path: opts.label } }], theme: () => ({}), settings: () => ({}), checking: () => opts.checking ?? true, run: () => null,
  };
  const ui = { View: class {}, div: () => ({}), svg: () => ({}), v_flex: () => ({}), h_flex: () => ({}), Editor: {}, TextView: {}, Input: {}, Popover: {}, ScrollHandle: { new: () => ({ scroll_to_item() {} }) },
    EditorState: { new: (o: { value: string }) => { let v = o.value; const on: Record<string, (e: unknown, cx: unknown) => void> = {};
      return { on: (k: string, f: (e: unknown, cx: unknown) => void) => { on[k] = f; }, value: () => v, set_value: (n: string) => { v = n; }, release() {}, type(n: string, cx: unknown) { v = n; on.change?.({}, cx); } }; } },
    InputState: { new: () => ({ on() {} }) } };
  const localStorage = { getItem: () => null, setItem() {}, removeItem() {} };
  const env = { OtherTabs: class { look() {} }, Find: class { hear() { return false; } changed() {} area(el: any) { return el; } mark(view: any) { return view; } }, Picker: class { start() {} focus() {} }, ...ui, ...herdr, ...doc, localStorage };
  const Doc = new Function(...Object.keys(env), `${source}; return Doc;`)(...Object.values(env));
  const view = new Doc();
  const pending: Promise<unknown>[] = [];
  const cx = { spawn: (f: any) => { pending.push(f(cx)); }, notify: () => {}, timer: { every: () => {} } };
  const settle = async () => { while (pending.length) await pending.shift(); };
  view.init({}, cx); await settle();
  view.agent = "t1"; view.userPicked = true; // so a journal that is found gets its tab but doesn't come forward
  return { view, cx, settle, reads, writes, execs, files: opts.files, opts };
}

test("astrolabe-doc: journal lookup asks the other machine for its home, once", async () => {
  const id = "0f8fad5b-d9cb-469f-a165-70867728950e";
  const label = `/home/c/.claude/projects/r/${id}.jsonl`;
  const moved = `/home/c/.local/state/cadence/sessions/${id}/journal.md`;
  // The app's own home is /Users/c; the files live on the other machine, whose home is /home/c.
  const d = await journalPane({ home: "/Users/c", label, on: "box", remoteHome: "/home/c\n", files: new Map([[moved, "J"]]) });
  for (let i = 0; i < 3; i++) { d.view.findJournal(d.cx); await d.settle(); }
  expect([d.view.journal, d.reads, d.execs]).toEqual([moved, [moved], [["sh", ["-c", 'printf %s "$HOME"'], { on: "box", timeout: 5000 }]]]);
  // Another machine with another home gets its own path.
  const e = await journalPane({ home: "/Users/c", label, on: "mac", remoteHome: "/Users/other", files: new Map() });
  e.view.findJournal(e.cx); await e.settle();
  expect(e.reads).toEqual([`/Users/other/.local/state/cadence/sessions/${id}/journal.md`, `/home/c/.claude/cadence/sessions/${id}/journal.md`]);
  // An odd answer gives only the old path, and is not asked again.
  const f = await journalPane({ home: "/Users/c", label, on: "win", remoteHome: "C:\\Users\\c", files: new Map() });
  for (let i = 0; i < 2; i++) { f.view.findJournal(f.cx); await f.settle(); }
  expect([f.reads, f.execs.length]).toEqual([[`/home/c/.claude/cadence/sessions/${id}/journal.md`, `/home/c/.claude/cadence/sessions/${id}/journal.md`], 1]);
  // A lookup that throws, or exits non-zero, is not kept: the next poll asks again and uses the answer.
  for (const first of ["throw", "code1"] as const) {
    const g = await journalPane({ home: "/Users/c", label, on: "box", remoteHome: "/home/c", execFirst: first, files: new Map() });
    g.view.findJournal(g.cx); await g.settle();
    expect(g.reads).toEqual([`/home/c/.claude/cadence/sessions/${id}/journal.md`]);
    g.view.findJournal(g.cx); await g.settle();
    expect([first, g.execs.length, g.reads.slice(1)]).toEqual([first, 2, [moved, `/home/c/.claude/cadence/sessions/${id}/journal.md`]]);
  }
});

test("astrolabe-doc: a journal at the old path polls only the new path", async () => {
  const id = "0f8fad5b-d9cb-469f-a165-70867728950e";
  const oldP = `/h/.claude/cadence/sessions/${id}/journal.md`, newP = `/h/.local/state/cadence/sessions/${id}/journal.md`;
  const d = await journalPane({ home: "/h", label: `/h/.claude/projects/r/${id}.jsonl`, files: new Map([[oldP, "J"]]) });
  d.view.findJournal(d.cx); await d.settle();
  expect(d.view.journal).toBe(oldP);
  d.reads.length = 0;
  for (let i = 0; i < 3; i++) { d.view.findJournal(d.cx); await d.settle(); }
  expect(d.reads).toEqual([newP, newP, newP]);
});

test("astrolabe-doc: a shown journal that moves is found at once, and an unsaved edit follows it", async () => {
  const id = "0f8fad5b-d9cb-469f-a165-70867728950e";
  const oldP = `/h/.claude/cadence/sessions/${id}/journal.md`, newP = `/h/.local/state/cadence/sessions/${id}/journal.md`;
  const label = `/h/.claude/projects/r/${id}.jsonl`;
  const shown = async (files: Map<string, string>) => {
    const d = await journalPane({ home: "/h", label, files });
    d.view.findJournal(d.cx); await d.settle();
    d.view.open(oldP, d.cx); await d.settle();
    d.view.setMode("Edit", d.cx);
    return d;
  };
  // Clean: the error page is replaced by the load itself, with no poll in between.
  const c = await shown(new Map([[oldP, "J"]]));
  c.files.set(newP, "J"); c.files.delete(oldP);
  c.view.load(c.cx); await c.settle();
  expect([c.view.journal, c.view.file, c.view.error]).toEqual([newP, newP, null]);
  // Unsaved edit, same text at the new path: the editor stays, and the save lands at the new path.
  const d = await shown(new Map([[oldP, "J"]]));
  d.view.editor.type("J + edit", d.cx);
  d.view.tabs = [oldP, newP]; d.view.active = 0;
  d.files.set(newP, "J"); d.files.delete(oldP);
  d.view.load(d.cx); await d.settle();
  expect([d.view.file, d.view.journal, d.view.tabs, d.view.active, d.view.error, d.view.editor.value()]).toEqual([newP, newP, [newP], 0, null, "J + edit"]);
  expect([d.files.get(newP), d.view.dirty, d.writes]).toEqual(["J + edit", false, [{ p: newP, ok: true }]]);
  // Unsaved edit, different text at the new path: today's behavior, the edit stays unsaved at the old tab.
  const e = await shown(new Map([[oldP, "J"]]));
  e.view.editor.type("J + edit", e.cx);
  e.files.set(newP, "other"); e.files.delete(oldP);
  e.view.load(e.cx); await e.settle();
  expect([e.view.dirty, e.view.editor.value(), e.files.get(newP), e.view.error]).toEqual([true, "J + edit", "other", null]);
  expect(e.view.status.level).toBe("error");
  // The followed journal's folder becomes the link root: the pane locates the new file.
  const l = await shown(new Map([[oldP, "J"]]));
  l.view.editor.type("J + edit", l.cx);
  const located: string[] = [];
  l.view.locate = () => { located.push(l.view.file); };
  l.view.follow = () => {}; // its folder watch never ends
  l.opts.checking = false;
  l.files.set(newP, "J"); l.files.delete(oldP);
  l.view.load(l.cx); await l.settle();
  expect([l.view.file, located]).toEqual([newP, [newP]]);
  // The terminal moved to session B, whose journal holds the same text at its new path: A keeps its edit, B is untouched.
  const B = "1f8fad5b-d9cb-469f-a165-70867728950e";
  const newB = `/h/.local/state/cadence/sessions/${B}/journal.md`;
  const g = await shown(new Map([[oldP, "J"]]));
  g.view.editor.type("J + edit", g.cx);
  g.files.set(newB, "J");
  g.opts.label = `/h/.claude/projects/r/${B}.jsonl`;
  g.view.findJournal(g.cx); await g.settle();
  expect([g.files.get(oldP), g.files.get(newB), g.writes.map((w) => w.p), g.view.journal]).toEqual(["J + edit", "J", [oldP], newB]);
  // A read that fails under an unsaved edit leaves the editor on screen, whatever the failure.
  const h = await shown(new Map([[oldP, "J"]]));
  h.view.editor.type("J + edit", h.cx);
  h.opts.failRead = true;
  h.view.load(h.cx); await h.settle();
  expect([h.view.error, h.view.dirty, h.view.editor.value(), h.view.status.level]).toEqual([null, true, "J + edit", "error"]);
  // The note that a read failed goes when a read works again (new text or the same), and only that note.
  for (const back of ["J + edit", "K"]) {
    const m = await shown(new Map([[oldP, "J"]]));
    m.view.editor.type("J + edit", m.cx);
    let notified = 0; m.cx.notify = () => { notified++; };
    m.files.delete(oldP);
    m.view.load(m.cx); await m.settle();
    expect(m.view.status.text).toContain("no longer here");
    m.files.set(oldP, back === "K" ? "K" : "J");
    m.view.load(m.cx); await m.settle();
    expect(`${back}: ${m.view.status}`).toBe(`${back}: null`);
    // Another note set meanwhile stays.
    m.files.delete(oldP);
    m.view.load(m.cx); await m.settle();
    m.view.status = { level: "error", text: "Not saved: conflict" };
    m.files.set(oldP, back === "K" ? "K" : "J");
    notified = 0;
    m.view.load(m.cx); await m.settle();
    expect(`${back}: ${m.view.status.text}`).toBe(`${back}: Not saved: conflict`);
  }
  // The unchanged-text path redraws when it clears the note.
  const n = await shown(new Map([[oldP, "J"]]));
  n.view.editor.type("J + edit", n.cx);
  n.files.delete(oldP);
  n.view.load(n.cx); await n.settle();
  n.files.set(oldP, "J");
  n.view.load(n.cx); await n.settle(); // adopts "J" as the disk text (the pane's own text was never null)
  let drawn = 0; n.cx.notify = () => { drawn++; };
  n.files.delete(oldP);
  n.view.load(n.cx); await n.settle();
  drawn = 0;
  n.files.set(oldP, "J");
  n.view.load(n.cx); await n.settle();
  expect([n.view.status, drawn]).toEqual([null, 1]);
  // A save that finishes after the pane moved to another file leaves that file's state alone.
  const k = await shown(new Map([[oldP, "J"]]));
  k.view.editor.type("J + edit", k.cx);
  k.opts.afterWrite = () => { k.view.file = "/r/other.md"; };
  k.view.save(k.cx);
  await k.settle();
  expect([k.files.get(oldP), k.view.saved, k.view.dirty]).toEqual(["J + edit", "J", true]);
});

// Upstream enrolls any mod with link rules into personal layouts; the fork keeps astrolabe-doc out.
test("astrolabe-doc: link enrollment skips the Doc pane (the window.rs seam)", async () => {
  const window = await readFile(new URL("../src/window.rs", import.meta.url), "utf8");
  const forkMods = await readFile(new URL("../src/window/fork_mods.rs", import.meta.url), "utf8");
  const fn = window.slice(window.indexOf("fn unseen_link_handlers"), window.indexOf("fn enroll_link_handlers"));
  expect(fn).toContain("!fork_mods::LINKS_WHERE_NAMED.contains(&id.as_str())");
  expect(forkMods).toContain('pub(super) const LINKS_WHERE_NAMED: &[&str] = &["astrolabe-doc", BROWSER_LINKS];');
});

// FORK(astrolabe-queue): the Work queue pane's rules (CAM-2388).
const queueModule = () => import(new URL("../defaults/mods/astrolabe-queue/queue.js", import.meta.url).href);

test("astrolabe-queue: queue.json needs a list command, and every command is a list of words", async () => {
  const { parseConfig } = await queueModule();
  expect(parseConfig(null)).toEqual({ error: "missing" });
  expect(parseConfig("{").error).toContain("not JSON");
  expect(parseConfig("[]").error).toBe("queue.json must be an object");
  expect(parseConfig("{}").error).toBe('queue.json needs "list"');
  expect(parseConfig('{"list": "queue-linear list"}').error).toBe('"list" must be a list of words');
  expect(parseConfig('{"list": ["a", ""]}').error).toBe('"list" must be a list of words');
  expect(parseConfig('{"list": ["a"], "start": [1]}').error).toBe('"start" must be a list of words');
  expect(parseConfig('{"list": ["q", "list", "{project}"]}').config).toEqual({ tracker: "tracker", list: ["q", "list", "{project}"], start: null, factory: null });
  expect(parseConfig('{"tracker": "Linear\\u001b[31m", "list": ["q"], "start": ["q", "start", "{id}"]}').config).toMatchObject({ tracker: "Linear [31m", start: ["q", "start", "{id}"] });
});

test("astrolabe-queue: a placeholder fills only with a value that can't read as an option", async () => {
  const { fill } = await queueModule();
  expect(fill(["q", "list", "--project={project}"], { project: "herdr-app" })).toEqual(["q", "list", "--project=herdr-app"]);
  expect(fill(["q", "start", "{id}", "{harness}"], { id: "CAM-2388", harness: "claude" })).toEqual(["q", "start", "CAM-2388", "claude"]);
  expect(fill(["q", "{project}"], { project: "-rf" })).toBeNull();
  expect(fill(["q", "{project}"], { project: "a\nb" })).toBeNull();
  expect(fill(["q", "{project}"], { project: "" })).toBeNull();
  expect(fill(["q", "{id}"], { id: "--help" })).toBeNull();
  expect(fill(["q", "{id}"], { id: "CAM 1" })).toBeNull();
  // A placeholder with no value refuses the command rather than send the braces.
  expect(fill(["q", "{id}"], { project: "x" })).toBeNull();
  // Only the placeholders the command names are checked: a start that takes {id} runs in a folder named "-x".
  expect(fill(["q", "start", "{id}"], { id: "CAM-1", project: "-x" })).toEqual(["q", "start", "CAM-1"]);
  expect(fill(["q", "{id}"], { id: "CAM-1", project: "" })).toEqual(["q", "CAM-1"]);
});

test("astrolabe-queue: the project is the repo the pane's folder is in, even from src/ or a linked checkout", async () => {
  const { projectFrom } = await queueModule();
  expect(projectFrom("/w/herdr-app/src", "/w/herdr-app\n/w/herdr-app/.git\n")).toEqual({ folder: "/w/herdr-app", project: "herdr-app" });
  expect(projectFrom("/wt/herdr-app/fix", "/wt/herdr-app/fix\n/w/herdr-app/.git\n")).toEqual({ folder: "/wt/herdr-app/fix", project: "herdr-app" });
  // A bare or odd git dir: the checkout's own name.
  expect(projectFrom("/w/x", "/w/x\n/srv/x.git\n")).toEqual({ folder: "/w/x", project: "x" });
  expect(projectFrom("/w/notes", "")).toEqual({ folder: "/w/notes", project: "notes" });
  expect(projectFrom("/w/notes", "fatal: not a git repository")).toEqual({ folder: "/w/notes", project: "notes" });
});

test("astrolabe-queue: tracker text loses invisible marks and keeps whole characters", async () => {
  const { tidy } = await queueModule();
  expect(tidy("a\u061Cb\uFE0Fc\u{E0101}d\u206Ae")).toBe("a b c d e");
  expect(tidy("x\u{1F600}y", 2)).toBe("x\u{1F600}");
});

test("astrolabe-queue: tasks need an id and a known state; a PR must be a GitHub pull URL", async () => {
  const { parseTasks, counts, ordered } = await queueModule();
  expect(parseTasks("nope").error).toBe("The tracker command did not print JSON.");
  expect(parseTasks("{}").error).toBe('The tracker command printed no "tasks" list.');
  const out = parseTasks(JSON.stringify({ tasks: [
    { id: "CAM-3", title: "Review me", state: "in_review", pr: { number: 210, url: "https://github.com/o/r/pull/210" } },
    { id: "CAM-1", title: "Ready​ one\n", state: "ready", needs_spec: true },
    { id: "CAM-2", title: "Going", state: "in_progress", pr: { url: "javascript:alert(1)" } },
    { id: "CAM-4", title: "Odd PR", state: "in_progress", pr: { url: "https://github.com/login/oauth/authorize?x=1#/pull/1" } },
    { id: "-x", title: "bad id", state: "ready" },
    { id: "CAM-9", title: "done", state: "done" },
  ] }));
  expect(out.dropped).toBe(2);
  expect(out.tasks.map((t: any) => [t.id, t.title, t.needsSpec, t.pr?.number ?? null])).toEqual([
    ["CAM-3", "Review me", false, 210], ["CAM-1", "Ready one", true, null], ["CAM-2", "Going", false, null], ["CAM-4", "Odd PR", false, null],
  ]);
  expect(counts(out.tasks)).toEqual({ ready: 1, in_progress: 2, in_review: 1 });
  expect(ordered(out.tasks).map((t: any) => t.id)).toEqual(["CAM-1", "CAM-2", "CAM-4", "CAM-3"]);
  expect(ordered(out.tasks, "in_review").map((t: any) => t.id)).toEqual(["CAM-3"]);
});

test("astrolabe-queue: a hand-off is one tab.new with an allowed harness, the folder and the task", async () => {
  const { handOff, HARNESS_ARGV, SPEC_ARGV, HARNESS_MODE } = await queueModule();
  const PJ = await import("../defaults/mods/astrolabe-projects/projects.js");
  // The same argv a project start sends, so a hand-off never reaches a mode the projects file refuses.
  expect(HARNESS_ARGV.claude).toEqual(PJ.startArgv({ harness: "claude", mode: "manual" }));
  expect(HARNESS_ARGV.codex).toEqual(PJ.startArgv({ harness: "codex", mode: "workspace-write" }));
  expect(HARNESS_ARGV.pi).toEqual(PJ.startArgv({ harness: "pi" }));
  expect(SPEC_ARGV).toEqual(PJ.startArgv({ harness: "claude", mode: "plan" }));
  // Each button says what its start may do, in the projects file's words: Pi has no permission control.
  expect(HARNESS_MODE.pi).toBe(PJ.modeShown({ harness: "pi" }));
  expect(HARNESS_MODE.codex).toBe(PJ.modeShown({ harness: "codex", mode: "workspace-write" }));
  expect(HARNESS_MODE.claude).toBe(PJ.modeShown({ harness: "claude", mode: "manual" }));
  expect(HARNESS_MODE.spec).toBe(PJ.modeShown({ harness: "claude", mode: "plan" }));
  expect(Object.isFrozen(HARNESS_ARGV) && Object.isFrozen(HARNESS_ARGV.claude) && Object.isFrozen(SPEC_ARGV)).toBe(true);
  const ready = { id: "CAM-7", title: "Group asks", state: "ready", needsSpec: false };
  expect(handOff(ready, "pi", "s1", "/w/herdr-app")).toEqual({
    name: "CAM-7 Group asks", space: "s1", folder: "/w/herdr-app", argv: ["command", "pi"], task: "Work on CAM-7: Group asks. Read the task in the tracker first.",
  });
  expect(handOff(ready, "spec", "s1", "/w")?.argv).toEqual(SPEC_ARGV);
  expect(handOff(ready, "spec", "s1", "/w")?.task).toContain("Write the spec for CAM-7");
  expect(handOff(ready, "factory", "s1", "/w")).toBeNull();
  expect(handOff(ready, "claude", null, "/w")).toBeNull();
  expect(handOff(ready, "claude", "s1", null)).toBeNull();
  expect(handOff({ ...ready, state: "in_progress" }, "claude", "s1", "/w")).toBeNull();
  // The returned argv is a copy: changing it leaves the table alone.
  handOff(ready, "claude", "s1", "/w")!.argv.push("--dangerously-skip-permissions");
  expect(HARNESS_ARGV.claude).toEqual(["command", "claude", "--permission-mode", "manual"]);
});

test("astrolabe-queue: an in-progress row finds its agent by tab name and says what it is doing", async () => {
  const { agentFor, stateWords, agentWords, prWords, tabName } = await queueModule();
  const task = { id: "CAM-29", title: "Fix the token refresh race", state: "in_progress" };
  const blocked = { address: "t3", tab_name: tabName(task), pane_name: null, status: "blocked", app: "claude-code" };
  const other = { address: "t4", tab_name: "CAM-290 other", pane_name: null, status: "working", app: "pi" };
  expect(agentFor(task, [other, blocked])).toBe(blocked);
  expect(agentFor(task, [other])).toBeNull();
  expect(agentFor(task, [{ ...other, pane_name: "CAM-29: auth" }])?.address).toBe("t4");
  expect(stateWords(task, blocked)).toEqual({ text: "In progress · needs you", tone: "need" });
  expect(stateWords(task, { ...blocked, status: "working" })).toEqual({ text: "In progress · working", tone: "work" });
  expect(stateWords(task, null).text).toBe("In progress");
  expect(stateWords({ ...task, state: "ready", needsSpec: true }, null).text).toBe("Ready · needs a spec");
  expect(agentWords(task, blocked)).toBe("Fix the token refresh race · Claude Code");
  expect(agentWords(task, { ...blocked, tab_name: "auth-fix" })).toBe("auth-fix · Claude Code");
  expect(prWords({ ...task, pr: { number: 210 } }, { ...blocked, tab_name: "docs-pass", app: "codex" })).toBe("PR 210 · docs-pass · Codex");
  expect(prWords({ ...task, pr: { number: 210 } }, null)).toBe("PR 210");
});

test("astrolabe-queue: the pane reaches the app only through its allowed imports and commands", async () => {
  const read = (p: string) => readFile(new URL("../defaults/mods/astrolabe-queue/" + p, import.meta.url), "utf8");
  const code = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const main = code(await read("main.js"));
  const queue = code(await read("queue.js"));
  expect(queue).not.toMatch(/\bimport\b/);
  const sources = [...main.matchAll(/from\s+"([^"]+)"/g)].map((m) => m[1]).sort();
  expect(sources).toEqual(["./queue.js", "./queuelook.js", "./queuerows.js", "astrolabe/actions.js", "astrolabe/parts.js", "astrolabe/tokens.js", "astrolabe/toolbar.js", "gpui-base", "gpui-kit", "herdr"]);
  // The look's drawing reaches the app only through the callbacks it is given.
  const look = code(await read("queuelook.js"));
  expect([...look.matchAll(/from\s+["']([^"']+)["']/g)].map((m) => m[1]).sort()).toEqual(["./queue.js", "astrolabe/parts.js", "astrolabe/tokens.js", "gpui-base", "gpui-kit"]);
  expect(look).not.toMatch(/\bimport\(|\b(run|exec|shared|fetch)\(/);
  // A row's menu and keys open a page beside; starting an agent goes through the pane's own hand().
  const rows = code(await read("queuerows.js"));
  expect([...rows.matchAll(/from\s+["']([^"']+)["']/g)].map((m) => m[1]).sort()).toEqual(["./queue.js", "astrolabe/rowfilter.js", "astrolabe/rowkeys.js", "gpui-base", "herdr"]);
  expect([...new Set([...rows.matchAll(/\brun\(\s*"([^"]+)"/g)].map((m) => m[1]))]).toEqual(["browser.open"]);
  expect(rows).not.toMatch(/\bimport\(|\b(exec|fetch)\(/);
  const herdr = main.match(/import\s*\{([^}]*)\}\s*from\s*"herdr"/)![1].split(",").map((s) => s.trim()).filter(Boolean).sort();
  expect(herdr).toEqual(["agents", "appHome", "checking", "copyShown", "focused", "props", "readTextFile", "run", "settings", "shared", "theme"]);
  const commands = [...new Set([...main.matchAll(/\brun\(\s*"([^"]+)"/g)].map((m) => m[1]))].sort();
  expect(commands).toEqual(["browser.open", "pane.focus", "tab.new"]);
  // No key, token or fetch here: the tracker is read by the person's own command. The design
  // tokens' import (sizes, radii and states, CAM-2798) is the one allowed use of the word.
  expect(main.replace(/^import \{ [\w, ]+ \} from "astrolabe\/tokens\.js";$/m, "")).not.toMatch(/\bfetch\(|api_key|token|hc\(/i);
  // Every exec is git's rev-parse or an argv that went through fill() on the line that names it.
  // What tell() runs is handed to it by the two starts, so those are looked at too.
  const execs = [...main.matchAll(/\bgo\.(?:exec|must)\(([^,]+),|\.start\(cx, task\.id, (\w+)\)/g)].map((m) => m[1]?.trim() ?? `${m[2]}[0]`);
  expect(execs.sort()).toEqual(['"git"', "argv[0]", "argv[0]", "argv[0]", "start[0]"]);
  expect([...main.matchAll(/this\.tell\(go, id, argv,/g)].length).toBe(2);
  for (const first of execs) {
    if (first === '"git"') continue;
    const name = first.match(/^([a-z]+)\[0\]$/)?.[1];
    expect(name && new RegExp(`const ${name} = [^\n]*\\bfill\\(`).test(main)).toBe(true);
  }
});

// FORK(astrolabe-trouble): crashed, stalled and offline states (Linear CAM-2391).
const troubleMod = () => import("../defaults/mods/astrolabe-trouble/trouble.js") as Promise<any>;
const sidebarTrouble = () => import("../defaults/mods/astrolabe-agents/trouble.js") as Promise<any>;

test("astrolabe-trouble: an agent gone for two looks while working or blocked, its pane still there, crashed", async () => {
  const { track } = await troubleMod();
  const agent = (pane: string, address: string, status: string) => ({ pane, address, status, app: "claude", program: { name: "Claude Code" }, space: "s1", tab: "tab1", pane_name: null });
  const pane = (p: string, terminal: string) => ({ pane: p, terminal, cwd: "/w", tab: "tab1" });
  const panes = [pane("p1", "t1"), pane("p2", "t2"), pane("p3", "t3")];
  let r = track({}, {}, [agent("p1", "t1", "working"), agent("p2", "t2", "idle"), agent("p3", "t3", "blocked")], panes, [], 1);
  expect(r.changed).toBe(false);
  // One look with no agents (right after a start, a reconnect): nothing yet.
  r = track(r.memory, r.crashed, [], panes, [], 2);
  expect(r.changed).toBe(false);
  expect(r.crashed).toEqual({});
  // Still gone at the next look. The idle one exited on purpose: not a crash.
  r = track(r.memory, r.crashed, [], panes, [], 3);
  expect(r.changed).toBe(true);
  expect(Object.keys(r.crashed).sort()).toEqual(["p1", "p3"]);
  expect(r.crashed.p1).toEqual({ pane: "p1", terminal: "t1", name: null, app: "claude", program: "Claude Code", space: "s1", tab: "tab1", cwd: "/w", status: "working", at: 3 });
  // An agent reports in p1 again: its crash clears. p3's pane closes: its crash clears too.
  r = track(r.memory, r.crashed, [agent("p1", "t1", "working")], [pane("p1", "t1")], [], 4);
  expect(Object.keys(r.crashed)).toEqual([]);
});

test("astrolabe-trouble: an agent back after one empty look is no crash", async () => {
  const { track } = await troubleMod();
  const a = [{ pane: "p1", address: "t1", status: "working" }];
  const panes = [{ pane: "p1", terminal: "t1" }];
  let r = track({}, {}, a, panes, [], 1);
  r = track(r.memory, r.crashed, [], panes, [], 2);
  r = track(r.memory, r.crashed, a, panes, [], 3);
  r = track(r.memory, r.crashed, [], panes, [], 4);
  expect(r.crashed).toEqual({});
});

// Desk (forgectl) reports only while something waits on the person, and takes the report back when
// nothing does. It read as crashed while it was up and drawing.
test("astrolabe-trouble: Desk taking its report back is no crash, running or quit", async () => {
  const { track } = await troubleMod();
  const panes = [{ pane: "p1", terminal: "t1", cwd: "/w" }];
  const desk = (status: string) => [{ pane: "p1", address: "t1", status, app: "forgectl", program: { key: "agent", name: "forgectl" } }];
  const front = (pid: number, ...argv: string[]) => [{ address: "t1", foreground: { pid, argv } }];
  const up = front(7, "forgectl", "desk");
  const item = front(8, "script", "x"); // a script Desk runs has the terminal for a while
  const after = (looks: [object[], object[]][]) => {
    let r: any = { memory: {}, crashed: {} };
    looks.forEach(([agents, terminals], i) => { r = track(r.memory, r.crashed, agents, panes, terminals, i); });
    return r.crashed;
  };
  // One script waiting, then none (an ask may still be open): Desk is up all along.
  expect(after([[desk("blocked"), up], [[], up], [[], up], [[], up]])).toEqual({});
  // A script failed: Desk says so, runs the next one, and has nothing left to say.
  expect(after([[desk("blocked"), up], [desk("working"), item], [[], up], [[], up]])).toEqual({});
  // Quit with a script still waiting.
  expect(after([[desk("blocked"), up], [[], front(3, "-zsh")], [[], front(3, "-zsh")]])).toEqual({});
});

test("astrolabe-trouble: an agent that stops reporting crashed only if its process is gone", async () => {
  const { track } = await troubleMod();
  const panes = [{ pane: "p1", terminal: "t1" }];
  const claude = [{ pane: "p1", address: "t1", status: "working", program: { key: "claude", name: "Claude Code" } }];
  const front = (pid: number, ...argv: string[]) => [{ address: "t1", foreground: { pid, argv } }];
  const crashed = (before: object[], first: object[], second: object[]) => {
    let r = track({}, {}, claude, panes, before, 1);
    r = track(r.memory, r.crashed, [], panes, first, 2);
    return track(r.memory, r.crashed, [], panes, second, 3).crashed;
  };
  const up = front(7, "claude");
  expect(crashed(up, up, up)).toEqual({});
  // The report can go a moment before the process does.
  expect(crashed(up, up, front(3, "-zsh")).p1).toEqual({ pane: "p1", terminal: "t1", name: null, app: null, program: "Claude Code", space: null, tab: null, cwd: null, status: "working", at: 3 });
  // The app's wrapper becomes a shell under the pid it had.
  expect(Object.keys(crashed(front(3, "zsh", "-ic", "x", "zsh", "claude"), front(3, "zsh", "-i"), front(3, "zsh", "-i")))).toEqual(["p1"]);
  // The core doesn't say what runs there: gone is gone.
  expect(Object.keys(crashed([], [], []))).toEqual(["p1"]);
});

test("astrolabe-trouble: a remote agent, a closed pane or a new terminal in the pane is not a crash", async () => {
  const { track } = await troubleMod();
  const agent = (pane: string, address: string) => ({ pane, address, status: "working" });
  let r = track({}, {}, [agent("vps/p1", "vps/t1"), agent("p2", "t2"), agent("p3", "t3")], [{ pane: "vps/p1", terminal: "vps/t1" }, { pane: "p2", terminal: "t2" }, { pane: "p3", terminal: "t3" }], [], 1);
  for (const now of [2, 3]) r = track(r.memory, r.crashed, [], [{ pane: "vps/p1", terminal: "vps/t1" }, { pane: "p3", terminal: "t9" }], [], now);
  expect(r.crashed).toEqual({});
  expect(r.changed).toBe(false);
});

test("astrolabe-trouble: offline lists remote machines whose layout is unavailable, never this computer", async () => {
  const { offline, bannerText } = await troubleMod();
  expect(offline([{ name: null, layout: "unavailable" }, { name: "home", layout: "unavailable" }, { name: "vps", layout: "ready" }, { name: "b", layout: "unavailable" }])).toEqual(["b", "home"]);
  expect(offline(null)).toEqual([]);
  expect(bannerText([])).toBeNull();
  expect(bannerText(["home"])).toEqual({ title: "home unreachable.", body: "Remote sessions and the Factory are paused, not lost. Local work is fine." });
  expect(bannerText(["a", "b"]).title).toBe("2 machines unreachable.");
});

test("astrolabe-trouble: restart rebuilds only an argv the app's own start made, never a bypass", async () => {
  const { resumeArgv } = await troubleMod();
  const wrap = (cmd: string[], sh = "/bin/zsh", flag = "-lic", script = '"$@"; exec "$0" -li') => [sh, flag, script, sh, ...cmd];
  expect(resumeArgv(wrap(["command", "claude", "--model", "opus[1m]", "--permission-mode", "manual"]))).toEqual({ argv: ["command", "claude", "--model", "opus[1m]", "--permission-mode", "manual", "--continue"] });
  // The first message (task) is not sent again.
  expect(resumeArgv(wrap(["command", "claude", "--permission-mode", "plan", "fix the login bug; rm -rf ~"]))).toEqual({ argv: ["command", "claude", "--permission-mode", "plan", "--continue"] });
  expect(resumeArgv(wrap(["command", "claude", "--permission-mode", "acceptEdits"], "/usr/bin/fish", "-ic", "command $argv[2..]; exec $argv[1] -i"))).toEqual({ argv: ["command", "claude", "--permission-mode", "acceptEdits", "--continue"] });
  // Refused: bypass, an unknown flag, two modes, no mode, a second positional, a model that is a flag, no `command`.
  for (const cmd of [
    ["command", "claude", "--permission-mode", "bypassPermissions"],
    ["command", "claude", "--dangerously-skip-permissions", "--permission-mode", "manual"],
    ["command", "claude", "--permission-mode", "manual", "--permission-mode", "plan"],
    ["command", "claude", "--model", "opus"],
    ["command", "claude", "--permission-mode", "manual", "a", "b"],
    ["command", "claude", "--model", "-x", "--permission-mode", "manual"],
    ["claude", "--permission-mode", "manual"],
  ]) expect(resumeArgv(wrap(cmd)).why).toBeTruthy();
  // An odd wrapper, or a shell that isn't the wrapper's own.
  expect(resumeArgv(["/bin/zsh", "-lic", "claude; exec zsh", "/bin/zsh", "command", "claude", "--permission-mode", "manual"]).why).toBeTruthy();
  expect(resumeArgv(["/bin/zsh", "-lic", '"$@"; exec "$0" -li', "/bin/bash", "command", "claude", "--permission-mode", "manual"]).why).toBeTruthy();
  expect(resumeArgv(null).why).toBeTruthy();
  // Codex and Pi say plainly they can't resume.
  expect(resumeArgv(wrap(["command", "codex", "--no-daemon", "--sandbox", "read-only"])).why).toContain("Codex can't resume");
  expect(resumeArgv(wrap(["command", "pi"])).why).toContain("Pi can't resume");
});

test("astrolabe-trouble: Claude's modes match projects.json's, so restart allows what a start allows", async () => {
  const { CLAUDE_MODES } = await troubleMod();
  const PJ = await import("../defaults/mods/astrolabe-projects/projects.js") as any;
  expect([...CLAUDE_MODES].sort()).toEqual([...PJ.ALLOW.claude].sort());
});

test("astrolabe-trouble: commands carry only an id of the app's own shape", async () => {
  const { commandOf } = await troubleMod();
  expect(commandOf("restart:p12")).toEqual({ action: "restart", id: "p12" });
  expect(commandOf("dismiss:p12")).toEqual({ action: "dismiss", id: "p12" });
  expect(commandOf("retry:home-server.lan")).toEqual({ action: "retry", id: "home-server.lan" });
  for (const bad of ["restart:", "restart:p1:x", "dismiss:p 3", "restart:vps/p3", "nudge:t3", "approve:t3", "retry:a;b", "", null]) expect(commandOf(bad)).toBeNull();
});

test("astrolabe-trouble: a crashed agent keeps a sidebar row while its pane shows the same terminal", async () => {
  const { crashedAgents, offlineNote } = await sidebarTrouble();
  const trouble = { crashed: {
    p1: { pane: "p1", terminal: "t1", space: "s1", tab: "tab1", program: "Claude Code", name: "vault-sync", at: 5 },
    p2: { pane: "p2", terminal: "t2", space: "s1", tab: "tab1" },
    p3: { pane: "p3", terminal: "t3", space: "s1", tab: "tab1" },
  } };
  const panes = [{ pane: "p1", terminal: "t1", tab: "tab1", program: { name: "Claude Code", icon: null } }, { pane: "p2", terminal: "t9", tab: "tab1" }, { pane: "p3", terminal: "t3", tab: "tab1" }];
  const rows = crashedAgents(trouble, panes, new Set(["t3"]));
  expect(rows.map((r: any) => r.address)).toEqual(["t1"]);
  expect(rows[0]).toMatchObject({ status: "crashed", pane: "p1", space: "s1", tab: "tab1", pane_name: "vault-sync", crashed: true });
  expect(crashedAgents(null, panes, new Set())).toEqual([]);
  expect(offlineNote({ offline: ["home"] })).toBe("home unreachable. Its sessions are paused until it answers.");
  expect(offlineNote({ offline: [] })).toBeNull();
});

test("astrolabe-trouble: the mod types nothing into a terminal, starts only a checked restart, and never approves", async () => {
  const code = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
  const main = code(await readFile(new URL("../defaults/mods/astrolabe-trouble/main.js", import.meta.url), "utf8"));
  const pure = code(await readFile(new URL("../defaults/mods/astrolabe-trouble/trouble.js", import.meta.url), "utf8"));
  expect(pure.match(/^\s*import\b/m)).toBeNull();
  const herdr = [...main.matchAll(/import\s*\{([^}]*)\}\s*from\s*"herdr"/g)].flatMap((m) => m[1].split(",").map((n) => n.trim()).filter(Boolean));
  expect(herdr.sort()).toEqual(["agents", "checking", "hc", "layout", "machines", "nextCommand", "notify", "panes", "props", "run", "setShared", "shared", "terminals", "theme"].sort());
  expect(main).not.toContain("herdr-native");
  expect(main).not.toMatch(/terminal\.send_key|terminal\.paste|"send"/);
  // hc runs only `machine ls` (the retry command, and the banner's Try again).
  expect([...main.matchAll(/\bhc\(([^)]*)\)/g)].map((m) => m[1])).toEqual(['["machine", "ls", "--json"]', '["machine", "ls", "--json"]']);
  // run() names only these commands; the one start is tab.new with resumeArgv's checked argv.
  const ran = [...main.matchAll(/\brun\(\s*([^,)]+)/g)].map((m) => m[1].trim());
  expect(ran.sort()).toEqual(['"app.settings"', '"tab.new"', 'off.length ? "layout.show" : "layout.hide"'].sort());
  expect(main).toContain('run("tab.new", { space: c.space, folder: c.cwd, name, argv: r.argv });');
  // A restart forgets its crash before it starts, so a second press starts nothing.
  expect(main.indexOf("this.forget(pane);")).toBeLessThan(main.indexOf('run("tab.new"'));
});

// FORK(astrolabe): CAM-2392's states and motion pass. Motion is opacity, size and position only, and
// the one thing that loops is the Needs you chip's breath. The spinners are the sidebar's working
// mark (Cameron, 2026-12-08) and the same mark on the home view's rows.
test("astrolabe motion: spinners only as the sidebar's working mark, no frames; the only loop is the Needs you breath", async () => {
  const { readdir } = await import("node:fs/promises");
  const root = new URL("../defaults/mods/", import.meta.url);
  const sharedRoot = new URL("../defaults/shared/", import.meta.url);
  const mods = (await readdir(root)).filter((m) => m.startsWith("astrolabe-"));
  let loops = 0;
  const entries: [string, URL][] = [];
  for (const file of (await readdir(sharedRoot)).filter((f) => f.endsWith(".js"))) entries.push([`shared/${file}`, new URL(file, sharedRoot)]);
  for (const mod of mods) {
    for (const file of (await readdir(new URL(`${mod}/`, root))).filter((f) => f.endsWith(".js"))) entries.push([`${mod}/${file}`, new URL(`${mod}/${file}`, root)]);
  }
  for (const [label, url] of entries) {
    const src = await readFile(url, "utf8");
    expect(src, label).not.toMatch(/\.frames\(/);
    // The home view's rows are sidebar rows, so a working one spins the same (CAM-2799).
    for (const m of src.matchAll(/\.spin\(([^)]*)\)/g)) expect(["shared/parts.js: 900", "astrolabe-asks/homeview.js: 900", "astrolabe-studio/boardlook.js: 900", "shared/actions.js: 900"]).toContain(`${label}: ${m[1]}`);
    for (const m of src.matchAll(/\.(loop|transition|spring)\("(\w+)"/g)) {
      expect(["opacity", "width", "height", "left", "top"], `${label}: ${m[0]}`).toContain(m[2]);
    }
    const here = [...src.matchAll(/\.loop\(([^)]*)\)/g)];
    for (const m of here) expect(`${label}: ${m[1]}`).toBe(`shared/parts.js: "opacity", breathe`);
    loops += here.length;
  }
  expect(loops).toBe(1); // the shared needs-you mark, full or on the rail
  // The one breath a caller hands that mark.
  const agentsMain = await readFile(new URL("astrolabe-agents/main.js", root), "utf8");
  expect([...agentsMain.matchAll(/\bbreathe: ([^\n]*),\n/g)].map((m) => m[1])).toEqual(['a.status === "blocked" && this.breathing(a) ? BREATHE : null']);
  const { BREATHE, BREATHE_FOR, Agents } = await load("astrolabe-agents", ["BREATHE", "BREATHE_FOR", "Agents"], Object.fromEntries(
    ["h_flex", "v_flex", "svg", "img", "props", "theme", "run", "shared", "setShared", "terminals", "spaces", "panes", "layout", "machines", "keys", "focused", "agents", "openOverlay", "notify", "window"].map((k) => [k, () => null])));
  expect(BREATHE).toEqual({ from: 1, to: 0.6, period: 3200 });
  // Three breaths when a chip appears, then it holds still (polish pass, item 4).
  expect(BREATHE_FOR).toBe(9600);
  const view = Object.assign(Object.create(Agents.prototype), { changed: {}, breaths: new Set() });
  const now = Date.now();
  expect(view.breathing({ address: "a", since: now - 1000 })).toBe(true);
  expect([...view.breaths]).toEqual([now - 1000 + 9600]);
  expect(view.breathing({ address: "b", since: now - 9601 })).toBe(false);
  expect(view.breathing({ address: "c", since: null })).toBe(false);
  // A second chip that started later keeps its own end, so the first still stops on time.
  expect(view.breathing({ address: "d", since: now - 500 })).toBe(true);
  expect([...view.breaths].sort()).toEqual([now - 1000 + 9600, now - 500 + 9600]);
});

test("astrolabe press: every hover on an astrolabe mod has a press state", async () => {
  const { readdir } = await import("node:fs/promises");
  const root = new URL("../defaults/mods/", import.meta.url);
  const sharedRoot = new URL("../defaults/shared/", import.meta.url);
  const entries: [string, URL][] = [];
  for (const file of (await readdir(sharedRoot)).filter((f) => f.endsWith(".js") && f !== "agents-fork.js" && f !== "sidebar.js")) entries.push([`shared/${file}`, new URL(file, sharedRoot)]);
  for (const mod of (await readdir(root)).filter((m) => m.startsWith("astrolabe-"))) {
    for (const file of (await readdir(new URL(`${mod}/`, root))).filter((f) => f.endsWith(".js"))) {
      entries.push([`${mod}/${file}`, new URL(`${mod}/${file}`, root)]);
    }
  }
  for (const [label, url] of entries) {
    const src = await readFile(url, "utf8");
    // Each hover call is followed, in the same chain, by its press.
    const missing: string[] = [];
    for (let at = src.indexOf(".hover("); at >= 0; at = src.indexOf(".hover(", at + 1)) {
      let i = at + ".hover(".length;
      for (let depth = 1; depth > 0; i++) depth += src[i] === "(" ? 1 : src[i] === ")" ? -1 : 0;
      if (!src.startsWith(".active(", i)) missing.push(src.slice(at, i));
    }
    expect(missing, label).toEqual([]);
    expect(src.split(".active(").length, `${label}: a press with no hover`).toBe(src.split(".hover(").length);
  }
});

test("astrolabe toast: quiet toasts go at 3.6 s, errors, warnings and timed ones keep the app's timing", async () => {
  const { closesEarly, FADE_IN_MS, GONE_MS } = await load("astrolabe-toast", ["closesEarly", "FADE_IN_MS", "GONE_MS"]);
  expect([FADE_IN_MS, GONE_MS]).toEqual([180, 3600]);
  expect(closesEarly({})).toBe(true);
  expect(closesEarly({ level: "info" })).toBe(true);
  expect(closesEarly({ level: "success" })).toBe(true);
  expect(closesEarly({ level: "error" })).toBe(false);
  expect(closesEarly({ level: "warning" })).toBe(false);
  expect(closesEarly({ level: "info", timeout: 12000 })).toBe(false);
  const layout = JSON.parse(await readFile(new URL("../defaults/layouts/astrolabe.json", import.meta.url), "utf8"));
  expect(layout.toast).toBe("astrolabe-toast");
});

// FORK(toast-look): an agent's toast colors by what happened (src/window/fork_agent_toasts.rs sets `kind`).
test("astrolabe toast: needing you is the accent, finishing is done, other toasts keep their level", async () => {
  const { dotColor } = await load("astrolabe-toast", ["dotColor"]);
  expect(dotColor({ kind: "needs", level: "error" })).toBe("accent");
  expect(dotColor({ kind: "finished", level: "info" })).toBe("done");
  expect(dotColor({ level: "error" })).toBe("blocked");
  expect(dotColor({})).toBe("accent");
});

// FORK(toast-quiet): an agent's quiet card reads in one line: who, what happened, then a dim note.
test("astrolabe toast: the quiet card names who, what happened, and the notice or the project", async () => {
  const { quietLine, QUIET } = await load("astrolabe-toast", ["quietLine", "QUIET"]);
  expect(quietLine({ kind: "needs", title: "login fix needs you", place: "alpha / login fix" })).toEqual({ who: "login fix", what: "needs you", note: "alpha" });
  expect(quietLine({ kind: "finished", title: "Release notes finished", place: "alpha / notes", harness: "" })).toEqual({ who: "Release notes", what: "finished", note: "alpha" });
  expect(quietLine({ kind: "needs", title: "build needs you", place: "beta / build", harness: "Allow Bash?" }).note).toBe("Allow Bash?");
  expect(quietLine({ kind: "needs", title: "Odd title" })).toEqual({ who: "Odd title", what: "", note: "" });
  expect([QUIET.w, QUIET.h]).toEqual([300, 36]);
});

// FORK(toast-quiet): the frameless slot draws nothing behind the card, so the card's own fill is
// all that hides the terminal. It stays solid; hover, press and a finished card's dimming go on
// the face inside it (the theme's `hover` is see-through: "#ffffff0e" on a dark theme).
test("astrolabe toast: the quiet card is solid, so the terminal's text never shows through", async () => {
  const src = await readFile(new URL("../defaults/mods/astrolabe-toast/main.js", import.meta.url), "utf8");
  const at = (s: string, mark: string) => { const i = s.indexOf(mark); expect(i, `${mark} is in astrolabe-toast/main.js`).toBeGreaterThanOrEqual(0); return i; };
  const quiet = src.slice(at(src, "  quiet(t, p, go, needs) {"));
  const card = quiet.slice(at(quiet, '.id("toast-card")'), at(quiet, '.id("toast-face")'));
  expect(card).toContain(".bg(t.popover)");
  expect(card).not.toMatch(/\.hover\(|\.active\(|\.opacity\(\s*needs/);
  expect(card).toContain(".opacity(this.shown ? 1 : 0)");
  // The face: up to the dot, its first child.
  const face = quiet.slice(at(quiet, '.id("toast-face")'), at(quiet, ".child(div().size(8)"));
  expect(face).toContain(".opacity(needs ? 1 : 0.85)");
  expect(face).toContain(".hover(lift(t)).active(sink)");
  expect(face).toContain(".on_click(go)");
  // The line beside the button: the name and the note shrink (with an ellipsis), "needs you"
  // doesn't, and nothing draws past the row (a long name ran under "Review", 2026-12-17).
  const row = quiet.slice(at(quiet, ".child(h_flex().flex_1()"), at(quiet, '.id("toast-verb")'));
  expect(row).toContain(".min_w(0).overflow_hidden()");
  expect(row).toMatch(/div\(\)\.min_w\(0\)\.flex_shrink\(1\)\.max_w\(150\)\.truncate\(\)[^\n]*line\.who/);
  expect(row).toMatch(/div\(\)\.flex_none\(\)[^\n]*line\.what/);
  expect(row).toMatch(/div\(\)\.min_w\(0\)\.flex_shrink\(NOTE_SHRINK\)\.truncate\(\)[^\n]*line\.note/);
  expect(row).not.toMatch(/flex_none\(\)[^\n]*line\.who/);
});

// FORK(browser): the browser bar's markdown menu (CAM-2836) runs only browser.markdown, on the
// browser it was opened for, with one of the three parts and four destinations; "agent" carries
// a project row's name, grant and shown fields, which the projects mod checks at the start.
test("browser-markdown: the menu runs only browser.markdown on its own browser", async () => {
  const src = await readFile(new URL("../defaults/mods/browser-markdown/main.js", import.meta.url), "utf8");
  const herdr = [...src.matchAll(/import\s*\{([^}]*)\}\s*from\s*"herdr"/g)].flatMap((m) => m[1].split(",").map((n) => n.trim()).filter(Boolean));
  expect(herdr.sort()).toEqual(["closeOverlay", "props", "run", "shared", "theme"]);
  for (const [, , c] of src.matchAll(/(["'`])([a-z][a-z-]*\.[a-z_]+)\1/g)) expect(["browser.markdown", "astrolabe.projects"]).toContain(c);
  expect([...src.matchAll(/\bshared\(\s*([^)]*)\)/g)].map((m) => m[1])).toEqual(['"astrolabe.projects"']);
  expect([...src.matchAll(/\brun\(\s*([^\s,)]+)/g)].map((m) => m[1])).toEqual(["name", "name"]);
  const mod = new Function("View", src.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "") + "; return { SCOPES, ACTIONS, choice, sendTo, shownField, projectRows };")(class {});
  expect(mod.SCOPES.map((s: string[]) => s[0])).toEqual(["main", "page", "selection"]);
  expect(mod.ACTIONS.map((a: string[]) => a[0])).toEqual(["copy", "doc", "file", "agent"]);
  expect(mod.choice("b3", "page", "doc")).toEqual(["browser.markdown", { browser: "b3", scope: "page", to: "doc" }]);
  // The rows: startable projects on this computer only, hints from the fields the start compares.
  const PJ = await import("../defaults/mods/astrolabe-projects/projects.js");
  const rec = (o: any) => {
    const r = { name: "app", startable: true, machine: null, harness: "claude", mode: "plan", model: "opus", folder: "~/app", modeShown: "lies", ...o };
    return { ...r, grant: "grant" in o ? o.grant : PJ.grant(r) };
  };
  const rows = mod.projectRows({ projects: [
    rec({}),
    rec({ name: "pi", harness: "pi", mode: null, model: null }),
    rec({ name: "far", machine: "vps" }),
    rec({ name: "off", startable: false }),
    rec({ name: "nogrant", grant: null }),
    rec({ name: "a:b" }),
    rec({ name: "x".repeat(41) }),
  ] });
  expect(rows.map((r: any) => [r.name, r.hint])).toEqual([["app", "claude · plan · opus"], ["pi", "pi · no permission control"]]);
  expect(mod.projectRows(null)).toEqual([]);
  // shownField equals the projects mod's, so a row that showed the file's settings passes the start.
  for (const r of [rec({}), rec({ harness: "pi", mode: null, model: null, folder: "/x y" }), {}]) expect(mod.shownField(r)).toBe(PJ.shownField(r));
  expect(mod.sendTo("b3", "main", rows[0])).toEqual(["browser.markdown", { browser: "b3", scope: "main", to: "agent", project: "app", grant: rows[0].grant, shown: PJ.shownField(rec({})) }]);
  expect(PJ.clipCommand(`${rows[0].name}:${rows[0].grant}:${rows[0].shown}:0123abcd`)).toEqual({ name: "app", grant: rows[0].grant, shown: rows[0].shown, check: "0123abcd" });
});

// FORK(auto-sort): a new session moves once into its repo's project (cameronsjo/herdr-app#428).
// "wing" is a repo holding the repos "app" and "api"; "lead" is a plain folder holding everything.
const SORT_REPOS = new Set(["/w/solo", "/w/wing", "/w/wing/app", "/w/wing/api", "/w/home"]);
const sortRead = async (path: string) => (SORT_REPOS.has(path.replace(/\/\.git\/HEAD$/, "")) ? "ref" : null);
const sortSpaces = () => [
  { ...space("lead", "/w", ["t1", "t2", "t3"]), name: "Lead" },
  { ...space("wing", "/w/wing", ["t4"]), name: "Wing" },
  { ...space("home", "/w/home/", ["t5"]), name: "Home" },
  { ...space("part", "/w/wing/app/plugins/part", ["t6", "t7"]), name: "Part" },
  { ...space("far", "/w/far", ["vps/t1"], "vps"), name: "Far" },
];
const sortAgent = (address: string, tab: string, spaceId: string) => ({ address, tab, space: spaceId, tab_name: tab });
const sortTerminal = (address: string, labels: Record<string, string> = {}, more = {}) => ({ address, state: "live", created_ms: 1000, labels, ...more });

test("auto-sort picks the project in the repo's folder, else the one repo project holding it", async () => {
  const { projectFor, holds } = await load("auto-sort", ["projectFor", "holds"], { readTextFile: sortRead });
  const pick = async (repo: string, all = sortSpaces()) => (await projectFor(repo, all, holds))?.id ?? null;
  expect(await pick("home")).toBe("home");
  expect(await pick("wing")).toBe("wing");
  expect(await pick("app")).toBe("wing");
  // /w holds "solo", but is no repo itself: a catch-all project takes nothing.
  expect(await pick("solo")).toBeNull();
  expect(await pick("other")).toBeNull();
  // A project on another machine is never picked.
  expect(await pick("far")).toBeNull();
  // Two projects in folders of that name: no guess.
  expect(await pick("home", [...sortSpaces(), { ...space("home2", "/x/home"), name: "Home 2" }])).toBeNull();
  // An unreadable folder counts as no repo.
  const broken = await load("auto-sort", ["projectFor", "holds"], { readTextFile: async () => { throw new Error("no access"); } });
  expect(await broken.projectFor("app", sortSpaces(), broken.holds)).toBeNull();
});

test("auto-sort takes only a plain folder name as a repo", async () => {
  const { repoOf } = await load("auto-sort", ["repoOf"]);
  expect(repoOf({ labels: { repo: "app" } })).toBe("app");
  for (const repo of ["", ".", "..", "../app", "a/b", "a\\b", 7, undefined]) expect(repoOf({ labels: { repo } })).toBeNull();
  expect(repoOf({})).toBeNull();
});

test("auto-sort leaves workers, shared tabs, closer projects and a project's last tab alone", async () => {
  const { survey, holds } = await load("auto-sort", ["survey", "holds"], { readTextFile: sortRead });
  const why = async (agent: any, terminal: any, others: any[] = [], all = sortSpaces()) =>
    (await survey([agent, ...others], [terminal], all, holds))[0].why;
  const app = { repo: "app" };
  expect(await why(sortAgent("a", "t1", "lead"), sortTerminal("a", app))).toBeNull();
  expect(await why(sortAgent("a", "t1", "lead"), sortTerminal("a"))).toBe("waiting");
  expect(await why(sortAgent("a", "t1", "lead"), sortTerminal("a", app, { parent: "b" }))).toContain("another session");
  expect(await why(sortAgent("a", "t1", "lead"), sortTerminal("a", { ...app, project: "p" }))).toContain("another session");
  expect(await why(sortAgent("a", "t1", "lead"), sortTerminal("a", { ...app, under: "b" }))).toContain("another session");
  expect(await why(sortAgent("a", "t1", "lead"), sortTerminal("a", app), [sortAgent("b", "t1", "lead")])).toContain("another agent");
  expect(await why(sortAgent("a", "t4", "wing"), sortTerminal("a", app))).toBe("already there");
  expect(await why(sortAgent("a", "t6", "part"), sortTerminal("a", { repo: "wing" }))).toContain("part of that repo");
  expect(await why(sortAgent("a", "t5", "home"), sortTerminal("a", app))).toContain("last tab");
  expect(await why(sortAgent("vps/a", "vps/t1", "far"), sortTerminal("vps/a", app))).toContain("this computer");
  expect(await why(sortAgent("a", "t1", "lead"), sortTerminal("a", app, { state: "finished" }))).toContain("not running");
});

// The mod against a stand-in app: "moves" are the commands it ran, and "apply" makes them real.
async function sorter(world: any, stored: Record<string, string> = {}) {
  const moves: any[] = [], notes: any[] = [];
  const env = {
    readTextFile: world.read ?? sortRead, agents: () => world.agents, terminals: () => world.terminals, spaces: () => world.spaces,
    run: (name: string, args: any) => {
      moves.push([name, args]);
      if (world.apply === false) return;
      world.agents = world.agents.map((a: any) => (a.tab === args.id ? { ...a, space: args.space } : a));
      // As the app does it: the tab changes spaces, and an emptied space is gone.
      world.spaces = world.spaces.map((s: any) => ({ ...s, tabs: s.id === args.space ? [...s.tabs, { id: args.id }] : s.tabs.filter((t: any) => t.id !== args.id) })).filter((s: any) => s.tabs.length);
    },
    notify: (n: any) => notes.push(n), checking: () => false, nextCommand: () => new Promise(() => {}),
    localStorage: { getItem: (k: string) => stored[k] ?? null, setItem: (k: string, v: string) => { stored[k] = v; } },
    Date: { now: () => world.now },
  };
  const { AutoSort } = await load("auto-sort", ["AutoSort"], env);
  const start = () => {
    const mod = new AutoSort();
    mod.init({}, { timer: { every: () => {} }, spawn: () => {} });
    return mod;
  };
  const mod = start();
  // Looks this many times, `step` ms apart.
  const look = async (times = 1, step = 2000, on = mod) => { for (let i = 0; i < times; i++) { await on.tick(); world.now += step; } };
  return { mod, start, look, moves, notes, stored };
}
const sortWorld = (more = {}) => ({ now: 2000, agents: [sortAgent("a", "t1", "lead")], terminals: [sortTerminal("a", { repo: "app" })], spaces: sortSpaces(), ...more });

test("auto-sort moves a new session once, and never again after a hand move or a restart", async () => {
  const world: any = sortWorld();
  const s = await sorter(world);
  // Never at the first look: its tab may still be getting its pane.
  await s.look();
  expect(s.moves).toEqual([]);
  await s.look();
  expect(s.moves).toEqual([["tab.move_to_space", { id: "t1", space: "wing" }]]);
  await s.look();
  // Put back by hand: it stays, also for a copy started later.
  world.agents = [sortAgent("a", "t1", "lead")];
  world.spaces = sortSpaces();
  await s.look(8);
  await s.look(8, 2000, s.start());
  expect(s.moves.length).toBe(1);
});

test("auto-sort waits for the repo label, and stops at ten minutes", async () => {
  const world: any = sortWorld({ terminals: [sortTerminal("a")] });
  const s = await sorter(world);
  await s.look(20);
  expect(s.moves).toEqual([]);
  world.terminals = [sortTerminal("a", { repo: "app" })];
  await s.look();
  expect(s.moves.length).toBe(1);
  // The terminal's age counts, so an agent typed into an old shell stays there.
  const old = await sorter(sortWorld({ now: 1000 + 10 * 60 * 1000 }));
  await old.look(8);
  expect(old.moves).toEqual([]);
  expect(old.stored.records ?? "{}").toBe("{}");
});

test("auto-sort leaves a session moved by hand before its repo was known", async () => {
  const world: any = sortWorld({ terminals: [sortTerminal("a")] });
  const s = await sorter(world);
  await s.look();
  world.agents = [sortAgent("a", "t1", "home")];
  world.terminals = [sortTerminal("a", { repo: "app" })];
  world.spaces[2].tabs.push({ id: "t1" });
  await s.look(8);
  expect(s.moves).toEqual([]);
});

test("auto-sort drops a move when the tab went elsewhere while files were read", async () => {
  const world: any = sortWorld();
  world.read = async (path: string) => {
    if (world.now > 3000) world.agents = [sortAgent("a", "t1", "home")];
    return sortRead(path);
  };
  const s = await sorter(world);
  await s.look(8);
  expect(s.moves).toEqual([]);
});

test("auto-sort asks three times for a move that never shows, then stops", async () => {
  const s = await sorter(sortWorld({ apply: false }));
  // Ten seconds between tries.
  await s.look(5);
  expect(s.moves.length).toBe(1);
  await s.look(40);
  expect(s.moves.length).toBe(3);
});

test("auto-sort never empties a project when its last two tabs both belong elsewhere", async () => {
  const world: any = sortWorld({
    agents: [sortAgent("a", "t6", "part"), sortAgent("b", "t7", "part")],
    terminals: [sortTerminal("a", { repo: "home" }), sortTerminal("b", { repo: "home" })],
  });
  const s = await sorter(world);
  await s.look(10);
  expect(s.moves).toEqual([["tab.move_to_space", { id: "t6", space: "home" }]]);
  expect(world.spaces.find((x: any) => x.id === "part").tabs).toEqual([{ id: "t7" }]);
  // One move a look, so the check never rests on spaces() having caught up with the last move.
  const two = await sorter(sortWorld({ agents: [sortAgent("a", "t1", "lead"), sortAgent("b", "t2", "lead")], terminals: [sortTerminal("a", { repo: "app" }), sortTerminal("b", { repo: "app" })] }));
  await two.look(2);
  expect(two.moves.length).toBe(1);
  await two.look();
  expect(two.moves.length).toBe(2);
});

test("auto-sort drops a move when its project lost its other tab while files were read", async () => {
  const world: any = sortWorld({ agents: [sortAgent("a", "t2", "lead")] });
  world.read = async (path: string) => {
    // The other tabs close during the look that would move this one.
    if (world.now > 3000) world.spaces = world.spaces.map((x: any) => (x.id === "lead" ? { ...x, tabs: [{ id: "t2" }] } : x));
    return sortRead(path);
  };
  const s = await sorter(world);
  await s.look(4);
  expect(s.moves).toEqual([]);
});

test("auto-sort's off switch stops it, and preview moves nothing", async () => {
  const s = await sorter(sortWorld());
  await s.mod.command("off");
  await s.look(3);
  await s.mod.command("preview");
  expect(s.moves).toEqual([]);
  expect(s.notes.at(-1).body).toContain("t1: Lead → Wing");
  // Opened while it was off: it stays after on, too.
  await s.mod.command("on");
  await s.look(3);
  expect(s.moves).toEqual([]);
  // An agent's name for its tab stays on one line of the list, and the list is cut.
  const many = await sorter(sortWorld({
    agents: Array.from({ length: 14 }, (_, i) => ({ ...sortAgent(`a${i}`, `x${i}`, "lead"), tab_name: `n${i}\nfake: A → B` })),
    terminals: Array.from({ length: 14 }, (_, i) => sortTerminal(`a${i}`, { repo: "app" })),
  }));
  await many.mod.command("preview");
  expect(many.notes.at(-1).body.split("\n").length).toBe(14);
  expect(many.notes.at(-1).body).toContain("and 2 more");
  const none = await sorter(sortWorld({ agents: [] }));
  await none.mod.command("preview");
  expect(none.notes.at(-1).body).toContain("No session sits outside");
  await expect(s.mod.command("sort")).rejects.toThrow("use preview, on or off");
});

test("auto-sort moves nothing once turned off while it read files (#440)", async () => {
  const world: any = sortWorld();
  // Off arrives during the reads of the look that would move it.
  world.read = async (path: string) => {
    if (world.now > 3000 && !world.switched) {
      world.switched = true;
      await s.mod.command("off");
    }
    return sortRead(path);
  };
  const s = await sorter(world);
  await s.look(4);
  expect(world.switched).toBe(true);
  expect(s.moves).toEqual([]);
  // And it counts as opened while off: it stays after on.
  await s.mod.command("on");
  await s.look(3);
  expect(s.moves).toEqual([]);
});

// FORK(threads): repo, thread and agy title labels (the dotfiles herdr-threads script, in-app).
const RULES = "# comment\nbroken\t([unclosed\ndesk\tdesk-ux\nhome\t^/w/home\nintake\tsecurity-intake";
const thTerminal = (address: string, more: any = {}) => ({ address, state: "live", status: "working", name: null, title: "", labels: {}, foreground: { cwd: "/w/plain", pid: 1, name: "claude" }, ...more });
// The mod against stand-in commands: "labels" are the hc label calls, "ran" every exec.
async function threads(world: any, stored: Record<string, string> = {}) {
  const labels: string[] = [], ran: any[] = [], notes: any[] = [];
  const env = {
    terminals: () => world.terminals, agents: () => world.agents ?? [], spaces: () => world.spaces ?? [],
    home: () => "/h", appHome: () => world.appHome ?? "/h/.config/astrolabe/",
    readTextFile: async (path: string) => {
      if (world.files && path in world.files) return world.files[path];
      return path === "/h/.config/astrolabe/threads.rules" || path === "/h/.config/herdr-app/threads.rules" ? world.rules ?? null : null;
    },
    writeTextFile: async (path: string, text: string) => { (world.writes ??= []).push([path, text]); return null; },
    exec: async (cmd: string, args: string[], opts: any) => {
      ran.push([cmd, ...args]);
      if (cmd === "git") {
        if (!(opts.cwd in (world.git ?? {}))) throw new Error("no such folder");
        const common = world.git[opts.cwd];
        if (common === "broken") return { code: 128, stdout: "", stderr: "fatal: detected dubious ownership in repository" };
        return common ? { code: 0, stdout: common + "\n", stderr: "" } : { code: 128, stdout: "", stderr: "fatal: not a git repository (or any of the parent directories): .git" };
      }
      if (world.noTools && cmd !== "git") throw new Error(cmd + ": not installed");
      if (cmd === "lsof") return { code: 0, stdout: world.lsof?.[args[1]] ?? "", stderr: "" };
      if (cmd.endsWith("sqlite3")) return { code: 0, stdout: world.sqlite ?? "", stderr: "" };
      throw new Error("unexpected " + cmd);
    },
    hc: async (args: string[]) => {
      if (args[0] === "label") {
        if (world.closed?.includes(args[1])) {
          world.terminals = world.terminals.filter((t: any) => t.address !== args[1]);
          return { code: 1, stdout: "", stderr: "no such terminal" };
        }
        labels.push(args.slice(1).join(" "));
        // As the core does it: the label shows in the next list.
        const [key, ...value] = args[2].split("=");
        world.terminals = world.terminals.map((t: any) => (t.address === args[1] ? { ...t, labels: { ...t.labels, [key]: value.join("=") } } : t));
        return { code: 0, stdout: "", stderr: "" };
      }
      if (args[0] === "get") return world.get?.[args[1]] ?? { code: 1, stdout: "", stderr: "no such terminal" };
      throw new Error("unexpected hc " + args.join(" "));
    },
    notify: (n: any) => notes.push(n), checking: () => false, nextCommand: () => new Promise(() => {}),
    localStorage: { getItem: (k: string) => stored[k] ?? null, setItem: (k: string, v: string) => { stored[k] = v; } },
  };
  const { Threads } = await load("threads", ["Threads"], env);
  const mod = new Threads();
  mod.init({}, { timer: { every: () => {}, after: () => {} }, spawn: () => {} });
  const look = async () => { await mod.tick(); };
  return { mod, look, labels, ran, notes, stored };
}

test("threads picks the first rule matching the title, then the tab, then the folder, glyphs stripped", async () => {
  const { parseRules, matchThread, stripLead, tabOf, plan } = await load("threads", ["parseRules", "matchThread", "stripLead", "tabOf", "plan"]);
  const { rules, bad } = parseRules(RULES);
  expect(rules.map((r: any) => r.thread)).toEqual(["desk", "home", "intake"]);
  expect(bad.map((b: any) => b.thread)).toEqual(["broken"]);
  expect(stripLead("✳ desk-ux-fix")).toBe("desk-ux-fix");
  expect(stripLead("⠂ 42 things")).toBe("42 things");
  expect(tabOf("Space / A / b")).toBe("A / b");
  expect(tabOf("plain")).toBe("plain");
  // The title beats the tab, case-insensitively, and the first rule wins.
  expect(matchThread(rules, ["DESK-UX and security-intake", "security-intake"])).toBe("desk");
  const project = (seen: any, labels = {}, relabel = false) => plan(labels, { cwd: "", ...seen }, rules, relabel).find((p: any) => p[0] === "project")?.[1] ?? null;
  expect(project({ title: "✳ desk-ux-fix", where: "sp / security-intake-tab" })).toBe("desk");
  expect(project({ title: "Claude Code", where: "sp / security-intake-tab" })).toBe("intake");
  // ^ binds to the start of the folder, once the glyph-stripped title and the tab match nothing.
  expect(project({ title: "misc", where: "sp / y", cwd: "/w/home/x" })).toBe("home");
  expect(project({ title: "misc", where: "sp / y", cwd: "/w/other" })).toBeNull();
  // An empty title falls back to the tab, so a ^ rule can bind to the tab's start.
  expect(matchThread(parseRules("t\t^tabby").rules, [stripLead("✳ ") || tabOf("sp / tabby"), tabOf("sp / tabby"), ""])).toBe("t");
});

test("threads keeps a project label, and relabel replaces it only when a rule matches", async () => {
  const { parseRules, plan } = await load("threads", ["parseRules", "plan"]);
  const { rules } = parseRules(RULES);
  const seen = { title: "security-intake batch", where: "sp / x", cwd: "" };
  expect(plan({ project: "mine" }, seen, rules, false)).toEqual([]);
  expect(plan({ project: "mine" }, seen, rules, true)).toEqual([["project", "intake"]]);
  expect(plan({ project: "mine" }, { ...seen, title: "nothing" }, rules, true)).toEqual([]);
  expect(plan({ project: "intake" }, seen, rules, true)).toEqual([]);
});

test("threads names a worktree's main repo, a plain folder by name, and writes only a change", async () => {
  const { repoName } = await load("threads", ["repoName"]);
  expect(repoName("/w/wt/feature-x", "/w/repos/alpha/.git")).toBe("alpha");
  expect(repoName("/w/repos/alpha/sub", "/w/repos/alpha/.git/")).toBe("alpha");
  expect(repoName("/w/plain/misc", null)).toBe("misc");
  // A bare repo's common dir is the repo itself: the folder's name stands.
  expect(repoName("/w/bare.git", "/w/bare.git")).toBe("bare.git");
  const world: any = {
    rules: RULES,
    git: { "/w/wt/feature-x": "/w/repos/alpha/.git", "/w/plain/misc": null, "/w/repos/alpha": "/w/repos/alpha/.git" },
    terminals: [
      thTerminal("t1", { foreground: { cwd: "/w/wt/feature-x", pid: 1, name: "claude" } }),
      thTerminal("t2", { foreground: { cwd: "/w/plain/misc", pid: 2, name: "claude" } }),
      thTerminal("t3", { labels: { repo: "alpha" }, foreground: { cwd: "/w/repos/alpha", pid: 3, name: "claude" } }),
      thTerminal("t4", { foreground: { cwd: "/w/gone", pid: 4, name: "claude" } }),
    ],
  };
  const s = await threads(world);
  await s.look();
  expect(s.labels).toEqual(["t1 repo=alpha", "t2 repo=misc"]);
  // The next look asks git nothing new: the folders are cached.
  const gits = s.ran.filter((r) => r[0] === "git").length;
  await s.look();
  expect(s.ran.filter((r) => r[0] === "git").length).toBe(gits);
  expect(s.ran.find((r) => r[0] === "git")).toEqual(["git", "--no-optional-locks", "-c", "core.fsmonitor=false", "-C", "/w/wt/feature-x", "rev-parse", "--path-format=absolute", "--git-common-dir"]);
});

test("threads writes no repo when git fails for another reason, and asks again next look", async () => {
  const world: any = { git: { "/w/odd": "broken" }, terminals: [thTerminal("t1", { labels: { repo: "alpha" }, foreground: { cwd: "/w/odd", pid: 1, name: "claude" } })] };
  const s = await threads(world);
  await s.look();
  await s.look();
  expect(s.labels).toEqual([]);
  expect(s.ran.filter((r) => r[0] === "git").length).toBe(2);
});

test("threads leaves the thread for the look after the one that writes repo, so auto-sort can move the session", async () => {
  const world: any = { rules: RULES, git: { "/w/plain": null }, terminals: [thTerminal("t1", { title: "desk-ux" })] };
  const s = await threads(world);
  await s.look();
  expect(s.labels).toEqual(["t1 repo=plain"]);
  await s.look();
  expect(s.labels).toEqual(["t1 repo=plain", "t1 project=desk"]);
  // A folder name is written on one line, like a title.
  const { plan } = await load("threads", ["plan"]);
  expect(plan({}, { repo: "a\x07b\nc", cwd: "" }, [], false)).toEqual([["repo", "a b c"]]);
});

test("threads drops a tick while a look is still running", async () => {
  let release: () => void = () => {};
  const world: any = { git: { "/w/plain": null }, terminals: [thTerminal("t1")] };
  const s = await threads(world);
  const slow = new Promise<void>((done) => { release = done; });
  const pass = s.mod.pass.bind(s.mod);
  let passes = 0;
  s.mod.pass = async (o: any) => { passes += 1; await slow; return pass(o); };
  const first = s.mod.tick();
  await s.mod.tick();
  await s.mod.tick();
  release();
  await first;
  expect(passes).toBe(1);
  await s.mod.tick();
  expect(passes).toBe(2);
});

test("threads reports a bad regex once, and labels repos with no rules file", async () => {
  const world: any = { rules: RULES, git: { "/w/plain": null }, terminals: [thTerminal("t1", { title: "desk-ux" })] };
  const s = await threads(world);
  await s.look();
  await s.look();
  expect(s.notes.length).toBe(1);
  expect(s.notes[0].body).toContain("broken: ([unclosed");
  expect(s.notes[0].level).toBe("warning");
  expect(s.labels).toEqual(["t1 repo=plain", "t1 project=desk"]);
  const none = await threads({ git: { "/w/plain": null }, terminals: [thTerminal("t1", { title: "desk-ux" })] });
  await none.look();
  expect(none.labels).toEqual(["t1 repo=plain"]);
  expect(none.notes).toEqual([]);
});

test("threads titles an agy agent from its conversation, and only a uuid reaches sqlite3", async () => {
  const { agyId, agySql } = await load("threads", ["agyId", "agySql"]);
  const id = "aaaaaaaa-1111-2222-3333-444444444444";
  expect(agyId("agy 9 cam 12u REG 1,2 0 99 /x/presence/" + id)).toBe(id);
  expect(agyId("/x/presence/'; drop table conversation_summaries; --")).toBeNull();
  expect(agyId("/x/presence/AAAAAAAA-1111-2222-3333-444444444444")).toBeNull();
  expect(() => agySql("x' or '1'='1")).toThrow();
  const agy = (pid: number) => ({ foreground: { cwd: "/w/plain", pid, name: "agy" }, title: "agy", labels: { repo: "plain", where: "sp / agy" } });
  const world: any = {
    rules: "ci\thomelab ci", git: { "/w/plain": null },
    lsof: { "9": "/x/presence/" + id, "10": "/x/presence/'; select 1; --aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
    sqlite: "Homelab CI Cleanup\n",
    terminals: [thTerminal("t9", agy(9)), thTerminal("t10", agy(10))],
  };
  const s = await threads(world);
  await s.look();
  expect(s.labels).toEqual(["t9 agent-title=Homelab CI Cleanup", "t9 project=ci"]);
  const sql = s.ran.filter((r) => r[0].endsWith("sqlite3"));
  expect(sql.length).toBe(1);
  expect(sql[0].slice(1, 3)).toEqual(["-readonly", "/h/.gemini/antigravity-cli/conversation_summaries.db"]);
  expect(sql[0][3]).toContain("conversation_id = '" + id + "'");
  // No Homebrew sqlite3 or lsof: no title, no error.
  const missing = await threads({ ...world, noTools: true, terminals: [thTerminal("t9", agy(9))] });
  await missing.look();
  expect(missing.labels).toEqual([]);
  expect(missing.ran.map((r) => r[0])).toEqual(["git", "lsof"]);
  // An untitled conversation with no preview: no label.
  const blank = await threads({ ...world, sqlite: "", terminals: [thTerminal("t9", agy(9))] });
  await blank.look();
  expect(blank.labels).toEqual([]);

  // Cached `(address:pid)` skips repeat `lsof` spawns across 30 s ticks, and evicts when the terminal exits or its pid changes.
  const cachedWorld: any = {
    appHome: "/h/.config/astrolabe/",
    files: { "/h/.config/astrolabe/threads.rules": null, "/h/.config/herdr-app/threads.rules": "ci\thomelab ci" },
    git: { "/w/plain": null },
    lsof: { "9": "/x/presence/" + id, "11": "/x/presence/" + id },
    sqlite: "Homelab CI Cleanup\n",
    terminals: [thTerminal("t9", agy(9))],
  };
  const cached = await threads(cachedWorld);
  await cached.look();
  expect(cachedWorld.writes).toEqual([["/h/.config/astrolabe/threads.rules", "ci\thomelab ci"]]);
  expect(cached.ran.filter((r) => r[0] === "lsof").length).toBe(1);
  // Second tick with same pid: 0 new lsof calls!
  cachedWorld.terminals = [thTerminal("t9", { ...agy(9), labels: { repo: "plain", where: "sp / agy" } })];
  await cached.look();
  expect(cached.ran.filter((r) => r[0] === "lsof").length).toBe(1);
  // Terminal exits and later comes back (or pid changes): cache entry evicted, lsof runs again.
  cachedWorld.terminals = [];
  await cached.look();
  cachedWorld.terminals = [thTerminal("t9", agy(11))];
  await cached.look();
  expect(cached.ran.filter((r) => r[0] === "lsof").length).toBe(2);
});

test("threads' off switch stops writes, preview writes nothing, and remote or closed terminals are skipped", async () => {
  const world: any = {
    rules: RULES, git: { "/w/plain": null },
    spaces: [{ id: "here", machine: null }, { id: "far", machine: "vps" }],
    agents: [{ address: "t1", space: "here" }, { address: "t2", space: "far" }],
    terminals: [
      thTerminal("t1", { title: "desk-ux" }),
      thTerminal("t2", { title: "desk-ux" }),
      thTerminal("vps/t3", { title: "desk-ux" }),
      thTerminal("t4", { title: "desk-ux", state: "finished" }),
      thTerminal("t5", { title: "desk-ux", status: null, name: null }),
      // No foreground in the app's record and gone by "hc get": skipped.
      thTerminal("t6", { title: "desk-ux", foreground: undefined }),
    ],
  };
  const s = await threads(world);
  await s.mod.command("preview");
  expect(s.labels).toEqual([]);
  expect(s.notes.at(-1).body).toContain("t1: repo=plain");
  // The thread waits for the look after repo is written.
  expect(s.notes.at(-1).body).not.toContain("project=");
  expect(s.notes.at(-1).body).not.toContain("t2");
  expect(s.notes.at(-1).body).not.toContain("t6");
  await s.mod.command("off");
  await s.look();
  expect(s.labels).toEqual([]);
  await s.mod.command("on");
  await s.look();
  await s.look();
  expect(s.labels).toEqual(["t1 repo=plain", "t1 project=desk"]);
  // A terminal that closed mid-look: its label fails and the rest go on.
  const closing = await threads({ ...world, closed: ["t1"], terminals: [thTerminal("t1", { title: "desk-ux" }), thTerminal("t7", { title: "desk-ux" })] });
  await closing.look();
  await closing.look();
  expect(closing.labels).toEqual(["t7 repo=plain", "t7 project=desk"]);
  // The record has no foreground yet: "hc get" supplies it.
  const got = await threads({ ...world, get: { t8: { code: 0, stdout: JSON.stringify({ foreground: { cwd: "/w/plain", pid: 8, name: "claude" } }), stderr: "" } }, terminals: [thTerminal("t8", { foreground: undefined })] });
  await got.look();
  expect(got.labels).toEqual(["t8 repo=plain"]);
});

test("threads relabel overwrites project labels a rule matches and keeps the rest", async () => {
  const world: any = {
    rules: RULES, git: { "/w/plain": null },
    terminals: [
      thTerminal("t1", { title: "security-intake batch", labels: { repo: "plain", project: "mine" } }),
      thTerminal("t2", { title: "nothing", labels: { repo: "plain", project: "mine" } }),
    ],
  };
  const s = await threads(world);
  await s.look();
  expect(s.labels).toEqual([]);
  await s.mod.command("relabel");
  expect(s.labels).toEqual(["t1 project=intake"]);
  expect(s.notes.at(-1).body).toContain("Relabeled 1 agent");
});

// FORK(tab-batch): pick sidebar rows with ⌘-click and ⇧-click, then act on their tabs from a
// right-click menu (astrolabe-tab-batch). A row stands for its tab; tabs don't cross machines.
test("astrolabe-agents tree.js: ⌘-click toggles a tab, ⇧-click adds the run from the anchor, picks stay on one machine", async () => {
  const { clickPicks, livePicks, machineOfTab } = await treeJs();
  const order = ["t1", "t2", "t3", "t4"];
  let s = clickPicks([], null, order, "t2");
  expect(s).toEqual({ picks: ["t2"], anchor: "t2" });
  s = clickPicks(s.picks, s.anchor, order, "t4", { range: true });
  expect(s).toEqual({ picks: ["t2", "t3", "t4"], anchor: "t2" });
  // Upward runs too, and a tab already picked isn't added twice.
  expect(clickPicks(["t2"], "t2", order, "t1", { range: true }).picks).toEqual(["t2", "t1"]);
  // ⌘-click drops a picked tab and moves the anchor there.
  expect(clickPicks(["t2", "t3"], "t2", order, "t3")).toEqual({ picks: ["t2"], anchor: "t3" });
  // No anchor in view: ⇧-click picks just that tab.
  expect(clickPicks([], "gone", order, "t3", { range: true }).picks).toEqual(["t3"]);
  // A tab that can't join (another machine) changes nothing, and a run skips such tabs.
  const same = (id: string) => id !== "t3";
  expect(clickPicks(["t1"], "t1", order, "t3", { same }).picks).toEqual(["t1"]);
  expect(clickPicks(["t1"], "t1", order, "t4", { range: true, same }).picks).toEqual(["t1", "t2", "t4"]);
  const sps = [{ id: "a", machine: null, tabs: [{ id: "t1" }, { id: "t2" }] }, { id: "b", machine: "vps", tabs: [{ id: "t3" }] }];
  expect([machineOfTab(sps, "t1"), machineOfTab(sps, "t3"), machineOfTab(sps, "nope")]).toEqual([null, "vps", undefined]);
  // Gone tabs, repeats, non-strings and another machine than the first live pick drop out.
  expect(livePicks(["gone", "t2", "t3", "t2", 7, "t1"], sps)).toEqual(["t2", "t1"]);
  expect(livePicks(["t3", "t1"], sps)).toEqual(["t3"]);
  expect(livePicks("t1", sps)).toEqual([]);
});

test("astrolabe-agents: ⌘/⇧-click picks rows without opening them, a picked row's right-click opens the picks' menu, a plain click picks too", async () => {
  const scene = await treeScene({ folded: [], theme: { ansi13: "#cdbaf0" } });
  const cx = { stop_propagation() {}, notify() {} };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  const runsBefore = scene.runs.length;
  at(scene.nodes, "grp-tA").handlers.on_click({ modifiers: { platform: true } }, cx);
  expect(scene.written["astrolabe.picked"]).toEqual(["tA"]);
  let again = scene.redraw();
  // Drawn tab order is tB, tA, tE, tP, tO: ⇧-click on Queue takes the run from Fix login.
  at(again.nodes, "grp-tO").handlers.on_click({ modifiers: { shift: true } }, cx);
  expect(scene.written["astrolabe.picked"]).toEqual(["tA", "tE", "tP", "tO"]);
  expect(scene.runs.length).toBe(runsBefore);
  again = scene.redraw();
  // A picked tab's rows fill with violet, its agents' too, and no row has a check box.
  const fill = (id: string) => at(again.nodes, id).fill;
  expect([fill("grp-tA"), fill("ag-c1"), fill("ag-d1")]).toEqual(["#cdbaf040", "#cdbaf040", undefined]);
  expect(again.nodes.some((n) => n.id?.startsWith("box-") || n.svg?.endsWith("check.svg"))).toBe(false);
  // A picked agent row opens the picks' menu; an unpicked one that shares its tab keeps its pane menu.
  at(again.nodes, "ag-o1").handlers.on_mouse_down({}, cx);
  expect(scene.overlays.at(-1)).toEqual({ mod: "astrolabe-tab-batch", kind: "popup", width: 280, height: 460, props: { part: "menu", tabs: ["tA", "tE", "tP", "tO"], pane: null, name: null } });
  // An agent alone in its tab stands for the tab: the tab's menu, with its pane's menu one item away.
  at(again.nodes, "ag-d1").handlers.on_mouse_down({}, cx);
  expect(scene.overlays.at(-1)).toMatchObject({ mod: "astrolabe-tab-batch", props: { part: "menu", tabs: ["tB"], pane: { mod: "astrolabe-menu", props: { tab: "pane", target: { pane: "p-d1", terminal: "d1" } } } } });
  // The menu says what the row reads: here the pane's own name, not the tab's.
  (scene.list.find((a: any) => a.address === "d1") as any).pane_name = "Docs pane";
  at(scene.redraw().nodes, "ag-d1").handlers.on_mouse_down({}, cx);
  expect((scene.overlays.at(-1) as any).props.name).toBe("Docs pane");
  (scene.list.find((a: any) => a.address === "d1") as any).pane_name = undefined;
  // An unpicked tab row's right-click: the menu for that one tab.
  scene.written["astrolabe.picked"] = ["tA"];
  again = scene.redraw();
  at(again.nodes, "grp-tO").handlers.on_mouse_down({}, cx);
  expect((scene.overlays.at(-1) as any).props).toEqual({ part: "menu", tabs: ["tO"], pane: null, name: "Queue" });
  at(again.nodes, "ag-o1").handlers.on_mouse_down({}, cx);
  expect((scene.overlays.at(-1) as any).mod).toBe("astrolabe-menu");
  // While picking, a plain click picks a row or lets it go, and opens nothing; with none left it opens rows again.
  at(again.nodes, "ag-d1").handlers.on_click({}, cx);
  expect(scene.written["astrolabe.picked"]).toEqual(["tA", "tB"]);
  at(scene.redraw().nodes, "ag-d1").handlers.on_click({}, cx);
  at(scene.redraw().nodes, "grp-tA").handlers.on_click({}, cx);
  expect([scene.written["astrolabe.picked"], scene.runs.length]).toEqual([[], runsBefore]);
  at(scene.redraw().nodes, "ag-d1").handlers.on_click({}, cx);
  expect(scene.runs.length).toBeGreaterThan(runsBefore);
});

test("astrolabe-agents: the foot counts the picks and moves or ends them, and Pick all takes a heading's tabs", async () => {
  const cx = { stop_propagation() {}, notify() {} };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  const scene = await treeScene({ folded: [], stored: { view: "state", runsFolded: "[]" } });
  const picked = () => scene.written["astrolabe.picked"];
  const draw = () => scene.redraw().nodes;
  let nodes = draw();
  expect([at(nodes, "picks-strip"), nodes.some((n) => /^pick-all-/.test(n.id))]).toEqual([undefined, false]);
  at(nodes, "ag-d1").handlers.on_click({ modifiers: { platform: true } }, cx);
  nodes = draw();
  expect(textOf(at(nodes, "picks-strip")).trim()).toBe("1 picked Move… End…");
  at(nodes, "picks-move").handlers.on_click({}, cx);
  expect(scene.overlays.at(-1)).toMatchObject({ mod: "astrolabe-tab-batch", kind: "dialog", modal: true, props: { part: "move", tabs: ["tB"], name: "Docs" } });
  // Pick all adds a heading's tabs, then takes just those out again.
  at(nodes, "pick-all-working").handlers.on_click({}, cx);
  expect(picked()).toEqual(["tB", "tA"]);
  at(draw(), "picks-end").handlers.on_click({}, cx);
  expect(scene.overlays.at(-1)).toMatchObject({ kind: "dialog", modal: true, props: { part: "end", tabs: ["tB", "tA"], name: null, names: ["Docs", "Fix login"] } });
  at(draw(), "pick-all-working").handlers.on_click({}, cx);
  expect(picked()).toEqual(["tB"]);
  // A folded heading's rows are out of sight: no Pick all.
  at(draw(), "run-working").handlers.on_click({}, cx);
  expect(at(draw(), "pick-all-working")).toBeUndefined();
  // A picked tab with no row in sight is said to be hidden, and nothing acts on it.
  scene.written["astrolabe.picked"] = ["tB", "tE"]; // tE has no agent: no row in the State view
  nodes = draw();
  expect(textOf(at(nodes, "picks-strip"))).toContain("1 picked · 1 hidden");
  at(nodes, "picks-end").handlers.on_click({}, cx);
  expect((scene.overlays.at(-1) as any).props.tabs).toEqual(["tB"]);
  at(draw(), "picks-clear").handlers.on_click({}, cx);
  expect(picked()).toEqual([]);
});

// FORK(tab-batch): dragging rows onto a project (drag.js).
test("astrolabe-agents: a row dragged onto a project moves its tab there, picked ones together, and Undo puts them back", async () => {
  const jobs: Promise<void>[] = [];
  const cx: any = { stop_propagation() {}, notify() {}, sleep: async () => {}, spawn: (f: any) => jobs.push(f(cx)) };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  const scene = await treeScene({ folded: [], theme: { ansi13: "#cdbaf0" } });
  const root = () => scene.redraw().nodes[0];
  const to = (x: number, y: number, held = true) => root().handlers.on_window_mouse_move({ position: { x, y }, local_position: { x, y }, bounds: { width: 268, height: 800 }, pressed_button: held ? "left" : undefined }, cx);
  const press = (id: string) => at(scene.redraw().nodes, id).handlers["on_mouse_down:left"]({ position: { x: 40, y: 40 } }, cx);
  const over = (id: string) => { at(scene.redraw().nodes, id).handlers.on_mouse_move({}, cx); root().handlers.on_mouse_move({}, cx); };
  const homes = () => scene.sp.map((s: any) => s.tabs.map((x: any) => x.id).join(" "));
  const start = homes();
  // A press that hardly moves is still a click.
  press("ag-d1");
  to(42, 41);
  expect(at(scene.redraw().nodes, "drag-ghost")).toBeUndefined();
  // Farther, it carries the row's name; the row dims, and the project under the pointer says what letting go does.
  to(60, 200);
  let nodes = scene.redraw().nodes;
  expect([textOf(at(nodes, "drag-ghost")), at(nodes, "ag-d1").css.opacity]).toEqual(["Docs", 0.45]);
  // Its own project is no place to go.
  expect(at(nodes, "proj-s1").handlers.on_mouse_move).toBeUndefined();
  over("proj-s2");
  expect(textOf(at(scene.redraw().nodes, "proj-s2")).trim()).toBe("Other Drop to move here");
  // Off it again, nothing is offered, and letting go there moves nothing.
  root().handlers.on_mouse_move({}, cx);
  expect(textOf(at(scene.redraw().nodes, "proj-s2"))).not.toContain("Drop to move here");
  root().handlers["on_mouse_up:left"]({}, cx);
  // The release can still send the row a click: it opens nothing.
  const runs = scene.runs.length;
  at(scene.redraw().nodes, "ag-d1").handlers.on_click({}, cx);
  expect([homes(), scene.runs.length, at(scene.redraw().nodes, "drag-ghost")]).toEqual([start, runs, undefined]);
  // Let go outside the window: the next move, with no button held, ends it.
  press("ag-d1"); to(60, 200); to(61, 200, false);
  expect(at(scene.redraw().nodes, "drag-ghost")).toBeUndefined();
  // Let go over a pane: it ends at once. Over the sidebar this leaves the drop to the row.
  press("ag-d1"); to(60, 200);
  const up = (x: number) => root().handlers["on_window_mouse_up:left"]({ local_position: { x, y: 200 }, bounds: { width: 268, height: 800 } }, cx);
  up(60);
  expect(scene.view.drag.live).toBe(true);
  up(400);
  expect(scene.view.drag.live).toBe(false);
  // Two picked rows go together, whichever is dragged.
  scene.written["astrolabe.picked"] = ["tB", "tA"];
  press("grp-tA"); to(60, 200);
  expect(textOf(at(scene.redraw().nodes, "drag-ghost"))).toBe("Fix login +1");
  over("proj-s2");
  at(scene.redraw().nodes, "proj-s2").handlers["on_mouse_up:left"]({}, cx);
  await Promise.all(jobs);
  expect(homes()).toEqual(["tE", "tO tP tA tB"]);
  expect(scene.written["astrolabe.picked"]).toEqual([]);
  expect(scene.notes.at(-1)).toMatchObject({ title: "Moved 2 tabs to Other", verb: "Undo", action: { name: "astrolabe-agents.unmove:1" } });
  // Each notice undoes its own move, also after a newer one, and a used one does nothing.
  const send = async (tabs: string[], id: string) => { scene.view.drag.at = { tabs, live: true, over: id }; scene.view.drag.drop(id, cx); await Promise.all(jobs); return scene.notes.at(-1).action?.name.split(":")[1]; };
  const newer = await send(["tP"], "s1");
  scene.view.drag.undo("1");
  expect(homes()).toEqual(["tA tB tE tP", "tO"]);
  scene.view.drag.undo("1");
  scene.view.drag.undo(newer);
  expect(homes()).toEqual(start);
  // A pick that was there already is let go too. One moved on since stays where it went.
  scene.written["astrolabe.picked"] = ["tO", "tA"];
  const mixed = await send(["tO", "tA"], "s2");
  expect(scene.written["astrolabe.picked"]).toEqual([]);
  await send(["tA"], "s1");
  scene.view.drag.undo(mixed);
  expect([homes(), scene.notes.at(-1).title]).toEqual([["tB tE tA", "tO tP"], "1 tab not moved back"]);
  // Rows that shift under a still pointer: only the project that said so takes the drop.
  scene.view.drag.at = { tabs: ["tA"], live: true, over: null };
  scene.view.drag.drop("s2", cx);
  expect(homes()).toEqual(["tB tE tA", "tO tP"]);
  // A project's last tab leaves nothing to go back to, so there is no Undo; a move that doesn't land says so.
  await send(["tA", "tB", "tE"], "s2");
  expect([scene.notes.at(-1).verb, scene.notes.at(-1).body]).toEqual([undefined, "Work had no tab left and closed, so this can't be undone."]);
  scene.stuck.add("tO");
  scene.sp.unshift({ id: "s1", name: "Work", machine: null, tabs: [] } as any);
  await send(["tO", "tP"], "s1");
  expect(scene.notes.at(-1)).toMatchObject({ title: "Moved 1 of 2 tabs to Work", level: "warning", verb: "Undo" });
  // Tabs don't cross machines.
  const far = await treeScene({ folded: [], otherMachine: "vps" });
  far.view.drag.at = { tabs: ["tB"], live: true };
  expect([far.view.drag.can("s2"), far.view.drag.can("s1")]).toEqual([false, false]);
});

// FORK(tab-join): dropping a row on an agent's row (drag.js).
test("astrolabe-agents: a row dropped on an agent's row joins its tab, picked ones together, and Undo takes them apart", async () => {
  const jobs: Promise<void>[] = [];
  const cx: any = { stop_propagation() {}, notify() {}, sleep: async () => {}, spawn: (f: any) => jobs.push(f(cx)) };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  const scene = await treeScene({ folded: [], theme: { ansi13: "#cdbaf0" } });
  const root = () => scene.redraw().nodes[0];
  const drag = (id: string) => {
    at(scene.redraw().nodes, id).handlers["on_mouse_down:left"]({ position: { x: 40, y: 40 } }, cx);
    root().handlers.on_window_mouse_move({ position: { x: 60, y: 200 }, local_position: { x: 60, y: 200 }, bounds: { width: 268, height: 800 }, pressed_button: "left" }, cx);
  };
  const over = (id: string) => { at(scene.redraw().nodes, id).handlers.on_mouse_move({}, cx); root().handlers.on_mouse_move({}, cx); };
  const drop = async (id: string) => { at(scene.redraw().nodes, id).handlers["on_mouse_up:left"]({}, cx); await Promise.all(jobs); };
  const homes = () => scene.sp.map((s: any) => s.tabs.map((x: any) => x.id).join(" "));
  const start = homes();
  drag("ag-d1");
  // Its own row takes nothing; another agent's says what letting go does, and its project doesn't light.
  expect(at(scene.redraw().nodes, "ag-d1").handlers.on_mouse_move).toBeUndefined();
  over("ag-o1");
  let nodes = scene.redraw().nodes;
  expect(textOf(at(nodes, "ag-o1"))).toContain("Join this tab");
  expect(textOf(at(nodes, "proj-s2"))).not.toContain("Drop to move here");
  // From there onto the project's name: a move again, and the row says nothing.
  over("proj-s2");
  nodes = scene.redraw().nodes;
  expect([textOf(at(nodes, "ag-o1")).includes("Join"), textOf(at(nodes, "proj-s2")).includes("Drop to move here")]).toEqual([false, true]);
  over("ag-o1");
  await drop("ag-o1");
  expect(homes()).toEqual(["tA tE", "tO tP"]);
  expect(scene.runs.filter(([c]: any) => c === "tab.arrange")).toEqual([["tab.arrange", { id: "tO", from: "tB", how: "side-by-side" }]]);
  const note = scene.notes.at(-1);
  expect(note).toMatchObject({ verb: "Undo", timeout: 20_000, level: "success", action: { name: "astrolabe-agents.unjoin:1" } });
  expect(note.title).toMatch(/^Docs joined /);
  expect(scene.written["astrolabe.undo"]).toMatchObject({ action: "astrolabe-agents.unjoin:1" });
  expect(textOf(at(scene.redraw().nodes, "undo-line"))).toBe("Joined 1 tab · Undo");
  // Alone in a tab named Docs, the session read that name; it keeps it beside another one.
  const renames = () => scene.runs.filter(([c]: any) => c === "pane.rename").map(([, a]: any) => a);
  expect(renames()).toEqual([{ pane: "p-d1", name: "Docs" }]);
  await scene.view.drag.unjoin("1", cx);
  expect(renames().at(-1)).toEqual({ pane: "p-d1", name: "" });
  expect([homes(), scene.written["astrolabe.undo"]]).toEqual([start, null]);
  // Two picks join together and come apart together, the last first. A tab that can't leave is named.
  scene.written["astrolabe.picked"] = ["tB", "tA"];
  drag("grp-tA");
  over("ag-o1");
  await drop("ag-o1");
  expect([homes(), scene.notes.at(-1).title.startsWith("2 tabs joined "), scene.written["astrolabe.picked"]]).toEqual([["tE", "tO tP"], true, []]);
  await scene.view.drag.unjoin("2", cx);
  expect(homes()).toEqual(start);
  await scene.view.drag.unjoin("2", cx); // once
  scene.stuck.add("tB");
  await scene.view.drag.join(cx, ["tA", "tB"], "Fix login", "tO", "Deploy");
  expect(scene.notes.at(-1)).toMatchObject({ title: "Joined 1 of 2 tabs to Deploy", level: "warning", verb: "Undo" });
  await scene.view.drag.join(cx, ["tB"], "Docs", "tO", "Deploy");
  expect([scene.notes.at(-1).title, scene.notes.at(-1).verb]).toEqual(["Nothing joined Deploy", undefined]);
  // Undo refused (a terminal still settling in): it can be tried again.
  scene.stuck.clear();
  await scene.view.drag.unjoin("3", cx);
  await scene.view.drag.join(cx, ["tB"], "Docs", "tO", "Deploy");
  scene.stuck.add("tB");
  await scene.view.drag.unjoin("4", cx);
  expect([scene.notes.at(-1).title, scene.written["astrolabe.undo"].action]).toEqual(["1 tab not taken apart", "astrolabe-agents.unjoin:4"]);
  // The notice has its own Undo, since the line may hold something newer, which stays.
  const newer = { label: "Removed lab", action: "astrolabe-projects.restore:lab", until: Date.now() + 60_000 };
  scene.written["astrolabe.undo"] = newer;
  await scene.view.drag.unjoin("4", cx);
  expect([scene.notes.at(-1).action.name, scene.written["astrolabe.undo"]]).toEqual(["astrolabe-agents.unjoin:4", newer]);
  scene.stuck.clear();
  await scene.view.drag.unjoin("4", cx);
  expect(homes()).toEqual(start);
  // A project's last tab closes it: the notice says where Undo puts the tab.
  await scene.view.drag.join(cx, ["tA", "tB", "tE"], "Docs", "tO", "Deploy");
  expect(scene.notes.at(-1).body).toBe("Work had no tab left and closed, so Undo puts its tab in Other.");
  // Two agents in one tab never read its name, so neither takes it. One renamed since keeps the new name.
  expect(renames().filter((r: any) => r.pane !== "p-d1")).toEqual([]);
  const own = await treeScene({ folded: [] });
  await own.view.drag.join(cx, ["tB"], "Docs", "tO", "Deploy");
  const docs: any = own.list.find((a: any) => a.pane === "p-d1");
  docs.pane_name = "mine";
  await own.view.drag.unjoin("1", cx);
  expect([docs.pane_name, own.runs.at(-1)![0]]).toEqual(["mine", "tab.arrange"]);
  // A title that says what the tab does is what the row reads next: no name to hold it still.
  const same = await treeScene({ folded: [] });
  (same.list.find((a: any) => a.pane === "p-d1") as any).title = "✳ docs";
  await same.view.drag.join(cx, ["tB"], "Docs", "tO", "Deploy");
  await same.view.drag.unjoin("1", cx);
  same.sp[0].tabs.find((x: any) => x.id === "tB").name = "Refactor the sidebar…";
  (same.list.find((a: any) => a.pane === "p-d1") as any).title = "✳ Refactor the sidebar drag code";
  await same.view.drag.join(cx, ["tB"], "Docs", "tO", "Deploy");
  expect(same.runs.filter(([c]: any) => c === "pane.rename")).toEqual([]);
  await same.view.drag.unjoin("2", cx);
  same.sp[0].tabs.find((x: any) => x.id === "tB").name = "🚀"; // no letters to compare: a name all the same
  await same.view.drag.join(cx, ["tB"], "🚀", "tO", "Deploy");
  expect(same.runs.at(-1)).toEqual(["pane.rename", { pane: "p-d1", name: "🚀" }]);
  // Tabs don't cross machines.
  const far = await treeScene({ folded: [], otherMachine: "vps" });
  // A tab with no agent takes none in.
  far.view.drag.at = { tabs: ["tB"], live: true, over: null, row: null, from: { x: 0, y: 0 }, x: 0, y: 0, wide: 268 };
  const drawn = far.redraw().nodes;
  expect([typeof at(drawn, "grp-tE").handlers.on_mouse_move, typeof at(drawn, "grp-tA").handlers.on_mouse_move]).toEqual(["undefined", "function"]);
  far.view.drag.at = { tabs: ["tB"], live: true };
  expect([far.view.drag.canJoin("tO"), far.view.drag.canJoin("tA"), far.view.drag.canJoin("tB")]).toEqual([false, true, false]);
});

test("astrolabe-agents: Rename turns a tab's row into a field: ↵ and a click away save, Esc and an unchanged name don't", async () => {
  const scene = await treeScene({ folded: [] });
  const cx = { stop_propagation() {}, notify() {}, timer: { after() {} } };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  const renames = () => scene.runs.filter(([c]) => c.endsWith(".rename"));
  scene.view.startRename("tA", cx);
  expect(scene.inputs.at(-1).text).toBe("Fix login");
  expect(at(scene.redraw().nodes, "rename-tA")).toBeDefined();
  scene.inputs.at(-1).text = "  Login work ";
  scene.inputs.at(-1).fire("submit", cx);
  expect(renames()).toEqual([["tab.rename", { id: "tA", name: "Login work" }]]);
  expect(at(scene.redraw().nodes, "rename-tA")).toBeUndefined();
  // Esc, and an unchanged name: nothing runs.
  scene.view.startRename("tA", cx);
  scene.inputs.at(-1).text = "Other";
  at(scene.redraw().nodes, "rename-tA").handlers.on_key_down({ key: "escape" }, cx);
  scene.view.startRename("tA", cx);
  scene.inputs.at(-1).fire("submit", cx);
  expect(renames().length).toBe(1);
  // The menu's close takes the keyboard for a moment: the field takes it back. Later, a click away saves.
  scene.view.startRename("tA", cx);
  scene.inputs.at(-1).text = "Kept";
  scene.inputs.at(-1).fire("blur", cx);
  expect([renames().length, scene.view.renaming?.tab]).toEqual([1, "tA"]);
  scene.view.renaming.at -= 1000;
  scene.inputs.at(-1).fire("blur", cx);
  expect(renames().at(-1)).toEqual(["tab.rename", { id: "tA", name: "Kept" }]);
  // A lone agent's row reads its pane's own name first, so both are renamed; a double-click starts it.
  (scene.list.find((a: any) => a.address === "d1") as any).pane_name = "Docs pane";
  at(scene.redraw().nodes, "ag-d1").handlers.on_click({ click_count: 2 }, cx);
  scene.inputs.at(-1).text = "Docs pass";
  scene.inputs.at(-1).fire("submit", cx);
  expect(renames().slice(-2)).toEqual([["tab.rename", { id: "tB", name: "Docs pass" }], ["pane.rename", { pane: "p-d1", name: "Docs pass" }]]);
  // An agent that shares its tab doesn't read the tab's name: a double-click only opens it.
  at(scene.redraw().nodes, "ag-c1").handlers.on_click({ click_count: 2 }, cx);
  expect(scene.view.renaming).toBeNull();
  // A tab no row draws: the app's own prompt asks for the name.
  scene.view.startRename("gone", cx);
  expect([scene.runs.at(-1), scene.view.renaming]).toEqual([["tab.rename", { id: "gone" }], null]);
  // A row that folds away mid-edit saves nothing.
  const before = renames().length;
  scene.view.startRename("tA", cx);
  scene.inputs.at(-1).text = "Half";
  scene.view.fold("s1");
  scene.redraw();
  scene.inputs.at(-1).fire("blur", cx);
  expect([renames().length, scene.view.renaming]).toEqual([before, null]);
});

test("astrolabe-agents: with rows picked, ↵ or Esc in a name gives the sidebar the keyboard, and a held Esc clears nothing", async () => {
  const scene = await treeScene({ folded: [] });
  const cx = { stop_propagation() {}, notify() {}, timer: { after: (_ms: number, f: any) => f() } };
  let took = 0;
  scene.view.keyFocus = { focus() { took++; } };
  const field = () => scene.redraw().nodes.find((n: any) => n.id === "rename-tA");
  const esc = () => { scene.view.startRename("tA", cx); field().handlers.on_key_down({ key: "escape" }, cx); };
  const enter = () => { scene.view.startRename("tA", cx); scene.inputs.at(-1).fire("submit", cx); };
  esc();
  enter();
  expect(took).toBe(0); // nothing picked: the pane keeps the keyboard
  scene.written["astrolabe.picked"] = ["tB"];
  esc();
  expect(took).toBe(1);
  enter();
  expect(took).toBe(2);
  // A rename that starts before the sidebar takes the keyboard keeps it.
  const later: any[] = [];
  scene.view.takeKeys({ timer: { after: (_ms: number, f: any) => later.push(f) } });
  scene.view.startRename("tA", cx);
  later.forEach((f) => f());
  expect(took).toBe(2);
  scene.view.endRename();
  const root = scene.redraw().nodes[0];
  root.handlers.on_key_down({ key: "escape", is_held: true }, cx);
  expect(scene.written["astrolabe.picked"]).toEqual(["tB"]);
  root.handlers.on_key_down({ key: "escape" }, cx);
  expect(scene.written["astrolabe.picked"]).toEqual([]);
});

async function tabBatch(env: Record<string, unknown> = {}) {
  const src = inlineTokens(await readFile(new URL("../defaults/mods/astrolabe-tab-batch/main.js", import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace("export default class TabBatch", "class TabBatch").replace(/^export /gm, "");
  const names = ["batchOf", "countText", "targetsOf", "menuItems", "moveTabs", "TabBatch", "dismissable", "actCommands", "endWords"];
  const stubs = { View: class {}, div: () => ({}), svg: () => ({}), v_flex: () => ({}), h_flex: () => ({}), InputState: {}, Input: {}, ScrollHandle: { new: () => ({ scroll_to_item() {} }) }, window: () => ({ platform: "macos" }), run: () => null, props: () => ({}), closeOverlay: () => {}, openOverlay: () => {}, notify: () => {}, theme: () => ({}), spaces: () => [], agents: () => [], panes: () => [], shared: () => undefined, setShared: () => {}, checking: () => false, ...env };
  return new Function(...Object.keys(stubs), `${src}; return { ${names.join(", ")} };`)(...Object.values(stubs));
}

test("astrolabe-tab-batch: the batch, its count, the spaces it can go to and the menu", async () => {
  const { batchOf, countText, targetsOf, menuItems } = await tabBatch();
  const sps = [
    { id: "a", name: "Work", machine: null, folder: "/w", tabs: [{ id: "t1", name: "Fix login" }, { id: "t2", name: "Docs" }] },
    { id: "b", name: "Ideas", machine: null, folder: "/i", tabs: [{ id: "t3", name: "Capture" }] },
    { id: "c", name: "nas", machine: "vps", folder: "", tabs: [{ id: "t4", name: "Backup" }] },
  ];
  const ags = [{ tab: "t1" }, { tab: "t1" }, { tab: "t3" }];
  const batch = batchOf(["t1", "gone", "t1", "t4", "t2"], sps, ags);
  expect(batch.map((b: any) => [b.id, b.space, b.agents])).toEqual([["t1", "a", 2], ["t2", "a", 0]]);
  expect(countText(batch)).toBe("2 tabs · 2 agents");
  expect(countText(batchOf(["t2"], sps, ags))).toBe("1 tab · no agents");
  // Every tab is in Work already: only Ideas; the other machine's space never.
  expect(targetsOf(batch, sps).map((s: any) => s.id)).toEqual(["b"]);
  expect(targetsOf(batchOf(["t1", "t3"], sps, ags), sps).map((s: any) => s.id)).toEqual(["a", "b"]);
  // Several tabs: no Rename. No error to dismiss: no such item.
  expect(menuItems(batch, sps, ags, { picked: true, mac: true }).map((i: any) => [i.label, i.note ?? null])).toEqual([
    ["Pin all to top", null],
    ["Clear picks", null],
    ["Move to new space…", null],
    ["Move to space", null],
    ["Put away", "still running"],
    ["Close 2 tabs…", "ends 2 agents, 1 space"], // Work holds only these two
  ]);
  // One tab: Rename first, and a lone agent's pane menu. The only space on its machine: no Move to space.
  expect(menuItems(batchOf(["t4"], sps, ags), sps, ags, { pane: true, mac: true }).map((i: any) => [i.label, i.note ?? null])).toEqual([
    ["Rename…", null], ["Pick", "⌘-click"], ["Copy name", "⌘C"], ["Move to new space…", null], ["Put away", null], ["Pane actions…", null], ["Close tab…", "ends 1 space"],
  ]);
  expect(menuItems([], sps, ags)).toEqual([]);
});

// A stand-in app: space.new makes a space with a shell tab; tab.move_to_space moves a tab; tab.close drops one.
function batchWorld({ moves = true, opens = true } = {}) {
  const ran: [string, any][] = [];
  let sps: any[] = [
    { id: "a", name: "Work", machine: null, folder: "/w", tabs: [{ id: "t1" }, { id: "t2" }, { id: "t5" }] },
    { id: "b", name: "Ideas", machine: null, folder: "/i", tabs: [{ id: "t3" }] },
  ];
  const run = (name: string, args: any) => {
    ran.push([name, args]);
    if (name === "space.new" && opens) sps = [...sps, { id: "n", name: args.name ?? "w", machine: args.machine || null, folder: args.folder, tabs: [{ id: "shell", name: args.tab ?? "1" }] }];
    if (name === "tab.move_to_space" && moves) {
      const tab = sps.flatMap((s) => s.tabs).find((c) => c.id === args.id);
      sps = sps.map((s) => ({ ...s, tabs: s.tabs.filter((c: any) => c.id !== args.id) })).filter((s) => s.tabs.length > 0 || s.id === args.space);
      sps = sps.map((s) => (s.id === args.space ? { ...s, tabs: [...s.tabs, tab] } : s));
    }
    if (name === "tab.close") sps = sps.map((s) => ({ ...s, tabs: s.tabs.filter((c: any) => c.id !== args.id) }));
    return null;
  };
  return { ran, run, spaces: () => sps };
}
const noWait = async (_cx: unknown, ok: () => boolean) => ok();

test("astrolabe-tab-batch: moves the tabs to a new named space in the first tab's folder, then closes its shell tab", async () => {
  const w = batchWorld();
  const { batchOf, moveTabs } = await tabBatch({ run: w.run, spaces: w.spaces });
  const batch = batchOf(["t1", "t2"], w.spaces(), []);
  expect(await moveTabs({}, batch, { kind: "new", name: "  Burn-down  " }, noWait)).toEqual({ space: "n", moved: 2, landed: ["t1", "t2"] });
  expect(w.ran).toEqual([
    ["space.new", { name: "Burn-down", folder: "/w", tab: expect.stringMatching(/^moving /), machine: "" }],
    ["tab.move_to_space", { space: "n", id: "t1" }],
    ["tab.move_to_space", { space: "n", id: "t2" }],
    ["tab.close", { id: "shell", confirmed: true }],
  ]);
  expect(w.spaces().find((s: any) => s.id === "n").tabs.map((c: any) => c.id)).toEqual(["t1", "t2"]);
  // An empty name leaves it to the app (called after its folder).
  const w2 = batchWorld();
  const m2 = await tabBatch({ run: w2.run, spaces: w2.spaces });
  await m2.moveTabs({}, m2.batchOf(["t3"], w2.spaces(), []), { kind: "new", name: " " }, noWait);
  expect(w2.ran[0]).toEqual(["space.new", { folder: "/i", tab: expect.stringMatching(/^moving /), machine: "" }]);
});

test("astrolabe-tab-batch: moves to a space; a stalled move says how many landed and keeps the shell tab when none did", async () => {
  const w = batchWorld();
  const { batchOf, moveTabs } = await tabBatch({ run: w.run, spaces: w.spaces });
  expect(await moveTabs({}, batchOf(["t1", "t2"], w.spaces(), []), { kind: "space", id: "b" }, noWait)).toEqual({ space: "b", moved: 2, landed: ["t1", "t2"] });
  expect(w.ran.map((r) => r[0])).toEqual(["tab.move_to_space", "tab.move_to_space"]);
  // The app moves nothing: no tab lands, and the new space's shell tab stays (no paneless space).
  const stuck = batchWorld({ moves: false });
  const m = await tabBatch({ run: stuck.run, spaces: stuck.spaces });
  expect(await m.moveTabs({}, m.batchOf(["t1"], stuck.spaces(), []), { kind: "new", name: "" }, noWait)).toEqual({ space: "n", moved: 0, landed: [] });
  expect(stuck.ran.map((r) => r[0])).not.toContain("tab.close");
  // No new space appears: stop before moving anything.
  const closed = batchWorld({ opens: false });
  const c = await tabBatch({ run: closed.run, spaces: closed.spaces });
  expect(await c.moveTabs({}, c.batchOf(["t1"], closed.spaces(), []), { kind: "new", name: "" }, noWait)).toEqual({ error: "the new space didn't open" });
  expect(closed.ran.map((r) => r[0])).toEqual(["space.new"]);
  // A target space that has closed meanwhile.
  expect(await c.moveTabs({}, c.batchOf(["t1"], closed.spaces(), []), { kind: "space", id: "zz" }, noWait)).toEqual({ error: "that space has closed" });
});

test("astrolabe-tab-batch: a space someone else opens in the same folder meanwhile is never taken for the new one, nor loses a tab", async () => {
  const w = batchWorld({ opens: false });
  // As the batch asks for its space, another one-tab space opens in the same folder, with no name.
  let other: any = null;
  const run = (name: string, args: any) => {
    w.run(name, args);
    if (name === "space.new") other = { id: "x", name: "w", machine: null, folder: args.folder, tabs: [{ id: "theirs", name: "1" }] };
  };
  const sps = () => (other ? [...w.spaces(), other] : w.spaces());
  const { batchOf, moveTabs } = await tabBatch({ run, spaces: sps });
  expect(await moveTabs({}, batchOf(["t1"], sps(), []), { kind: "new", name: "" }, noWait)).toEqual({ error: "the new space didn't open" });
  expect(w.ran.map((r) => r[0])).toEqual(["space.new"]);
});

test("astrolabe-agents: ⇧-click after the picks were cleared starts a new run instead of reaching back", async () => {
  const scene = await treeScene({ folded: [] });
  const cx = { stop_propagation() {}, notify() {} };
  const at = (nodes: any[], id: string) => nodes.find((n) => n.id === id);
  at(scene.nodes, "grp-tA").handlers.on_click({ modifiers: { platform: true } }, cx);
  scene.written["astrolabe.picked"] = []; // Esc, a plain click or a finished move
  const again = scene.redraw();
  at(again.nodes, "grp-tO").handlers.on_click({ modifiers: { shift: true } }, cx);
  expect(scene.written["astrolabe.picked"]).toEqual(["tO"]);
});

test("astrolabe-tab-batch: Put away settles each tab, Dismiss errors puts away only errors and notes, Close closes each tab", async () => {
  const { batchOf, menuItems, actCommands, endWords } = await tabBatch();
  const sps = [{ id: "a", name: "Work", machine: null, folder: "/w", tabs: [{ id: "t1" }, { id: "t2" }, { id: "t3" }] }];
  const ags = [
    { address: "e1", tab: "t1", status: "blocked", reason: "error" },
    { address: "n1", tab: "t2", status: "blocked", reason: "attention" },
    { address: "q1", tab: "t2", status: "blocked", reason: "permission" }, // an approval: answered in the agent
    { address: "g1", tab: "t1", status: "idle", dismissed: true },
    { address: "e2", tab: "t3", status: "blocked", reason: "error" }, // not picked
  ];
  const batch = batchOf(["t1", "t2"], sps, ags);
  expect(actCommands("settle", batch, ags)).toEqual([["tab.settle", { id: "t1" }], ["tab.settle", { id: "t2" }]]);
  expect(actCommands("dismiss", batch, ags)).toEqual([["agent.dismiss", { terminal: "e1" }], ["agent.dismiss", { terminal: "n1" }]]);
  expect(actCommands("close", batch, ags)).toEqual([["tab.end", { ids: ["t1", "t2"] }]]);
  expect(actCommands("move-new", batch, ags)).toEqual([]);
  // Pin pins the agents not pinned yet; once all are, the item unpins them.
  const pins = [{ address: "a1", tab: "t1", pinned: true }, { address: "a2", tab: "t2", pinned: false }, { address: "a3", tab: "t3" }];
  expect(actCommands("pin", batch, pins)).toEqual([["terminal.pin", { terminal: "a2", pinned: true }]]);
  expect(actCommands("unpin", batch, pins)).toEqual([["terminal.pin", { terminal: "a1", pinned: false }]]);
  expect(menuItems(batchOf(["t1"], sps, pins), sps, pins).find((i: any) => i.act === "unpin").label).toBe("Unpin");
  const items = menuItems(batch, sps, ags);
  expect(items.find((i: any) => i.act === "dismiss")).toMatchObject({ label: "Dismiss errors", note: "2" });
  expect(items.find((i: any) => i.act === "close")).toMatchObject({ label: "Close 2 tabs…", note: "ends 4 agents", danger: true });
  // The End dialog says the same in words, with the verb on both buttons.
  expect(endWords(batch, sps, [{ tab: "t1", status: "working" }, { tab: "t2", status: "idle" }])).toEqual({ title: "End 2 tabs?", body: "2 agents stop. 1 is still working.", keep: "Keep them", end: "End them" });
  expect(endWords(batchOf(["t1"], sps, []), sps, [], "Docs pass")).toEqual({ title: "End Docs pass?", body: "Nothing is running in it.", keep: "Keep it", end: "End it" });
  expect(endWords(batchOf(["t1", "t2", "t3"], sps, []), sps, [{ tab: "t1", status: "working" }]).body).toBe("1 agent stops. It is still working. Work has nothing left and closes too.");
  // How long it can be undone, as the app says; nothing with no hold set, or for another machine's tabs.
  const undo = (hold: number, machine: string | null = null) => endWords(batchOf(["t1"], [{ ...sps[0], machine }], []), sps, [], null, [], hold).body;
  expect([undo(600), undo(90), undo(30), undo(0), undo(600, "m5")]).toEqual(["Nothing is running in it. You can undo this for 10 min.", "Nothing is running in it. You can undo this for 1 min.", "Nothing is running in it. You can undo this for 30 s.", "Nothing is running in it.", "Nothing is running in it."]);
  expect(endWords(batchOf(["t1"], sps, []), sps, [{ address: "a", tab: "t1", status: "idle" }], null, [{ tab: "t1", terminal: "a" }, { tab: "t1", terminal: "b" }, { tab: "t2", terminal: "c" }]).body).toBe("1 agent stops. 1 other terminal closes.");
  // Every tab of a space: closing them closes the space too, and the note says so.
  expect(menuItems(batchOf(["t1", "t2", "t3"], sps, ags), sps, ags).find((i: any) => i.act === "close").note).toBe("ends 5 agents, 1 space");
});

test("astrolabe-tab-batch: End waits out the opening click, then closes the tabs and drops them from the picks", async () => {
  const w = batchWorld();
  const store: Record<string, unknown> = { "astrolabe.picked": ["t1", "t2", "t3"] };
  let closed = 0;
  const { TabBatch } = await tabBatch({
    run: w.run, spaces: w.spaces, shared: (k: string) => store[k], setShared: (k: string, v: unknown) => { store[k] = v; },
    closeOverlay: () => { closed++; }, props: () => ({ part: "end", tabs: ["t1", "t2"], overlay: "o1" }),
  });
  const view = new TabBatch();
  view.init({}, { focus_handle: () => ({ focus() {} }), timer: { every() {} } });
  view.end();
  expect([w.ran, closed]).toEqual([[], 0]);
  view.opened -= 400;
  view.end();
  expect(w.ran.filter((r: any) => r[0] === "tab.end").map((r: any) => r[1])).toEqual([{ ids: ["t1", "t2"] }]);
  expect([store["astrolabe.picked"], closed]).toEqual([["t3"], 1]);
});

test("astrolabe-tab-batch: a partial move keeps the picks that didn't move", async () => {
  const w = batchWorld();
  // t2 refuses to move; t1 moves to Ideas.
  const run = (n: string, a: any) => (n === "tab.move_to_space" && a.id === "t2" ? null : w.run(n, a));
  const store: Record<string, unknown> = { "astrolabe.picked": ["t1", "t2"] };
  const notes: any[] = [];
  const { TabBatch } = await tabBatch({
    run, spaces: w.spaces, shared: (k: string) => store[k], setShared: (k: string, v: unknown) => { store[k] = v; },
    notify: (n: unknown) => notes.push(n), closeOverlay: () => {},
    props: () => ({ part: "move", tabs: ["t1", "t2"] }),
    InputState: { new: () => ({ on() {}, focus() {}, value: () => "" }) },
  });
  const view = new TabBatch();
  view.init({}, { focus_handle: () => ({ focus() {} }), timer: { after() {} } });
  view.at = 1; // Ideas, the row after New space
  let job: Promise<void> | null = null;
  view.choose({ notify() {}, spawn: (fn: any) => { job = fn({ sleep: async () => {} }); } });
  await job;
  expect(store["astrolabe.picked"]).toEqual(["t2"]);
  expect(notes.at(-1)).toMatchObject({ body: "Moved 1 of 2 tabs to Ideas.", level: "warning" });
});

test("astrolabe-tab-batch: Rename, Pick, Pane actions and Move to space from the menu; other picks stay", async () => {
  const w = batchWorld();
  const store: Record<string, unknown> = { "astrolabe.picked": ["t2", "t3"] };
  const opened: any[] = [];
  let closed = 0;
  const pane = { mod: "astrolabe-menu", width: 220, height: 409, props: { tab: "pane" } };
  const { TabBatch } = await tabBatch({
    run: w.run, spaces: w.spaces, shared: (k: string) => store[k], setShared: (k: string, v: unknown) => { store[k] = v; },
    openOverlay: (o: unknown) => opened.push(o), closeOverlay: () => { closed++; },
    props: () => ({ part: "menu", tabs: ["t1"], pane, overlay: "o1" }),
  });
  const cx: any = { notify() {} };
  const menu = () => { const v = new TabBatch(); v.init({}, { focus_handle: () => ({ focus() {} }), timer: { every() {} } }); return v; };
  const press = (v: any, act: string) => v.pickMenu(v.items().find((i: any) => i.act === act), cx);
  press(menu(), "rename");
  expect(w.ran).toEqual([["astrolabe-agents.rename:t1", {}]]);
  press(menu(), "pane");
  expect(opened).toEqual([{ ...pane, kind: "popup" }]);
  const copied: string[] = [];
  cx.write_to_clipboard = (text: string) => copied.push(text);
  Object.assign(menu(), { name: "Fix\nlog\u202ein" }).pickMenu({ act: "copy-name" }, cx);
  expect([copied, store["astrolabe.picked"]]).toEqual([["Fixlogin"], ["t2", "t3"]]); // the picks stay
  press(menu(), "pick");
  expect(store["astrolabe.picked"]).toEqual(["t2", "t3", "t1"]);
  expect(w.ran.at(-1)).toEqual(["astrolabe-agents.picked", {}]);
  expect(closed).toBe(4);
  // The list of spaces opens in the same popup; its first row goes back.
  store["astrolabe.picked"] = ["t2"];
  const v = menu();
  press(v, "move-space");
  expect([closed, v.items().map((i: any) => i.label)]).toEqual([4, ["Move to space", "Ideas"]]);
  press(v, "back");
  expect(v.items()[v.at].act).toBe("move-space");
  press(v, "move-space");
  let job: Promise<void> | null = null;
  cx.spawn = (fn: any) => { job = fn({ sleep: async () => {} }); };
  press(v, "move-to");
  await job;
  // t2 is still picked, so the sidebar takes the keyboard (Esc clears it).
  expect(w.ran.slice(-2)).toEqual([["tab.move_to_space", { space: "b", id: "t1" }], ["astrolabe-agents.picked", {}]]);
  expect([store["astrolabe.picked"], closed]).toEqual([["t2"], 5]);
  // No picks left: the keyboard goes back to the pane.
  store["astrolabe.picked"] = [];
  press(menu(), "settle");
  expect(w.ran.at(-1)).toEqual(["tab.settle", { id: "t1" }]);
});

test("astrolabe-tab-batch: Esc leaves the menu and the dialog with the sidebar holding the keyboard, and waits for a move", async () => {
  const w = batchWorld();
  for (const part of ["menu", "move"]) {
    const store: Record<string, unknown> = { "astrolabe.picked": ["t1", "t2"] };
    let closed = 0;
    const ran: string[] = [];
    const { TabBatch } = await tabBatch({
      run: (n: string) => { ran.push(n); return null; }, spaces: w.spaces, shared: (k: string) => store[k], closeOverlay: () => { closed++; },
      props: () => ({ part, tabs: ["t1", "t2"], overlay: "o1" }), div: element, svg: element, v_flex: element, h_flex: element, Input: { new: element },
      InputState: { new: () => ({ on() {}, focus() {}, value: () => "" }) },
    });
    const view = new TabBatch();
    view.init({}, { focus_handle: () => ({ focus() {} }), timer: { every() {}, after() {} } });
    const esc = (is_held = false) => nodesOf(view.render({}).node)[0].handlers.on_key_down({ key: "escape", is_held }, { notify() {}, stop_propagation() {} });
    view.busy = true;
    esc();
    expect([part, closed, ran]).toEqual([part, 0, []]);
    view.busy = false;
    if (part === "menu") {
      // Held from the list of spaces, Esc goes back once and closes nothing.
      view.listing = true;
      esc();
      esc(true);
      expect([view.listing, closed]).toEqual([false, 0]);
    }
    esc();
    expect([part, closed, ran]).toEqual([part, 1, ["astrolabe-agents.picked"]]);
  }
});

test("astrolabe-tab-batch: the menu and the dialog call a lone tab what its row reads", async () => {
  const w = batchWorld();
  for (const part of ["menu", "move"]) {
    const { TabBatch } = await tabBatch({
      spaces: w.spaces, props: () => ({ part, tabs: ["t1"], name: "Row name" }), div: element, svg: element, v_flex: element, h_flex: element, Input: { new: element },
      InputState: { new: () => ({ on() {}, focus() {}, value: () => "" }) },
    });
    const view = new TabBatch();
    view.init({}, { focus_handle: () => ({ focus() {} }), timer: { every() {}, after() {} } });
    expect(textOf(view.render({}).node)).toContain("Row name");
  }
});

test("astrolabe-tab-batch: Close asks for a second press before it ends anything", async () => {
  const ran: unknown[] = [];
  const sps = [{ id: "a", name: "Work", machine: null, folder: "/w", tabs: [{ id: "t1" }] }];
  const shared: Record<string, unknown> = {};
  const { TabBatch, menuItems, batchOf } = await tabBatch({ run: (n: string, a: unknown) => ran.push([n, a]), spaces: () => sps, setShared: (k: string, v: unknown) => { shared[k] = v; }, props: () => ({ part: "menu", tabs: ["t1"] }) });
  const view = new TabBatch();
  view.init({}, { focus_handle: () => ({ focus() {} }), timer: { every() {} } });
  const close = menuItems(batchOf(["t1"], sps, []), sps, []).find((i: any) => i.act === "close");
  const cx = { notify() {} };
  view.pickMenu(close, cx);
  expect(ran).toEqual([]);
  // A second press within 0.3 s (a double-click) doesn't count.
  view.pickMenu(close, cx);
  expect(ran).toEqual([]);
  // A change in the tabs meanwhile arms afresh instead of closing.
  view.armed -= 500;
  view.armedFor = "t1 t9";
  view.pickMenu(close, cx);
  expect(ran).toEqual([]);
  view.armed -= 500;
  view.pickMenu(close, cx);
  expect(ran).toEqual([["tab.end", { ids: ["t1"] }]]);
  expect(shared["astrolabe.picked"]).toEqual([]);
});

test("astrolabe-agents: a shown pane's warm-to-cold cache expiry triggers frost once, ignoring startup-cold and off-tab agents", async () => {
  const warmSec = String(Math.floor(Date.now() / 1000) + 600);
  const coldSec = "1";
  const labels: Record<string, Record<string, string>> = {
    x1: { cache_until: warmSec }, // shown tab tA in active space s1 (idle)
    c1: { cache_until: coldSec }, // shown tab tA, will test startup-cold when idle
    d1: { cache_until: warmSec }, // inactive tab tB in active space s1 (done)
    p1: { cache_until: warmSec }, // inactive space s2 (idle)
  };
  // Startup with an already-cold idle agent (`x1` cold at boot) never fires frost.
  const bootCold = await treeScene({ folded: [], labels: { x1: { cache_until: coldSec } } });
  expect(bootCold.runs.filter(([cmd]) => cmd === "pane.atmosphere")).toEqual([]);

  // Start warm, then expire x1 (shown tab), d1 (hidden tab), and p1 (hidden space).
  const scene = await treeScene({ folded: [], labels });
  expect(scene.runs.filter(([cmd]) => cmd === "pane.atmosphere")).toEqual([]);

  labels.x1.cache_until = coldSec;
  labels.d1.cache_until = coldSec;
  labels.p1.cache_until = coldSec;
  scene.redraw();
  expect(scene.runs.filter(([cmd]) => cmd === "pane.atmosphere")).toEqual([
    ["pane.atmosphere", { preset: "frost", pane: "p-x1" }],
  ]);

  // Staying cold does not re-trigger; warming up and freezing again triggers once more.
  scene.redraw();
  expect(scene.runs.filter(([cmd]) => cmd === "pane.atmosphere").length).toBe(1);
  labels.x1.cache_until = warmSec;
  scene.redraw();
  labels.x1.cache_until = coldSec;
  scene.redraw();
  expect(scene.runs.filter(([cmd]) => cmd === "pane.atmosphere").length).toBe(2);
});
