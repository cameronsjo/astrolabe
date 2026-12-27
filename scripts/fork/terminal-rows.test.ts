// FORK(terminal-rows): what the sidebar's Terminals list says about each plain terminal
// (defaults/mods/astrolabe-agents/terminals.js). main.js draws it.
import { expect, test } from "bun:test";
// @ts-ignore: a plain JS mod file
import { atPrompt, Clocks, folderText, foldTerms, rowWords, terminalTabs, underAgents, whatRuns } from "../../defaults/mods/astrolabe-agents/terminals.js";

const zsh = { key: "shell", name: "zsh", shell: true, agent: false };
const shell = (address: string, over: any = {}) => ({ address, state: "live", pid: 10, argv: ["/bin/zsh"], program: zsh, foreground: { pid: 10, argv: ["-zsh"] }, cwd: "/h/me/code", ...over });
const running = (address: string, argv: string[], pid = 20) => shell(address, { program: { key: "program", name: argv[0], shell: false }, foreground: { pid, argv } });
const pane = (tab: string, terminal: string | null, over: any = {}) => ({ pane: `p-${terminal}`, tab, terminal, cwd: "/h/me/code/api", ...over });
const duration = (ms: number) => `${Math.floor(ms / 60000)}m`;

test("terminal rows: a tab with a terminal and no agent has one, in the tab row's order", () => {
  const spaces = [
    { id: "s1", name: "beta", active: true, tabs: [{ id: "a", name: "1" }, { id: "b", name: "2", active: true }, { id: "doc", name: "3" }, { id: "mix", name: "4" }] },
    { id: "s2", name: "relay", active: false, tabs: [{ id: "c", name: "1", active: true }] },
  ];
  const terms = [shell("t1"), shell("t2"), shell("t3"), running("t4", ["bun", "dev"])];
  const panes = [pane("c", "t4"), pane("a", "agent"), pane("b", "t1"), pane("b", "t2"), pane("doc", null), pane("mix", "t3"), pane("mix", "agent2")];
  const rows = terminalTabs(spaces, panes, terms, (tab: string) => tab === "a" || tab === "mix");
  expect(rows.map((r: any) => [r.tab.id, r.space.id, r.shown, r.terminals.map((x: any) => x.t.address)])).toEqual([["b", "s1", true, ["t1", "t2"]], ["c", "s2", false, ["t4"]]]);
  expect(terminalTabs(null, null, null, () => false)).toEqual([]);
});

test("terminal rows: a shell waiting reads as its folder, anything else as what a person typed", () => {
  expect(atPrompt(shell("t"))).toBe(true);
  expect(atPrompt(shell("t", { foreground: null }))).toBe(true);
  for (const argv of [["bash", "deploy.sh"], ["zsh", "-c", "make"], ["bash", "--rcfile=x"]]) expect(atPrompt(shell("t", { foreground: { pid: 10, argv } }))).toBe(false);
  expect(atPrompt(shell("t", { foreground: { pid: 11, argv: ["ls"] } }))).toBe(false);
  for (const [argv, says] of [
    [["bun", "dev"], "bun dev"],
    [["tail", "-f", "/var/log/app.log"], "tail -f app.log"],
    [["node", "/x/node_modules/.bin/vite", "--port", "3000"], "vite --port 3000"],
    [["/usr/bin/python3.12", "./serve.py"], "serve.py"],
    [["-zsh"], "zsh"],
    [["curl", "https://example.com/a/b"], "curl https://example.com/a/b"],
    [["curl", "-H", "Authorization: Bearer abc.def", "https://x.y"], "curl -H Authorization:••• https://x.y"],
    [["run", "AWS_SECRET_ACCESS_KEY=abc", "{\"password\":\"abc\"}", "--token", "abc def"], "run AWS_SECRET_ACCESS_KEY=••• {\"password\":••• --token •••"],
    [["curl", "-u", "me:abc", "postgres://me:abc@db/x"], "curl -u ••• postgres://•••@db/x"],
    [["sh", "-c", "deploy --token abc"], "sh -c deploy --token •••"],
    [["curl", "--user", "me:abc", "postgres://me:abc@secrets-db:5432/x"], "curl --user ••• postgres://•••@secrets-db:•••"],
    [["npm", "config", "set", "//r/:_authToken", "abc"], "npm config set :_authToken •••"],
    [["npm", "run", "token", "build"], "npm run token build"],
    [["serve", "--token", "abc", "--api-key=def", "--port", "80"], "serve --token ••• --api-key=••• --port 80"],
    [["vim", "a\u202eb\nc"], "vim a b c"],
  ] as const) expect(whatRuns(running("t", [...argv]))).toBe(says);
  expect(whatRuns({ program: { name: "Neovim" } })).toBe("Neovim");
  expect(whatRuns(running("t", ["echo", "x".repeat(500)])).length).toBe(80);
  expect(["/h/me", "/h/me/code", "/h/me/code/api", "/h/me/code/a/b/api", "/srv", "/srv/a/b/c", "/h/mean", "/", ""].map((p) => folderText(p, "/h/me")))
    .toEqual(["~", "~/code", "~/code/api", "~/…/api", "/srv", "/…/c", "/h/mean", "/", ""]);
});

