// FORK(astrolabe-projects): the home view's pure parts (Linear CAM-2799): the top line and one
// card per project, with its agents and chats as sidebar rows. No herdr import, so
// scripts/fork/astrolabe-projects.test.ts runs each on plain fixtures. homeview.js draws what these
// return and runs what a row or button names. Everything read here is display only: shared
// state is any mod's to write, so each field is checked, and a start still goes through the
// background copy's own checks (astrolabe-projects.start).

// Copies of astrolabe-projects/projects.js' own (mods can't import across folders;
// scripts/fork/astrolabe-projects.test.ts holds them equal).
export function expandHome(folder, homeDir) {
  let f = String(folder ?? "");
  if (f === "~" || f.startsWith("~/")) f = homeDir.replace(/\/+$/, "") + f.slice(1);
  return f.replace(/\/+$/, "") || "/";
}
export function belongs(s, p, ps, homeDir) {
  if (!p?.openable || typeof p.folder !== "string" || (s.machine ?? null) !== (p.machine ?? null)) return false;
  const want = p.machine === null ? expandHome(p.folder, homeDir) : p.folder.replace(/\/+$/, "") || "/";
  const norm = (f) => (p.machine === null ? expandHome(f, homeDir) : String(f).replace(/\/+$/, "") || "/");
  if (s.folder && norm(s.folder) === want) return true;
  const tabs = new Set((s.tabs ?? []).map((t) => t.id));
  const cwd = ps.find((x) => tabs.has(x.tab) && x.cwd)?.cwd;
  return cwd != null && norm(cwd) === want;
}
export const shownField = (p) => `=${encodeURIComponent(JSON.stringify([p?.harness ?? null, p?.mode ?? null, p?.model ?? null, p?.folder ?? null]))}`;

// The count as the footer shows it, in words, as the home view's heading: "6 need you".
export function needsWords(n) {
  const count = Number.isInteger(n) && n > 0 ? Math.min(n, 999) : 0;
  if (count === 0) return "Nothing needs you";
  return count === 1 ? "1 needs you" : `${count} need you`;
}

// Text on one line: control, format and bidi characters dropped, cut to `n`.
const clip = (v, n = 80) => {
  if (typeof v !== "string") return "";
  const s = v.replace(/[\p{Cc}\p{Cf}\u{2028}\u{2029}]+/gu, " ").replace(/\s+/g, " ").trim();
  const chars = Array.from(s);
  return chars.length > n ? `${chars.slice(0, n - 1).join("").trimEnd()}…` : s;
};

