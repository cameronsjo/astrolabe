// FORK(name-sync): one name follows one agent onto its tab (the TUI fork's
// cameronsjo/herdr#97, cameronsjo/herdr-app#10).
//
// A terminal started with a name (`hc run --name fix-login …`) names its tab,
// when it is the only named terminal there and nobody named the tab. When that
// terminal's name changes later, a tab still called by the old name follows it.
// A tab someone renamed to anything else is left alone.
//
// A tab with no named terminal is named once, from the first task of the first
// agent in it (Linear CAM-2382). While the tab still shows the name this mod gave
// it, or its agent's own name, a later change of that name (`/rename`, a new
// summary, a new `agent-title` label from any harness) renames it again (Linear
// CAM-2729). A name anyone else gives the tab pins it: it stays until the tab
// shows its agent's name again, or the person runs `name-sync.follow` ("Name
// sync: Follow the agent's name" in the palette). The name is stored on the tab
// alone, and a sidebar row for the only agent there reads it. Runs in the
// background, with no block of its own (src/window/fork_mods.rs), and looks every
// two seconds: background copies aren't redrawn when terminals change.

import { View, div } from "gpui-kit";
import { terminals, spaces, panes, agents, machines, run, notify, checking, focused, nextCommand, shared, setShared } from "herdr";

const EVERY = 2000;
// Looks before a remote machine missing from machines() is taken to be removed.
const SETTLED = 30;
// A rename that never shows on its tab is asked for this many times, each wait
// twice the last (1, 2, 4, ... looks), then given up until its name changes.
const TRIES = 6;
// Looks in a row a tab given up on may be missing before the give-up goes with
// it: a remote machine's tabs vanishing for a look or two keep it.
const GONE = 3;

// Terminal address -> the tab whose pane shows it, from the app's own model.
// Not the terminal's herdr.tab label: an agent can rewrite its labels, and
// would then get another tab renamed.
function tabsByTerminal(all) {
  const where = new Map();
  for (const p of all) if (p.terminal && !where.has(p.terminal)) where.set(p.terminal, p.tab);
  return where;
}

const machineOf = (address) => (address.includes("/") ? address.slice(0, address.indexOf("/")) : "");

// The tab.rename calls to make, and what each named terminal was called and
// where. `all`: terminals(); `tabs`: id -> TabInfo; `last`: address ->
// {name, tab, asked?} last decided on (tab null: kept from a build that stored
// bare names, so it matches whatever tab the terminal is in; `asked`: a rename
// asked for and not yet seen on the tab, and `name` may be missing when there
// was none before it); `where`: address -> tab id, from tabsByTerminal.
function plan(all, tabs, last, where) {
  const tabOf = (t) => where.get(t.address);
  const named = all.filter((t) => t.state === "live" && typeof t.name === "string" && t.name.trim() && tabOf(t));
  const perTab = new Map();
  for (const t of named) perTab.set(tabOf(t), (perTab.get(tabOf(t)) ?? 0) + 1);
  const renames = [];
  // Keep what we knew of terminals on a machine with nothing listed now (offline,
  // or its core still starting): when they come back, a rename made meanwhile
  // still follows. A machine that lists terminals has forgotten the rest.
  const listed = new Set(all.map((t) => t.address));
  const machines = new Set(all.map((t) => machineOf(t.address)));
  const seen = Object.fromEntries(Object.entries(last).filter(([address]) => !listed.has(address) && !machines.has(machineOf(address))));
  // A live terminal shown in no pane right now (swapped out, not yet adopted)
  // keeps its record, so a rename meanwhile still follows once it is shown again.
  for (const t of all) if (t.state === "live" && !tabOf(t) && last[t.address]) seen[t.address] = last[t.address];
  for (const t of named) {
    const id = tabOf(t), tab = tabs.get(id), name = t.name.trim(), prev = last[t.address];
    // Nothing to decide yet (its tab isn't shown yet, or another named terminal
    // shares it): keep what we knew, so the decision is made once it can be.
    if (!tab || perTab.get(id) !== 1) {
      if (prev) seen[t.address] = prev;
      continue;
    }
    // A terminal new to this tab counts as unseen.
    const mine = prev && (prev.tab === id || prev.tab === null) ? prev : undefined;
    const before = mine?.name;
    // New to us: only a tab nobody named. Renamed: a tab still called the old name too,
    // or the name last asked for (it landed just as the terminal's name changed again).
    const follows = (before !== name && (!tab.named || (before !== undefined && tab.name === before)))
      || (typeof mine?.asked === "string" && tab.name === mine.asked);
    if (follows && tab.name !== name) {
      renames.push({ id, name });
      // Record the name asked for, apart from the one decided on, until the tab
      // shows it: run() doesn't report a failed rename, so the next look decides
      // (and renames) again.
      seen[t.address] = mine ? { ...mine, asked: name } : { tab: id, asked: name };
      continue;
    }
    seen[t.address] = { name, tab: id };
  }
  return { renames, seen };
}

