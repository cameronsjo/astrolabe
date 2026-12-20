// FORK(auto-sort): a new session moves once into the project for its repo
// (cameronsjo/herdr-app#428).
//
// A session opens in whichever project is showing. Soon after it starts, its
// "repo" label says which repo it works in, and this mod moves its tab into that
// repo's project: the one made in the repo's folder, else the one made in a repo
// that holds it. It decides once per session, so a tab moved by hand stays put,
// and it never touches a session older than FRESH_MS. It moves tabs on this
// computer only: not a worker's, not one shared with another agent, and not a
// project's last tab, which would close the project. The shown tab stays shown.
//
// Runs in the background, with no block of its own (src/window/fork_mods.rs), and
// looks every two seconds: background copies aren't redrawn when terminals change.

import { View, div } from "gpui-kit";
import { terminals, spaces, agents, run, notify, checking, nextCommand, readTextFile } from "herdr";

const EVERY = 2000;
// A session in a terminal older than this is never moved: an agent typed into a shell that
// has been open for a while is where the person put it.
const FRESH_MS = 10 * 60 * 1000;
// A move that never shows is asked for this many times, RETRY_MS apart: a tab that is still
// getting its pane refuses to move, and each refusal shows a toast.
const TRIES = 3;
const RETRY_MS = 10 * 1000;
// The most moves a preview lists.
const LISTED = 12;

const trim = (folder) => (folder ?? "").replace(/[\\/]+$/, "");
const base = (folder) => trim(folder).split(/[\\/]/).pop();
const inside = (folder, parent) => trim(folder).startsWith(trim(parent)) && /^[\\/]/.test(trim(folder).slice(trim(parent).length));

// The repo a session says it works in, or null. Its name becomes part of a path
// below, so only a plain folder name counts.
function repoOf(terminal) {
  const repo = terminal.labels?.repo;
  return typeof repo === "string" && /^[^\\/]+$/.test(repo) && repo !== "." && repo !== ".." ? repo : null;
}

// The project for "repo", or null when none or more than one fits. "holds(folder,
// repo)": whether a project's folder is a repo with "repo" checked out right in it.
async function projectFor(repo, all, holds) {
  const local = all.filter((s) => s.machine === null && trim(s.folder));
  const own = local.filter((s) => base(s.folder) === repo);
  if (own.length) return own.length === 1 ? own[0] : null;
  const holding = [];
  for (const s of local) if (await holds(trim(s.folder), repo)) holding.push(s);
  return holding.length === 1 ? holding[0] : null;
}

// Why a session stays where it is, before its repo is looked at, or null.
// "counts": tab id -> agents in it.
function fixed(agent, terminal, space, counts) {
  if (terminal?.state !== "live" || !space || space.machine !== null) return "not running on this computer";
  if (terminal.parent || terminal.labels?.project || terminal.labels?.under) return "it belongs with another session";
  if (counts.get(agent.tab) !== 1) return "its tab holds another agent";
  return null;
}

// Why a session stays where it is, given the project for its repo, or null to move it.
function stays(space, target) {
  if (!target) return "no one project for its repo";
  if (target.id === space.id) return "already there";
  // Opened in a project for one part of the repo (a plugin's folder): closer than the repo's own.
  if (inside(space.folder, target.folder)) return "its project is part of that repo";
  if (space.tabs.length < 2) return "it is its project's last tab";
  return null;
}

// What to do with each agent: {address, tab, name, from, to, why}. "why" is null for
// a move, and "waiting" until the session says its repo.
async function survey(list, all, spaceList, holds) {
  const byAddress = new Map(all.map((t) => [t.address, t]));
  const byId = new Map(spaceList.map((s) => [s.id, s]));
  const counts = new Map();
  for (const a of list) counts.set(a.tab, (counts.get(a.tab) ?? 0) + 1);
  const rows = [];
  for (const a of list) {
    const terminal = byAddress.get(a.address), from = byId.get(a.space);
    const row = { address: a.address, tab: a.tab, name: a.tab_name, from, to: null, why: fixed(a, terminal, from, counts) };
    if (!row.why) {
      const repo = repoOf(terminal);
      row.to = repo && await projectFor(repo, spaceList, holds);
      row.why = repo ? stays(from, row.to) : "waiting";
    }
    rows.push(row);
  }
  return rows;
}

