// FORK(terminal-rows): the sidebar's Terminals list (Cameron, 2026-12-27): a row per tab that holds a
// terminal and no agent, so a plain shell is found on the left and not by reading the tab row. What each
// row says is worked out here, from the lists main.js reads once a render; main.js draws it. Pure, no imports.

// A command shorter than this never shows: `ls` in a shell would make its row blink.
const SETTLE_MS = 1500;
// A terminal first seen this soon after the sidebar started was there before: how long it has run is unknown.
const START_MS = 10_000;
const KEEP_MS = 30 * 86400000;

// Harness names a tab can still carry when its agent is gone and only the shell is left.
const HARNESS = new Set(["claude", "claude code", "codex", "pi", "gemini", "antigravity", "opencode"]);
// Programs that run a script: with one, the row names the script.
const RUNNERS = /^(node|bun|deno|python[\d.]*|ruby|perl|bash|zsh|sh|fish)$/;

const baseName = (s) => s.split("/").filter(Boolean).at(-1) ?? s;
const UNSEEN = /[\p{Cc}\p{Cf}]/gu;
const plain = (s, max = 80) => {
  const chars = Array.from(String(s ?? "").slice(0, max * 4).replace(UNSEEN, " ").replace(/\s+/g, " ").trim());
  return chars.length > max ? `${chars.slice(0, max - 1).join("")}…` : chars.join("");
};

// Values given with a name like these stay off the screen: a row is there for as long as its command
// runs, also while the screen is shared.
const SECRET = /password|passwd|token|secret|(?:api|access|private)[-_]?key|authorization|cookie|credential/i;
const HIDDEN = "•••";
function hideSecrets(words) {
  return words.map((raw, i) => {
    const w = raw.replace(/(:\/\/)[^\s/@]+@/g, `$1${HIDDEN}@`);
    const before = words[i - 1] ?? "";
    // `--token abc`, `-u me:pass`: the word after the flag.
    if (/^-[^=:\s]*$|:_authToken$/.test(before) && (SECRET.test(before) || (/^(-u|--user)$/.test(before) && w.includes(":")))) return HIDDEN;
    const name = SECRET.exec(w);
    const cut = name ? w.slice(name.index).search(/[=:\s]/) : -1;
    // `API_KEY=abc`, `Authorization: Bearer abc`, a quoted "deploy --token abc": the rest of the word.
    if (cut >= 0) return `${w.slice(0, name.index + cut + 1)}${HIDDEN}`;
    return w;
  });
}

// Whether a shell waits for a command: its own process is in front, with flags alone (idle.js's rule in
// astrolabe-tabs). With no word from the core on what is in front, a shell counts as waiting.
export function atPrompt(t) {
  if (t?.program?.shell !== true) return false;
  const argv = t.foreground?.argv;
  if (!Array.isArray(argv) || !argv.length) return true;
  if (t.foreground.pid != null && t.pid != null && t.foreground.pid !== t.pid) return false;
  return argv.slice(1).every((a) => typeof a === "string" && (a.startsWith("--") ? !a.includes("=") && !/command/i.test(a) : a.startsWith("-") && !a.includes("c")));
}