test("terminal rows: the words say the project, who opened it and for how long; a name left by an agent says nothing", () => {
  const row = (tab: any, terminals: any[], space: any = { name: "beta", machine: null }) => ({ tab, space, terminals: terminals.map((t) => ({ t, cwd: "/h/me/code/api" })) });
  const say = (r: any, looks: any[], over: any = {}) => rowWords(r, looks, { home: "/h/me", now: 600_000, duration, ...over });
  const waits = { runs: null, since: 0 }, dev = { runs: "bun dev", since: 300_000 };
  expect(say(row({ name: "1" }, [shell("t")]), [waits])).toEqual({ title: "~/code/api", detail: "beta", tip: "~/code/api · beta", age: "" });
  expect(say(row({ name: "1" }, [shell("t")]), [{ runs: null, since: 60_000 }], { opener: "login fix" }).detail).toBe("beta · opened by login fix · idle 9m");
  expect(say(row({ name: "1" }, [running("t", ["bun", "dev"])]), [dev])).toEqual({ title: "bun dev", detail: "beta · running 5m", tip: "bun dev · beta · running 5m · ~/code/api", age: "5m" });
  expect(say(row({ name: "1" }, [running("t", ["bun", "dev"])]), [{ ...dev, since: 0 }]).detail).toBe("beta · running");
  // Under its agent a row has room for the time alone, which says idle but not running.
  expect(say(row({ name: "1" }, [shell("t")]), [{ runs: null, since: 60_000 }]).age).toBe("idle 9m");
  expect(say(row({ name: "1" }, [running("t", ["bun", "dev"])]), [{ ...dev, since: 0 }]).age).toBe("running");
  expect(say(row({ name: "1" }, [shell("t")]), [waits], { ended: "login fix" }).detail).toBe("beta · login fix ended");
  // A name someone gave leads, and what runs follows. "Claude Code" on a plain shell is a leftover.
  expect(say(row({ name: "web server", named: true }, [running("t", ["bun", "dev"])]), [dev])).toMatchObject({ title: "web server", detail: "beta · bun dev · running 5m" });
  expect(say(row({ name: "Claude Code", named: true }, [shell("t")]), [waits]).title).toBe("~/code/api");
  expect(say(row({ name: "Claude Code", named: true }, [shell("t")]), [waits], { kept: true }).title).toBe("Claude Code");
  expect(say(row({ name: "zsh", named: true }, [shell("t")]), [waits]).title).toBe("~/code/api");
  // Two terminals: the one that runs something speaks for the tab. Another machine is named, its home isn't known.
  expect(say(row({ name: "1" }, [shell("t"), running("u", ["bun", "dev"])], { name: "beta", machine: "vps" }), [waits, dev])).toMatchObject({ title: "bun dev", detail: "beta · vps · +1 more · running 5m" });
  expect(say(row({ name: "1" }, [shell("t")], { name: "beta", machine: "vps" }), [waits]).title).toBe("/…/api");
});