// "40s", "14m", "3h", "2d".
export function span(ms) {
  const s = Math.max(0, Math.floor((Number(ms) || 0) / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

// Why a blocked agent waits, in a word or two, from its reason (as the inbox reads it).
const WHY = { permission: "Approval", approval: "Approval", network: "Network", question: "Question", input: "Input", error: "Error" };
export function whyWord(reason) {
  const key = String(reason ?? "").toLowerCase().split(/[^a-z]/)[0];
  return Object.hasOwn(WHY, key) ? WHY[key] : "";
}

// Order in a card, as the sidebar sorts tabs: Needs you, Done, Working, Idle, then newest.
const RANK = { blocked: 4, done: 3, working: 2, idle: 1 };
const STATUS = new Set(Object.keys(RANK));
// A relay session's state as a row status (astrolabe-agents tree.js), and its id's shape.
const CHAT_STATUS = { starting: "working", working: "working", blocked: "blocked", done: "done", idle: "idle" };
const SESSION_ID = /^[A-Za-z0-9_-]{1,64}$/;
// Rows a card shows; the rest is "+N more".
export const ROWS_MAX = 6;

// What an agent puts before its title goes: a status mark, Codex's "[ ! ] " (astrolabe-agents clean).
const clean = (s) => s.replace(/^(?:\[ [!.] \] |[✋⏳]\uFE0F?(?=\s)|(?!(?:\p{Emoji}\uFE0F|[#*]\u20E3))[^\p{L}\p{N}\p{Ps}\p{Pi}\p{Emoji_Presentation}])+/u, "").trim();

// The agent's own title when it says something: not its program, a path or user@host. pi's is
// "π - <session> - <folder>", and without a session it says nothing.
function ownTitle(a, isProgram) {
  const all = clip(a?.title, 1000); // whole: a cut would lose the " - <folder>" pi's name is read by
  const pi = /(?:^|— )π - (.*)$/u.exec(all);
  if (pi) return clip(pi[1].split(" - ").slice(0, -1).join(" - "), 40);
  const title = clean(all);
  return /^[~/]|^[A-Za-z]:\\/.test(all.replace(/^[^\p{L}\p{N}~/]+/u, "")) || title.includes("@") || isProgram(title) ? "" : clip(title, 40);
}

// An agent's name by the sidebar's rule (astrolabe-agents paneLabel): its pane's name; its tab's, when
// it is alone there and that names something (not a position or the program); its own title; else its program.
function agentName(a, alone) {
  const program = clip(a?.program?.name, 40);
  const isProgram = (s) => [program, a?.program?.key].some((p) => typeof p === "string" && s.toLowerCase() === p.toLowerCase());
  const tab = clip(a?.tab_name, 40);
  const named = tab && !/^\d+$/.test(tab) && !isProgram(tab) ? tab : "";
  return clip(a?.pane_name, 40) || (alone ? named : "") || ownTitle(a, isProgram) || named || program || "agent";
}

// What the right of a row says: "14m · $0.92" while working, "done 3m ago", "idle 40m".
export function metaOf(status, since, spend, now) {
  const ago = Number.isFinite(since) && since > 0 ? span(now - since) : "";
  const money = Number.isFinite(spend) && spend > 0 ? `$${spend.toFixed(2)}` : "";
  if (status === "working") return [ago, money].filter(Boolean).join(" · ");
  if (status === "done") return ago ? `done ${ago} ago` : "done";
  if (status === "idle") return ago ? `idle ${ago}` : "idle";
  return money;
}

// One card per openable or listed project, in file order.
// - projects: shared "astrolabe.projects" `projects` records.
// - spaces, agents, panes, terminals: the host's lists. chats: shared "astrolabe.sessions" (raw).
// - spendOf(address): one session's spend today, or null. last: the last finished session.
// → [{ project, space, rows: [{ key, name, why, status, needs, click, meta }], agents, more, last, actions }],
// `agents` every row, as { key, name, status, needs, click }, for the sky.
// A row's `click` and an action's `run` are {command, args}; a row that needs you has
// `needs: true` and its Review runs the same click (focus the agent, or open its chat, where the
// approval card is).
export function cards({ projects, spaces, agents, panes, chats, terminals = [], homeDir, now, spendOf = () => null, last = null }) {
  const sp = Array.isArray(spaces) ? spaces : [];
  const ps = Array.isArray(panes) ? panes : [];
  const ag = Array.isArray(agents) ? agents : [];
  // Sessions whose terminal carries the relay's label show as that agent's row (while a terminal).
  const labeled = new Set((Array.isArray(terminals) ? terminals : []).map((t) => t?.labels?.["astrolabe.session"]).filter((v) => typeof v === "string").map((v) => v.trim()));
  const spaceOfTab = new Map();
  for (const s of sp) for (const t of s?.tabs ?? []) spaceOfTab.set(t.id, s);
  const out = [];
  for (const p of Array.isArray(projects) ? projects : []) {
    if (!p || typeof p.name !== "string" || !p.name) continue;
    const mine = sp.filter((s) => belongs(s, p, ps, homeDir));
    const ids = new Set(mine.map((s) => s.id));
    const rows = [];
    const seen = new Set();
    for (const a of ag) {
      const s = spaceOfTab.get(a?.tab);
      if (!s || !ids.has(s.id) || !STATUS.has(a.status)) continue;
      const pane = typeof a.pane === "string" ? a.pane : null;
      rows.push({
        key: `agent-${a.address ?? pane ?? rows.length}`,
        name: agentName(a, ag.every((o) => o === a || o?.tab !== a.tab)),
        why: a.status === "blocked" ? whyWord(a.reason) : "",
        status: a.status,
        needs: a.status === "blocked",
        click: pane ? { command: "pane.focus", args: { pane } } : null,
        meta: null,
        address: a.address,
        since: Number(a.since),
        at: Number(a.since) || 0,
      });
    }
    for (const c of Array.isArray(chats) ? chats : []) {
      // Raw relay sessions (shared "astrolabe.sessions"), as the sidebar's Chats section reads them.
      const status = CHAT_STATUS[c?.state];
      if (!c || typeof c.id !== "string" || !SESSION_ID.test(c.id) || c.id === "unattributed" || seen.has(c.id) || c.live !== true || !ids.has(c.space) || !status) continue;
      seen.add(c.id);
      const open = ps.find((x) => x?.mod === "astrolabe-session" && x?.session === c.id && typeof x.pane === "string");
      // A labeled terminal already shows as an agent row, unless it is flipped to the chat
      // view (session.flip), which the host's agent list leaves out.
      if (labeled.has(c.id) && !open) continue;
      rows.push({
        key: `chat-${c.id}`,
        name: clip(c.topic, 60) || "New chat",
        why: "Chat",
        status,
        needs: status === "blocked",
        click: open ? { command: "pane.focus", args: { pane: open.pane } } : c.mode === "terminal" ? null : { command: "tab.new", args: { mod: "astrolabe-session", props: { session: c.id } } },
        meta: "",
        at: Number(c.createdAtMs) || 0,
      });
    }
    rows.sort((a, b) => RANK[b.status] - RANK[a.status] || b.at - a.at);
    // Spend is looked up only for the rows shown.
    const shown = rows.slice(0, ROWS_MAX).map(({ at, address, since, ...r }) => (r.meta === null ? { ...r, meta: metaOf(r.status, since, spendOf(address), now) } : r));
    const local = p.machine === null;
    const folder = local && typeof p.folder === "string" ? expandHome(p.folder, homeDir) : null;
    const lastHere = last && folder && typeof last.folder === "string" && expandHome(last.folder, homeDir) === folder ? last : null;
    out.push({ project: p, space: mine[0] ?? null, rows: shown, agents: rows.map(({ key, name, status, needs, click }) => ({ key, name, status, needs, click })), more: rows.length - shown.length, last: lastHere, actions: actionsOf(p, mine[0] ?? null, folder, lastHere) });
  }
  return out;
}

// A card's buttons: New agent (a startable project: the palette's start, checked again by the
// background copy), Diff (a local project: the Diff pane on its folder), Terminal (a shell
// there), Reopen last folder (a shell where the last session ran, when that is here). → [{ id, label, run }]
// `run` null means main.js handles it (open the project, reopen the session).
export function actionsOf(p, space, folder, last) {
  const out = [];
  if (p.startable === true && typeof p.grant === "string") {
    out.push({ id: "new", label: "New agent", run: { command: `astrolabe-projects.start:${p.name}:${p.grant}:${shownField(p)}`, args: {} } });
  }
  if (last) out.push({ id: "resume", label: "Reopen last folder", run: null });
  if (folder && p.openable) {
    const props = { folder, on: null };
    out.push({ id: "diff", label: "Diff", run: space ? { command: "tab.new", args: { space: space.id, mod: "astrolabe-diff", props } } : null });
  }
  if (p.openable) out.push({ id: "terminal", label: "Terminal", run: space && folder ? { command: "tab.new", args: { space: space.id, folder } } : null });
  return out;
}

// The top line's numbers: agents running, spend today and the fullest limit window (null hides
// it). `agents`: the host's list; `spend`, `limitPct`: from the Cost pane's numbers.
export function stats(agents, spend, limitPct) {
  const n = Array.isArray(agents) ? agents.length : 0;
  return {
    agents: n === 1 ? "1 agent" : `${n} agents`,
    spend: Number.isFinite(spend) ? `$${spend.toFixed(2)}` : null,
    limit: Number.isFinite(limitPct) ? `${Math.round(limitPct)}%` : null,
  };
}