// What a terminal runs, as a person would type it ("bun dev", "tail -f app.log"): paths go by their last
// part, and a script by its own name.
export function whatRuns(t) {
  const from = Array.isArray(t?.foreground?.argv) && t.foreground.argv.length ? t.foreground.argv : t?.argv;
  let words = (Array.isArray(from) ? from : []).filter((x) => typeof x === "string" && x).slice(0, 16).map((x) => x.slice(0, 200));
  if (!words.length) return plain(t?.program?.name) || "Terminal";
  if (words.length > 1 && RUNNERS.test(baseName(words[0]).replace(/^-/, "")) && words[1].includes("/")) words = words.slice(1);
  return plain(hideSecrets(words).map((w, i) => ((i === 0 || /^(~|\.{0,2})\//.test(w)) && !/\s/.test(w) ? baseName(w).replace(/^-/, "") : w)).join(" "));
}

// A folder as a row shows it: "~/code/api", or "~/…/api" when it is deeper, since its end is what tells it apart.
export function folderText(path, home) {
  if (typeof path !== "string" || !path) return "";
  const h = String(home ?? "").replace(/\/+$/, "");
  const parts = (h && (path === h || path.startsWith(`${h}/`)) ? `~${path.slice(h.length)}` : path).split("/").filter((x, i) => x || i === 0);
  if (parts.length === 1) return plain(parts[0] || "/");
  return plain(parts.length > 3 ? `${parts[0]}/…/${parts.at(-1)}` : parts.join("/"));
}

// The tabs with a terminal and no agent, in the projects' and tabs' own order (the tab row's, so a row never
// jumps): [{ tab, space, shown, terminals }]. `held(tab)`: whether an agent, crashed ones too, is in it.
export function terminalTabs(spaces, panes, terminals, held) {
  const byAddress = new Map((terminals ?? []).map((t) => [t?.address, t]));
  const byTab = new Map();
  for (const p of panes ?? []) {
    const t = p?.terminal ? byAddress.get(p.terminal) : null;
    if (!t || t.state === "exited" || t.program?.agent === true) continue;
    const cwd = p.cwd || t.foreground?.cwd || t.cwd || "";
    if (!byTab.has(p.tab)) byTab.set(p.tab, []);
    byTab.get(p.tab).push({ t, cwd, pane: p.pane });
  }
  return (spaces ?? []).flatMap((space) => (space.tabs ?? [])
    .filter((tab) => byTab.has(tab.id) && !held(tab.id))
    .map((tab) => ({ tab, space, shown: space.active === true && tab.active === true, terminals: byTab.get(tab.id) })));
}

// Which terminals sit under which agent: agent address -> [{ row, at }], `at` the one terminal of a row
// that shares the agent's tab, null for a tab of its own. own: terminalTabs with no agent in them, each
// under the agent that opened it. shared: terminalTabs with agents, each terminal under the agent that
// opened it when that is in the tab, else under the tab's first. rows: the agents that have a row; a helper
// hands its terminals up to the nearest one. agentsIn(tab): the tab's agents. parentOf(address).
export function underAgents(own, shared, { rows, parentOf, agentsIn }) {
  const climb = (address) => {
    for (let i = 0, a = address; a && i < 32; i++, a = parentOf(a)) if (rows.has(a)) return a;
    return null;
  };
  const under = new Map();
  const put = (agent, item) => {
    if (agent) under.set(agent, [...(under.get(agent) ?? []), item]);
  };
  for (const row of own) put(row.terminals.map((x) => climb(parentOf(x.t.address))).find(Boolean) ?? null, { row, at: null });
  for (const row of shared) {
    const hosts = agentsIn(row.tab.id).map(climb).filter(Boolean);
    row.terminals.forEach((x, at) => {
      const opener = climb(parentOf(x.t.address));
      put(hosts.includes(opener) ? opener : hosts[0] ?? null, { row, at });
    });
  }
  return under;
}

// The agents whose terminals are folded, once `address` folds or opens. Those whose terminal is gone (`live`:
// every terminal by address, a crashed agent's too) drop out; another machine's stay, as it can be away for now.
export function foldTerms(folded, address, fold, live) {
  const next = new Set([...folded].filter((x) => x !== address && (x.includes("/") || live.has(x))));
  return fold ? next.add(address) : next;
}

// How long each terminal has been at what it does now. The core keeps no times, so the sidebar notes
// them as it sees them; `seen` (address -> { pid, front, since, next }) is kept over restarts and holds no command.
export class Clocks {
  constructor(seen, started) {
    this.seen = Object.fromEntries(Object.entries(seen && typeof seen === "object" && !Array.isArray(seen) ? seen : {}).filter(([, c]) => c && typeof c === "object"));
    this.started = started;
    this.machines = new Map(); // another machine -> when it came in (`sees`)
    this.words = new Map(); // address -> what its row says it runs, null at a prompt
  }

  // Notes when each other machine's terminals come in: it can connect late, or again. `live`: every
  // terminal by address. Called before the looks.
  sees(live, now) {
    const here = new Set();
    for (const address of live.keys()) if (address.includes("/")) here.add(address.slice(0, address.lastIndexOf("/")));
    for (const m of this.machines.keys()) if (!here.has(m)) this.machines.delete(m);
    for (const m of here) if (!this.machines.has(m)) this.machines.set(m, now);
  }

  // Since when a terminal first seen now has done what it does: now, or 0 (unknown) for one that was
  // there when its machine came in.
  first(address, now) {
    const came = address.includes("/") ? this.machines.get(address.slice(0, address.lastIndexOf("/"))) ?? now : this.started;
    return now - came < START_MS ? 0 : now;
  }

  // Looks at one terminal: { runs, since, due }. `runs` is null at a prompt; `since` 0 when unknown;
  // `due`: when to look again for a change that is not old enough to show. `this.dirty`: `seen` changed.
  look(t, now) {
    const runs = atPrompt(t) ? null : whatRuns(t);
    const front = runs === null ? 0 : t.foreground?.pid ?? -1;
    const pid = t.pid ?? null;
    let c = this.seen[t.address];
    // New here, or changed while the sidebar was away.
    if (!c || c.pid !== pid || (c.front !== front && !this.words.has(t.address))) {
      c = this.seen[t.address] = { pid, front, since: this.first(t.address, now), next: 0 };
      this.dirty = true;
    }
    if (c.front === front) {
      c.next = 0;
      this.words.set(t.address, runs);
      return { runs, since: c.since, due: 0 };
    }
    // Something else is in front: it shows once it has stayed for SETTLE_MS.
    if (!c.next || c.nextFront !== front) [c.next, c.nextFront] = [now, front];
    if (now - c.next < SETTLE_MS) return { runs: this.words.get(t.address), since: c.since, due: c.next + SETTLE_MS };
    this.seen[t.address] = { pid, front, since: c.next, next: 0 };
    this.words.set(t.address, runs);
    this.dirty = true;
    return { runs, since: this.seen[t.address].since, due: 0 };
  }

  // Drops terminals gone for long, and says whether `seen` needs writing.
  written(live, now) {
    if (!this.dirty) return false;
    this.dirty = false;
    // One with no known time has nothing to keep once the terminals have had a minute to come in.
    for (const [k, c] of Object.entries(this.seen)) if (!live.has(k) && (c.since ? now - c.since > KEEP_MS : now - this.started > 60_000)) delete this.seen[k];
    return true;
  }
}

// A row's words: { title, detail, tip, age }, `age` the short one a row under its agent shows ("2h", "idle 3h"). The tab's own name leads when someone gave it one that says
// something; else what runs, or the folder of a shell at its prompt. `opener`: the agent that opened it;
// `ended`: that agent's name when it is gone.
export function rowWords(row, looks, { home = "", opener = null, ended = null, now = 0, duration, kept = false } = {}) {
  const { tab, space, terminals } = row;
  // Of several terminals the row speaks for one that runs something, else for the first.
  const at = Math.max(0, looks.findIndex((l) => l.runs !== null));
  const { runs, since } = looks[at];
  const does = runs ?? (folderText(terminals[at].cwd, space.machine ? "" : home) || "Terminal");
  const name = plain(tab.name);
  const own = tab.named === true && name && !/^\d+$/.test(name) && (kept || !HARNESS.has(name.toLowerCase())) && name !== terminals[at].t.program?.name ? name : "";
  const more = terminals.length - 1;
  const age = since ? `${runs === null ? "idle" : "running"} ${duration(now - since)}` : runs === null ? "" : "running";
  const detail = [plain(space.name), plain(space.machine), own && own !== does ? does : "", more ? `+${more} more` : "", opener ? `opened by ${plain(opener, 40)}` : "", age, ended ? `${plain(ended, 40)} ended` : ""].filter(Boolean).join(" · ");
  return { title: own || does, detail, tip: [own || does, detail, runs === null ? "" : folderText(terminals[at].cwd, space.machine ? "" : home)].filter(Boolean).join(" · "), age: runs === null || !since ? age : duration(now - since) };
}