// The records to keep, address@created -> {space, tries, next, done?} ("next": when it may
// first or next be moved), and the sessions still
// to decide, as address -> record. A core that starts over hands out old addresses
// again, so the time it started is part of the key.
function young(list, all, records, now) {
  const byAddress = new Map(all.map((t) => [t.address, t]));
  const kept = {}, open = new Map();
  for (const [key, record] of Object.entries(records)) {
    if (now - Number(key.slice(key.lastIndexOf("@") + 1)) < FRESH_MS) kept[key] = { ...record };
  }
  for (const a of list) {
    const created = byAddress.get(a.address)?.created_ms;
    if (typeof created !== "number" || now - created >= FRESH_MS) continue;
    const record = kept[`${a.address}@${created}`] ??= { space: a.space, tries: 0, next: now + EVERY };
    // No longer in the project it opened in: moved, by this mod or by hand.
    if (record.space !== a.space) record.done = true;
    if (!record.done) open.set(a.address, record);
  }
  return { kept, open };
}

// A name on one toast line: a tab takes its name from its agent, which can put anything there.
const label = (name) => String(name).replace(/[\p{C}\p{Zl}\p{Zp}]+/gu, " ").trim().slice(0, 40);

// Whether "folder" is a repo with a checkout of "repo" right inside it.
async function holds(folder, repo) {
  const isRepo = async (path) => (await readTextFile(`${path}/.git/HEAD`).catch(() => null)) !== null;
  return (await isRepo(folder)) && (await isRepo(`${folder}/${repo}`));
}

export default class AutoSort extends View {
  init(_props, cx) {
    if (checking()) return;
    this.records = {};
    try {
      const stored = JSON.parse(localStorage.getItem("records") ?? "{}");
      this.records = Object.fromEntries(Object.entries(stored ?? {}).filter(([, r]) => typeof r?.space === "string" && typeof r?.tries === "number" && typeof r?.next === "number"));
    } catch {}
    this.json = JSON.stringify(this.records);
    this.looking = false;
    cx.timer.every(EVERY, () => cx.spawn(() => this.tick()));
    cx.spawn(async () => {
      for (;;) {
        const command = await nextCommand();
        // One bad command must not end the loop: later ones would go nowhere.
        try {
          await this.command(command);
        } catch (e) {
          notify({ title: "Auto-sort", body: `${command} failed: ${e?.message ?? e}`, level: "error" });
        }
      }
    });
  }

  async command(command) {
    if (command === "on" || command === "off") {
      localStorage.setItem("off", command === "off" ? "1" : "");
      notify({ title: "Auto-sort", body: command === "off" ? "Off. New sessions stay where they open." : "On. A new session moves to its repo's project.", level: "info" });
    } else if (command === "preview") {
      const moves = (await survey(agents(), terminals(), spaces(), holds)).filter((r) => !r.why);
      const lines = moves.slice(0, LISTED).map((r) => `${label(r.name)}: ${label(r.from.name)} → ${label(r.to.name)}`);
      if (moves.length > LISTED) lines.push(`and ${moves.length - LISTED} more`);
      notify({ title: "Auto-sort", body: lines.length ? `These sit outside their repo's project. Only one whose terminal opened in the last 10 minutes moves by itself.\n${lines.join("\n")}` : "No session sits outside its repo's project.", level: "info" });
    } else {
      throw new Error("use preview, on or off");
    }
  }

  async tick() {
    if (this.looking) return;
    this.looking = true;
    try {
      const { kept, open } = young(agents(), terminals(), this.records, Date.now());
      this.records = kept;
      // Opened while this is off: it stays, also once this is on again.
      const off = () => {
        if (!localStorage.getItem("off")) return false;
        for (const record of open.values()) record.done = true;
        return true;
      };
      if (off()) return;
      const rows = open.size ? await survey(agents(), terminals(), spaces(), holds) : [];
      // Files were read meanwhile: move only a tab that is still where it was.
      const now = new Map(agents().map((a) => [a.address, a]));
      for (const row of rows) {
        const record = open.get(row.address), agent = now.get(row.address);
        if (!record || row.why === "waiting" || agent?.tab !== row.tab || agent.space !== record.space) continue;
        if (row.why || record.tries >= TRIES) {
          record.done = true;
          continue;
        }
        if (Date.now() < record.next) continue;
        // Files were read meanwhile: the project may be down to its last tab now.
        const from = spaces().find((s) => s.id === record.space);
        if (!from || stays(from, row.to)) continue;
        // Turned off while files were read: nothing moves after the notice says off (#440).
        if (off()) return;
        // Done only once the tab shows in its new project: run() doesn't report a failed move.
        record.tries += 1;
        record.next = Date.now() + RETRY_MS;
        run("tab.move_to_space", { id: row.tab, space: row.to.id });
        // One move a look: two at once could take a project's last two tabs, which closes it.
        break;
      }
    } finally {
      this.looking = false;
      const json = JSON.stringify(this.records);
      if (json !== this.json) localStorage.setItem("records", this.json = json);
    }
  }

  render() {
    return div();
  }
}