// A mod can't import another mod's code: DROP, JOINED, segmenter and clusters
// are agents/fork.js's, clean and the path test astrolabe-agents', and a test
// pins them (scripts/fork-mods.test.ts).
const DROP = /[\u0000-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u2064\u2066-\u206f\u3164\ufeff\uffa0\ufff9-\ufffb\u{e0000}-\u{e007f}]+/gu;
// Code points that belong to the one before them: a cut never ends just before one.
const JOINED = /^[\p{M}\u200d\ufe0e\ufe0f\u{1f3fb}-\u{1f3ff}\u{e0020}-\u{e007f}]$/u;
const segmenter = typeof Intl !== "undefined" && typeof Intl.Segmenter === "function" ? new Intl.Segmenter() : null;
// Without Intl.Segmenter (QuickJS): code points, with joiners, marks, variation
// selectors and skin tones kept on the character before them, and regional
// indicators (flags) in pairs.
function clusters(s) {
  const out = [];
  let ri = false;
  for (const c of s) {
    const isRi = c >= "\u{1f1e6}" && c <= "\u{1f1ff}";
    const last = out.at(-1);
    if (last !== undefined && (JOINED.test(c) || last.endsWith("\u200d") || (isRi && ri))) {
      out[out.length - 1] += c;
      ri = false;
    } else {
      out.push(c);
      ri = isRi;
    }
  }
  return out;
}
const clean = (s) => (s ?? "").replace(/^(?:\[ [!.] \] |[✋⏳]\uFE0F?(?=\s)|(?!(?:\p{Emoji}\uFE0F|[#*]\u20E3))[^\p{L}\p{N}\p{Ps}\p{Pi}\p{Emoji_Presentation}])+/u, "").trim();

const NAME_MAX = 32;
// Cut back to a space only when this much of the name is left.
const NAME_WORD = 16;
// The most UTF-16 code units a name holds: one character can be any number of
// them, so counting characters alone bounds nothing.
const NAME_UNITS = 64;
// A run of combining marks past its fourth.
const EXTRA_MARKS = /(\p{M}{4})\p{M}+/gu;

// A tab name from a task: its first line that isn't blank (the Astrolabe relay's
// rule for a session topic), on one line and short. null when nothing can show.
function taskName(value) {
  if (typeof value !== "string") return null;
  const first = value.slice(0, 4096).split("\n").find((l) => l.trim());
  if (!first) return null;
  // \p{Cs} is half a character, which the read above can end on: tab.rename can't take it.
  const line = first.replace(DROP, " ").replace(/\p{Cs}/gu, "").replace(/\s+/g, " ").replace(EXTRA_MARKS, "$1").trim();
  // Digits alone would read as a tab number.
  if (!line || /^\d+$/.test(line)) return null;
  const parts = segmenter ? Array.from(segmenter.segment(line), (g) => g.segment) : clusters(line);
  if (parts.length <= NAME_MAX && line.length <= NAME_UNITS) return line;
  // The leading whole characters within both limits, leaving room for the ellipsis.
  let fit = 0;
  for (let units = 0; fit < NAME_MAX - 1 && units + parts[fit].length < NAME_UNITS; fit++) units += parts[fit].length;
  let kept = parts.slice(0, fit);
  const space = parts[fit] === " " ? -1 : kept.lastIndexOf(" ");
  if (space >= NAME_WORD) kept = kept.slice(0, space);
  const cut = kept.join("").replace(/[ .,:;!?\-–—([{"'/|]+$/, "");
  // A rule of dashes or dots strips away whole: that's no name.
  return cut ? `${cut}…` : null;
}

// Harnesses whose terminal title is a task summary that a rename changes.
// Antigravity never retitles its terminal (astrolabe-agents), so it publishes an agent-title label instead.
const TITLE_APPS = new Set(["claude-code"]);
// Titles those harnesses show before they have a task.
const GENERIC_TITLES = new Set(["Claude Code"]);

// The title, when it says what the agent is doing: not a program name, the
// address, a path or user@host.
function titleTask(agent) {
  const live = clean(agent.title);
  // clean() would strip a path's leading ~ or /: test the title with only its status glyph gone.
  const path = /^[~/]|^[A-Za-z]:\\/.test((agent.title ?? "").replace(/^[^\p{L}\p{N}~/]+/u, ""));
  const telling = live && live !== agent.address && live !== agent.program?.name && !path && !live.includes("@")
    && live.toLowerCase() !== agent.program?.key && !/^claude(?:$|[\s-])/.test(live);
  return telling && !GENERIC_TITLES.has(live) ? live : null;
}

// What the agent calls its work now, for its tab to follow: its `agent-title`
// label (any harness can publish one: `hc label <t> agent-title=<name>`), else
// a telling title from a TITLE_APPS harness. Uncut; null for none.
function liveTitle(agent, terminal) {
  const label = terminal?.labels?.["agent-title"];
  if (typeof label === "string" && taskName(label)) return label;
  return agent && TITLE_APPS.has(agent.app) ? titleTask(agent) : null;
}

// Whether liveTitle came from the agent-title label: a name the agent chose, never an automatic summary.
const labelled = (terminal) => typeof terminal?.labels?.["agent-title"] === "string" && taskName(terminal.labels["agent-title"]) !== null;

// What the agent in `terminal` offers as its task, best first. `now`: usable at
// once; a fallback waits a look, so a published task can overtake it.
function taskOf(agent, terminal, worked) {
  const topic = taskName(terminal.labels?.topic);
  if (topic) return { name: topic, now: true };
  // Only Claude Code's title is a task summary, and only once it has had a task:
  // a resumed session still shows its last one while it waits.
  const label = taskName(terminal.labels?.["agent-title"]);
  const name = label ?? (worked && TITLE_APPS.has(agent.app) ? taskName(titleTask(agent)) : null);
  return name ? { name, now: false } : null;
}

// A named tab's record. `prev`: its record from the last look; `agent`: its
// owner, or the first agent in it; `terminal`: that agent's terminals() entry.
// {done: true}: someone else's name, pinned. {done, owner, name, title?,
// asked?}: a name this tab follows, the owner's title when last looked at, and
// a rename asked for and not shown yet. {follow: true}: the person asked it to
// follow again (name-sync.follow). A rename to ask for goes in `renames`.
function namedRecord(id, tab, prev, agent, terminal, renames) {
  const raw = agent ? liveTitle(agent, terminal) : null;
  const current = taskName(raw);
  // Asked to follow: take the agent's name now. With none yet, wait for one.
  if (prev?.follow) {
    // Renamed by hand while waiting: the person changed their mind, pinned.
    if (typeof prev.name === "string" && tab.name !== prev.name) return { done: true };
    if (!current) return prev;
    const asked = current !== tab.name ? current : null;
    if (asked) renames.push({ id, name: asked });
    return { done: true, owner: agent.address, name: tab.name, title: raw, ...(asked && { asked }) };
  }
  // A tab already showing what its agent calls its work follows it from here,
  // whoever named it: following changes nothing the person sees until the
  // agent's name changes. That also picks up tabs older builds recorded {done: true}.
  const adopt = () => (current && current === tab.name ? { done: true, owner: agent.address, name: tab.name, title: raw } : { done: true });
  if (!prev?.done) {
    // The look after a rename was asked for: ours when the tab shows what the
    // owner's task gives now.
    const task = prev?.owner && agent?.address === prev.owner ? taskOf(agent, terminal, true) : null;
    if (task?.name !== tab.name) return adopt();
    return { done: true, owner: agent.address, name: tab.name, ...(raw && { title: raw }) };
  }
  // Pinned (someone else's name), or from a build that kept no name.
  if (typeof prev.name !== "string") return adopt();
  const shown = tab.name === prev.asked ? prev.asked : tab.name === prev.name ? prev.name : null;
  // Renamed by anyone else: pinned from now on.
  if (shown === null) return adopt();
  const title = agent?.address === prev.owner ? raw : null;
  let want = typeof prev.asked === "string" && shown !== prev.asked ? prev.asked : null;
  let seen = prev.title;
  if (title && title !== prev.title) {
    // A first summary after a topic named the tab is only recorded: the topic
    // stays until the title changes from one summary to another. A label is the
    // agent's own choice, so even its first value renames.
    if (prev.title || labelled(terminal)) want = taskName(title) ?? want;
    seen = title;
  }
  if (want === shown) want = null;
  // Recorded as shown only once the tab shows it: run() doesn't report a failed rename.
  if (want) renames.push({ id, name: want });
  return { done: true, owner: prev.owner, name: shown, ...(seen && { title: seen }), ...(want && { asked: want }) };
}

// Whether a tab this mod named (its record holds the name it showed) now shows
// another name that this mod didn't ask for: the person's own.
const renamedBack = (prev, tab) => prev?.done === true && typeof prev.name === "string" && tab.name !== prev.name && tab.name !== prev.asked;

// The tabs kept named like their program (renamedBack), still showing that name.
function keptTabs(records, tabs) {
  return Object.entries(records).filter(([id, r]) => typeof r?.kept === "string" && tabs.get(id)?.name === r.kept).map(([id]) => id).sort();
}

// Names tabs from the first task of the first agent in each. `all`: terminals();
// `list`: agents(); `tabs`: id -> TabInfo; `where`: terminal address -> tab id,
// in pane order; `hosts`: machines(); `settled`: long enough running that a
// machine missing from `hosts` has been removed; `last`: tab id -> a named
// tab's record (namedRecord) or {owner, worked?, held?}.
function taskPlan(all, list, tabs, where, hosts, settled, last) {
  const ready = new Set(hosts.filter((h) => h.layout === "ready").map((h) => h.name ?? ""));
  const known = new Set(hosts.map((h) => h.name ?? ""));
  const terminal = new Map(all.map((t) => [t.address, t]));
  const listed = new Set(all.map((t) => machineOf(t.address)));
  const place = new Map([...where.keys()].map((address, i) => [address, i]));
  const inTab = new Map();
  for (const a of [...list].sort((x, y) => (place.get(x.address) ?? Infinity) - (place.get(y.address) ?? Infinity))) {
    if (!terminal.has(a.address)) continue;
    if (!inTab.has(a.tab)) inTab.set(a.tab, []);
    inTab.get(a.tab).push(a);
  }
  const named = new Set(all.filter((t) => t.state === "live" && typeof t.name === "string" && t.name.trim()).map((t) => where.get(t.address)));
  const renames = [];
  const state = {};
  // A closed tab's record goes once its machine shows its other tabs, or is gone.
  const showing = new Set([...tabs.keys()].map(machineOf));
  for (const [id, record] of Object.entries(last)) {
    const machine = machineOf(id);
    const closed = (ready.has(machine) && showing.has(machine)) || (settled && machine !== "" && !known.has(machine));
    if (tabs.has(id) || !closed) state[id] = record;
  }
  for (const [id, tab] of tabs) {
    const prev = last[id];
    // agents() keeps old entries for a machine whose terminals aren't listed:
    // decide nothing there. A named terminal's tab is plan()'s to name.
    const machine = machineOf(id);
    const decidable = ready.has(machine) && listed.has(machine) && !named.has(id);
    const here = inTab.get(id) ?? [];
    const agent = here.find((a) => a.address === prev?.owner) ?? here[0];
    // A tab called by its agent's program name ("Claude Code", as the + agent
    // menu named tabs before upstream's #1447) says nothing: a task names it.
    // A kept name stays while the tab shows it, also while no agent is in the tab.
    if (tab.named && typeof prev?.kept === "string" && prev.kept === tab.name) {
      state[id] = prev;
      continue;
    }
    const programNamed = tab.named && agent !== undefined && typeof agent.program?.name === "string" && tab.name.toLowerCase() === agent.program.name.toLowerCase();
    // A tab called by the address of a terminal in it says nothing either: the app
    // names a tab that way when it shows a terminal that has no name and no known agent
    // yet (keep_terminal's last fallback). Kept, like the program's name, when someone
    // renamed a tab this mod had named to it.
    // A remote tab may carry the machine-local form ("t3" for "m5/t3"): another app
    // instance on that machine names it so.
    const addressNamed = tab.named && (where.get(tab.name) === id || (machine !== "" && !tab.name.includes("/") && where.get(`${machine}/${tab.name}`) === id));
    // Unless someone named it so on purpose: this mod had named the tab, and now it
    // shows the program's name, which this mod never asks for. Kept from then on, and
    // the sidebar reads it as a name (shared "name-sync.kept", CAM-2593).
    if ((programNamed || addressNamed) && decidable && renamedBack(prev, tab)) {
      state[id] = { done: true, kept: tab.name };
      continue;
    }
    const placeholder = programNamed || addressNamed;
    if (tab.named && !placeholder) {
      state[id] = decidable ? namedRecord(id, tab, prev, agent, agent && terminal.get(agent.address), renames) : prev?.done ? prev : { done: true };
      continue;
    }
    if ((prev?.done && !placeholder) || !decidable) continue;
    if (!agent) {
      delete state[id];
      continue;
    }
    // A new owner starts over.
    const record = !prev?.done && agent.address === prev?.owner ? prev : {};
    // Latched: a finish the person watched goes straight back to idle.
    const worked = record.worked || (agent.app === "claude-code" && agent.status !== "idle");
    const task = taskOf(agent, terminal.get(agent.address), worked);
    state[id] = { owner: agent.address, ...(worked && { worked }), ...(task && !task.now && { held: true }) };
    // Recorded done only once the tab shows a name: run() doesn't report a
    // failed rename, so the next look asks again. A task named like the placeholder
    // (a topic "t1" in a tab called "t1") already shows: asking for it would never
    // end, since the tab still reads as a placeholder after each rename.
    if (task && (task.now || record.held) && task.name !== tab.name) renames.push({ id, name: task.name });
  }
  return { renames, state };
}

// Which of `renames` to ask for at look `look`. `tries`: "id\nname" -> {tries,
// next} from earlier looks; a request no longer made (it showed, or the name
// changed) is forgotten, except one given up on: that stays until its tab is
// asked for another name or shows the name asked (so asking for it again later
// sends it again), or its tab has been missing for GONE looks in a row. A tab
// missing for a look or two (hidden, its pane swapped, its machine's tabs not
// listed for a moment) doesn't start the tries and the warning over.
// `present`: tab id -> the name it shows now (null: keep every give-up).
// `gaveUp`: the renames given up on at this look, to report.
function due(renames, tries, look, present = null) {
  const now = [], gaveUp = [], kept = new Map();
  const asked = new Set(renames.map((r) => r.id));
  for (const [k, prev] of tries) {
    const cut = k.indexOf("\n");
    const id = k.slice(0, cut), name = k.slice(cut + 1);
    if (!prev.gaveUp || asked.has(id)) continue;
    if (!present) {
      kept.set(k, prev);
    } else if (present.has(id)) {
      if (present.get(id) !== name) kept.set(k, { ...prev, missing: 0 });
    } else if ((prev.missing ?? 0) + 1 < GONE) {
      kept.set(k, { ...prev, missing: (prev.missing ?? 0) + 1 });
    }
  }
  for (const r of renames) {
    const k = `${r.id}\n${r.name}`;
    if (kept.has(k)) continue;
    const prev = tries.get(k);
    if (prev && (look < prev.next || prev.gaveUp)) {
      kept.set(k, prev.gaveUp ? { ...prev, missing: 0 } : prev);
      continue;
    }
    // Still not shown a wait after the last try: given up, and said so once.
    if (prev && prev.tries >= TRIES) {
      gaveUp.push(r);
      kept.set(k, { ...prev, gaveUp: true });
      continue;
    }
    const n = (prev?.tries ?? 0) + 1;
    now.push(r);
    kept.set(k, { tries: n, next: look + 2 ** (n - 1) });
  }
  return { now, gaveUp, tries: kept };
}

// The records after the person asks the tab `tab` to follow its agent's name
// again: a pinned tab, or one already following. Unknown tab: unchanged.
function follow(records, tab, tabs) {
  if (typeof tab !== "string" || !tabs.has(tab)) return records;
  // A tab nobody named: forget its record, so its agent's task names it.
  if (!tabs.get(tab).named) {
    const { [tab]: _, ...rest } = records;
    return rest;
  }
  return { ...records, [tab]: { done: true, follow: true, name: tabs.get(tab).name } };
}

export default class NameSync extends View {
  init(_props, cx) {
    if (checking()) return;
    try { this.last = JSON.parse(localStorage.getItem("names") ?? "{}"); } catch { this.last = {}; }
    if (!this.last || typeof this.last !== "object" || Array.isArray(this.last)) this.last = {};
    // {name, tab, asked?} entries; the first build kept bare names, which match any tab once.
    this.last = Object.fromEntries(Object.entries(this.last)
      .map(([k, v]) => [k, typeof v === "string" ? { name: v, tab: null } : v])
      .filter(([, v]) => (typeof v?.name === "string" || typeof v?.asked === "string") && (typeof v?.tab === "string" || v?.tab === null)));
    this.tasks = {};
    try {
      const stored = JSON.parse(localStorage.getItem("tasks") ?? "{}");
      this.tasks = Object.fromEntries(Object.entries(stored ?? {}).filter(([, v]) => v?.done === true || typeof v?.owner === "string"));
    } catch {}
    this.lastJson = JSON.stringify(this.last);
    this.tasksJson = JSON.stringify(this.tasks);
    this.keptJson = null;
    this.looks = 0;
    this.tries = new Map();
    cx.timer.every(EVERY, () => this.tick());
    this.tick();
    cx.spawn(async () => {
      for (;;) {
        const command = await nextCommand();
        // One bad command must not end the loop: later ones would go nowhere.
        try {
          if (String(command).split(":")[0] !== "follow") {
            notify({ title: "name-sync", body: `Unknown command ${JSON.stringify(command)}: use follow.`, level: "error" });
            continue;
          }
          const tabs = new Map(spaces().flatMap((s) => s.tabs ?? []).map((c) => [c.id, c]));
          const tab = focused()?.tab;
          if (!tab || !tabs.has(tab)) {
            notify({ title: "name-sync", body: "No tab is focused to follow its agent's name.", level: "warning" });
            continue;
          }
          this.tasks = follow(this.tasks, tab, tabs);
          this.tasksJson = null;
          // A rename given up on earlier is asked for again: the person asked for it.
          this.tries = new Map([...this.tries].filter(([k]) => !k.startsWith(`${tab}\n`)));
          this.tick();
          // Still waiting after a look: say why, so alt-F2 never does nothing silently.
          if (this.tasks[tab]?.follow) notify({ title: "name-sync", body: "This tab will follow its agent's name once the agent publishes one (Claude Code's title, or an agent-title label). A tab holding a named terminal follows that terminal's name instead.", level: "info" });
        } catch (e) {
          notify({ title: "name-sync", body: `Following the tab's agent failed: ${e?.message ?? e}`, level: "error" });
        }
      }
    });
  }

  tick() {
    const tabs = new Map(spaces().flatMap((s) => s.tabs ?? []).map((c) => [c.id, c]));
    const all = terminals(), where = tabsByTerminal(panes());
    const { renames, seen } = plan(all, tabs, this.last, where);
    const tasks = taskPlan(all, agents(), tabs, where, machines(), ++this.looks > SETTLED, this.tasks);
    const asked = due([...renames, ...tasks.renames], this.tries, this.looks, new Map([...tabs].map(([id, tab]) => [id, tab.name])));
    this.tries = asked.tries;
    for (const r of asked.now) run("tab.rename", r);
    for (const r of asked.gaveUp) {
      notify({ title: "name-sync", body: `The tab ${JSON.stringify(r.id)} didn't take the name ${JSON.stringify(r.name)}; not asking again until the name changes.`, level: "warning" });
    }
    const seenJson = JSON.stringify(seen);
    if (seenJson !== this.lastJson) {
      this.last = seen;
      this.lastJson = seenJson;
      localStorage.setItem("names", seenJson);
    }
    // Display only: any mod can write a shared key, and a wrong list changes a sidebar label.
    const kept = keptTabs(tasks.state, tabs);
    const keptJson = JSON.stringify(kept);
    if (keptJson !== this.keptJson) {
      this.keptJson = keptJson;
      if (keptJson !== JSON.stringify(shared("name-sync.kept") ?? [])) setShared("name-sync.kept", kept);
    }
    const tasksJson = JSON.stringify(tasks.state);
    if (tasksJson === this.tasksJson) return;
    this.tasks = tasks.state;
    this.tasksJson = tasksJson;
    localStorage.setItem("tasks", tasksJson);
  }

  render() {
    return div();
  }
}
