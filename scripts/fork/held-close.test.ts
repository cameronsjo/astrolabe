// FORK(held-close): the held list's mods: the list dialog, the foot's Held line and chip, and the
// tray's and Home's Parked lists and parked-end leaving held terminals out.
import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";

// A mod file's functions with its imports replaced by `env` (as scripts/fork-mods.test.ts loads mods).
async function load(path: string, names: string[], env: Record<string, unknown> = {}) {
  const source = (await readFile(new URL(`../../defaults/mods/${path}`, import.meta.url), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");
  return new Function("View", "div", "h_flex", ...Object.keys(env), `${source}; return { ${names.join(", ")} };`)(class {}, () => ({}), () => ({}), ...Object.values(env));
}

test("the footer chip names the held count and the live agents, and hides with none", async () => {
  const { heldLabel } = await load("sheet-side/held-fork.js", ["heldLabel"]);
  expect(heldLabel(null)).toBeNull();
  expect(heldLabel({ count: 0, agents: 0 })).toBeNull();
  expect(heldLabel({ count: 1, agents: 0 })).toBe("1 closed");
  expect(heldLabel({ count: 2, agents: 1 })).toBe("2 closed · 1 agent");
  expect(heldLabel({ count: 3, agents: 4 })).toBe("3 closed · 4 agents");
});

test("the list dialog reads the shared list and counts down to the deadline", async () => {
  let value: unknown = { count: 1, items: [{ id: "space-1", kind: "space", name: "alpha", running: 2, agents: 1, deadline_ms: 0 }] };
  const { heldItems, left, detail } = await load("held/main.js", ["heldItems", "left", "detail"], { shared: () => value });
  expect(heldItems().map((i: any) => i.id)).toEqual(["space-1"]);
  value = null;
  expect(heldItems()).toEqual([]);
  expect(left(1_000_000 + 4 * 60_000, 1_000_000)).toBe("4 min left");
  expect(left(1_000_000 + 30_000, 1_000_000)).toBe("under a minute left");
  expect(left(0, 1_000_000)).toBe("under a minute left");
  expect(detail({ kind: "tab", space: "beta", running: 1, agents: 0 })).toBe("tab in beta · 1 running");
  expect(detail({ kind: "space", running: 2, agents: 2 })).toBe("space · 2 running, 2 agents");
});

test("the tray's Parked lists and parked-end leave a listed hold's terminals out", async () => {
  const terminals = [
    { address: "t1", state: "live" },
    { address: "t2", state: "live" },
    { address: "t3", state: "live", labels: { "herdr.held": "space-1", "herdr.space": "" } },
    { address: "t4", state: "live", labels: { "herdr.held": "space-0", "herdr.space": "" } },
  ];
  const held = { count: 1, items: [{ id: "space-1", terminals: ["t3"] }] };
  const panes = [{ pane: "p1", terminal: "t1" }];
  const { parkedRows } = await import("../../defaults/mods/astrolabe-asks/parked.js");
  // t4's hold is no longer listed (held.json lost): it shows as parked rather than run unseen.
  expect(parkedRows(terminals, panes, null, "/h", held).map((r: any) => r.id)).toEqual(["t2", "t4"]);
  expect(parkedRows(terminals, panes, null, "/h").map((r: any) => r.id)).toEqual(["t2", "t3", "t4"]);
  // parked-end clocks, ends and sweeps only what isn't held.
  const src = await readFile(new URL("../../defaults/mods/parked-end/main.js", import.meta.url), "utf8");
  const unheld = new Function("shared", `const idOf = (t) => t.address ?? t.terminal ?? t.id ?? null;\n${src.match(/^const unheld = [\s\S]*?^};$/m)![0]}\nreturn unheld;`)(() => held);
  expect(unheld(terminals).map((t: any) => t.address)).toEqual(["t1", "t2", "t4"]);
  // Both of the tray's Parked lists (its tab and Home's) pass the holds in.
  const tray = await readFile(new URL("../../defaults/mods/astrolabe-asks/tray.js", import.meta.url), "utf8");
  expect(tray.match(/parkedRows\(terminals\(\), panes\(\), ending, home\(\), shared\("fork\.held"\)\)/g)?.length).toBe(2);
  expect(tray).not.toMatch(/parkedRows\(terminals\(\), panes\(\), ending, home\(\)\)/);
  for (const call of ["unheld(terminals()).filter((t) => !ending[idOf(t)])", "shells(unheld(terminals()), panes(), focused())", "planAgents(unheld(terminals()), panes()"]) expect(src).toContain(call);
});

test("the Held line sits in astrolabe-agents' foot, and sheet-side's chip steps aside where it does", async () => {
  const [sheet, agents] = await Promise.all(["sheet-side/held-fork.js", "astrolabe-agents/held.js"].map((f) => readFile(new URL(`../../defaults/mods/${f}`, import.meta.url), "utf8")));
  const label = (s: string) => s.match(/^export function heldLabel[\s\S]*?^}$/m)![0];
  expect(label(sheet)).toBe(label(agents));
  const { agentsFoot } = await load("sheet-side/held-fork.js", ["agentsFoot"]);
  const layout = JSON.parse(await readFile(new URL("../../defaults/layouts/astrolabe.json", import.meta.url), "utf8"));
  const main = JSON.parse(await readFile(new URL("../../defaults/layouts/main.json", import.meta.url), "utf8"));
  expect(agentsFoot(layout)).toBe(true);
  expect(agentsFoot(main)).toBe(false);
  const wiring = await readFile(new URL("../../defaults/mods/astrolabe-agents/main.js", import.meta.url), "utf8");
  expect(wiring).toContain('const heldAct = () => run("held.reopen");');
  expect(wiring).toContain(".when(Boolean(held), (el) => el.child(collapsed ? heldDot(t, held, heldAct) : heldLine(t, held, heldAct)))");
});

test("the shipped keys bind held.reopen on a free key", async () => {
  const mac = JSON.parse(await readFile(new URL("../../defaults/keys.macos.json", import.meta.url), "utf8"));
  const other = JSON.parse(await readFile(new URL("../../defaults/keys.json", import.meta.url), "utf8"));
  expect(mac.global["cmd-alt-t"]).toBe("held.reopen");
  expect(other.global["ctrl-alt-shift-t"]).toBe("held.reopen");
  const bound = (keys: any, key: string) => Object.values(keys).filter((s: any) => s && typeof s === "object" && key in s).length;
  expect(bound(mac, "cmd-alt-t")).toBe(1);
  expect(bound(other, "ctrl-alt-shift-t")).toBe(1);
});
