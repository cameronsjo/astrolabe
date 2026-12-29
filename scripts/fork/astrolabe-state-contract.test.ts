// FORK(astrolabe-sessions): the relay's state.json contract, read by the mods that draw it.
// astrolabe/tests/fixtures/state-sessions.json is the relay's own fixture, which the relay's
// Rust types round-trip and which shows every session state and harness. A contract change
// edits it, the relay, and the mods that read it in one PR.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import * as tree from "../../defaults/mods/astrolabe-agents/tree.js";
import * as asks from "../../defaults/mods/astrolabe-asks/rows.js";

const here = (p: string) => new URL(`../../${p}`, import.meta.url);
const raw = await readFile(here("astrolabe/tests/fixtures/state-sessions.json"), "utf8");
const fixture = JSON.parse(raw);

// A mod's main.js with its imports dropped, so its pure functions load without the app.
async function load(name: string, names: string[]) {
  const source = (await readFile(here(`defaults/mods/${name}/main.js`), "utf8"))
    .replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");
  return new Function("View", "div", `${source}; return { ${names.join(", ")} };`)(class {}, () => ({}));
}

const live = Object.entries(fixture.sessions as Record<string, any>).filter(([, e]) => e.live === true);

test("needs-you reads the relay fixture: approvals, forms, and only the live sessions", async () => {
  const { parseStateSnapshot } = await load("astrolabe-needs-you", ["parseStateSnapshot"]);
  const snap = parseStateSnapshot(raw);
  expect(snap).not.toBeNull();
  expect(snap.pendingCount).toBe(fixture.pendingCount);
  expect(snap.needsYou.map((i: any) => i.id)).toEqual(fixture.needsYou.map((i: any) => i.id));
  expect(snap.forms.map((f: any) => f.id)).toEqual(fixture.forms.map((f: any) => f.id));
  expect(snap.sessions.map((s: any) => s.id).sort()).toEqual(live.map(([id]) => id).sort());
  // The values the mods know for each field. A value the relay adds shows up in the fixture
  // (astrolabe's protocol test requires every harness and state there) and fails here.
  expect(new Set(Object.values(fixture.sessions as Record<string, any>).map((e) => e.harness))).toEqual(new Set(["claude-code", "pi", "codex", "acp"]));
  for (const e of Object.values(fixture.sessions as Record<string, any>)) expect(["ui", "terminal", "detached"]).toContain(e.mode);
  for (const s of snap.sessions) {
    const e = fixture.sessions[s.id];
    expect(s).toMatchObject({ harness: e.harness, space: e.space, mode: e.mode, state: e.state, createdAtMs: e.createdAtMs });
    expect(s.topic).toBe(e.topic ?? null);
  }
});

test("the sidebar's Chats section draws every live fixture session with a known status and harness", async () => {
  const { parseStateSnapshot } = await load("astrolabe-needs-you", ["parseStateSnapshot"]);
  const sessions = parseStateSnapshot(raw).sessions;
  const rows = tree.relayChats(sessions, [], [], [{ id: "work", name: "Work" }]);
  expect(rows.map((r: any) => r.id).sort()).toEqual(live.map(([id]) => id).sort());
  // The row status for each live state the relay writes. A state the relay adds shows up in
  // the fixture and fails here until the tree draws it on purpose, not as the idle fallback.
  const want: Record<string, string> = { starting: "working", working: "working", blocked: "blocked", done: "done", idle: "idle" };
  for (const r of rows) {
    const e = fixture.sessions[r.id];
    expect(`${e.state}: ${r.status}`).toBe(`${e.state}: ${want[e.state]}`);
    expect(r.harness).toBe({ "claude-code": "Claude Code", pi: "Pi", codex: "Codex", acp: "ACP" }[e.harness as string]);
    expect(r.title).toBe(e.topic ?? "New chat");
    expect(r.where).toBe(e.space === "work" ? "Work" : "");
    // A ui-mode session opens its Chat in a new tab.
    expect(r.click).toEqual({ command: "tab.new", args: { mod: "astrolabe-session", props: { session: r.id } } });
  }
  expect(new Set(rows.map((r: any) => fixture.sessions[r.id].state))).toEqual(new Set(Object.keys(want)));
});

test("Asks lists the fixture's relay approvals and forms", () => {
  const r = asks.relayAsks(fixture);
  expect(r.approvals.map((a: any) => a.id)).toEqual(fixture.needsYou.map((i: any) => i.id));
  const row = (f: any) => (f.inputKind === "question" ? { title: f.questions[0].question, asks: f.questions.length } : { title: f.title });
  expect(r.forms).toEqual(fixture.forms.map((f: any) => ({ id: f.id, session: f.sessionId, ...row(f) })));
  expect(r.forms.some((f: any) => f.asks)).toBe(true);
  expect(asks.relayCount(r)).toBe(fixture.needsYou.length + fixture.forms.length);
});