test("terminal rows: a terminal stands under the agent that opened it, or whose tab it shares", () => {
  const tab = (id: string, ...on: string[]) => ({ tab: { id }, terminals: on.map((x) => ({ t: shell(x), cwd: "" })) });
  const parents: Record<string, string | null> = { mine: "a", viaHelper: "help", help: "a", orphan: "gone", lone: null, loop: "loop2", loop2: "loop", beside: null, opened: "b", elsewhere: "a" };
  const say = (own: any[], shared: any[], rows = ["a", "b"], tabs: Record<string, string[]> = { both: ["a", "b"], kid: ["help"] }) =>
    Object.fromEntries([...underAgents(own, shared, { rows: new Set(rows), parentOf: (x: string) => parents[x] ?? null, agentsIn: (id: string) => tabs[id] ?? [] })]
      .map(([k, v]: any) => [k, v.map((i: any) => (i.at === null ? i.row.tab.id : i.row.terminals[i.at].t.address))]));
  // Opened by it, or by a helper of its. None opened it, its agent is gone, or a loop: under none.
  expect(say([tab("t1", "mine"), tab("t2", "viaHelper"), tab("t3", "orphan"), tab("t4", "lone"), tab("t5", "loop")], [])).toEqual({ a: ["t1", "t2"] });
  // In a tab of two agents: under the one that opened it, else the first. One opened from another tab stays with its own.
  expect(say([], [tab("both", "beside", "opened")])).toEqual({ a: ["beside"], b: ["opened"] });
  expect(say([], [tab("both", "elsewhere")], ["b"])).toEqual({ b: ["elsewhere"] });
  expect(terminalTabs([{ id: "s", tabs: [{ id: "t" }] }], [pane("t", "x")], [shell("x")], () => false)[0].terminals[0].pane).toBe("p-x");
  // A helper's tab: its parent has the row.
  expect(say([], [tab("kid", "beside")])).toEqual({ a: ["beside"] });
});

test("terminal rows: a fold stays while its agent's terminal is there, or on another machine", () => {
  const live = new Map([["a", 1], ["crashed", 1]]);
  expect([...foldTerms(new Set(["gone", "vps/t7", "a"]), "crashed", true, live)]).toEqual(["vps/t7", "a", "crashed"]);
  expect([...foldTerms(new Set(["a", "crashed"]), "a", false, live)]).toEqual(["crashed"]);
});

test("terminal rows: a command too short to read never shows, and times survive a restart without the command", () => {
  const c = new Clocks(null, 0);
  // There when the sidebar started: since when is unknown. Seen later: since then.
  expect(c.look(shell("t"), 1000)).toEqual({ runs: null, since: 0, due: 0 });
  expect(c.look(shell("new"), 20_000)).toEqual({ runs: null, since: 20_000, due: 0 });
  // `ls`: gone before it would show, and the shell's time stays.
  expect(c.look(running("t", ["ls"], 21), 30_000)).toEqual({ runs: null, since: 0, due: 31_500 });
  expect(c.look(shell("t"), 30_050)).toEqual({ runs: null, since: 0, due: 0 });
  // One that stays shows, timed from its start.
  c.look(running("t", ["bun", "dev"], 22), 40_000);
  expect(c.look(running("t", ["bun", "dev"], 22), 41_500)).toEqual({ runs: "bun dev", since: 40_000, due: 0 });
  // A run of short commands never shows one that has just begun.
  c.look(running("t", ["a"], 23), 50_000);
  expect(c.look(running("t", ["b"], 24), 51_600)).toMatchObject({ runs: "bun dev", due: 53_100 });
  c.look(running("t", ["bun", "dev"], 22), 51_700);
  expect(c.written(new Map([["t", 1], ["new", 1]]), 52_000)).toBe(true);
  expect(c.written(new Map(), 52_000)).toBe(false);
  const kept = JSON.stringify(c.seen);
  expect(kept).not.toContain("bun");
  const next = new Clocks(JSON.parse(kept), 100_000);
  expect(next.look(running("t", ["bun", "dev"], 22), 100_500)).toEqual({ runs: "bun dev", since: 40_000, due: 0 });
  // Changed while the sidebar was away, or another shell at the same address: unknown again.
  expect(next.look(shell("new", { pid: 99, foreground: { pid: 99, argv: ["-zsh"] } }), 100_500).since).toBe(0);
  // Another machine can connect late: what it already ran has no known time either.
  const vps = (...ids: string[]) => new Map(ids.map((id) => [`vps/${id}`, 1]));
  next.sees(vps("t1"), 500_000);
  expect(next.look(shell("vps/t1"), 500_000).since).toBe(0);
  next.sees(vps("t1", "t2"), 520_000);
  expect(next.look(shell("vps/t2"), 520_000).since).toBe(520_000);
  // The same when it goes and comes back.
  next.sees(new Map(), 521_000);
  next.written(vps("t2"), 522_000);
  next.sees(vps("t1", "t2"), 525_000);
  expect([next.look(shell("vps/t1"), 525_000).since, next.look(shell("vps/t2"), 525_000).since]).toEqual([0, 520_000]);
  // A closed one goes: at once with no known time, else after 30 days.
  next.written(new Map([["vps/t2", 1]]), 530_000);
  expect(Object.keys(next.seen).sort()).toEqual(["t", "vps/t2"]);
  for (const bad of [[], "x", 3, { t: null }]) expect(new Clocks(bad, 0).look(shell("t"), 1).runs).toBeNull();
});
