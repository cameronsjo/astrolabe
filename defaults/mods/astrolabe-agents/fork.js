// FORK(agents): the fork's additions to upstream's agents list (the TUI fork's
// sidebar tokens, cameronsjo/herdr-app#8). main.js reaches each one from a line
// marked FORK(agents); everything else stays upstream's.
//
// - Task line: `hc label <terminal> task="fix the login test"` puts a dim line
//   under the agent's row; `hc label <terminal> task=` clears it.
// - Name: a terminal started with a name (`hc run --name fix-login`, or
//   `hc name`) shows that name as the row's detail.
// - "Needs you" (sort menu): only agents that need you, most urgent first.
// - "Grouped by project" (sort menu): agents under one header per `project`
//   label (`hc label <terminal> project=herdr`), else per space.
//
// - One space: when every listed agent is in the same space, a row leaves the
//   space's name out (it says nothing) and shows its detail instead.
// - Pairs: in the priority sorts, agents sharing a tab (a Claude session and the
//   peer it is working with) sort as one group, in their most urgent member's
//   section, under a dim header naming the tab (or the Claude member's title);
//   each member reads its harness. A pinned agent stays alone under Pinned.
// - Cache: a finished row's time column is the time left on its prompt cache:
//   exact from the `cache_until` label a status line publishes, else estimated
//   (`agents.cacheTtlMin`, Claude's default 60); nothing once it ran out.
//
// The sheet layout's sidebar (`sheet-side/agents.js`) is a second agents list;
// it reaches the same one-space, pair and cache code from its own marked lines.
//
// Location needs nothing here: upstream already names a row's space wherever no
// space header is above it.

import { div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { agents, layout, props, run, shared } from "herdr";
import { approvalCard, questionCard } from "herdr-native";

export const FORK_SORTS = [
  { id: "needs", label: "Needs you", icon: "search" },
  { id: "project", label: "Grouped by project", icon: "folder" },
];

// FORK(astrolabe): this list as Astrolabe's needs-you pane (CAM-2029). `astrolabe-needs-you.open` splits
// a copy with props {view: "needs-you"}: it shows only the "Needs you" sort, never turns into the
// rail, leaves the sidebar's header, sort button, agent order and pin migration to the sidebar's
// copy, and draws the relay's approvals above the agents as native `approvalCard(id)`s (Review and
// Deny; Approve exists only in the review window the app draws). The background needs-you copy
// publishes them in shared "astrolabe.state".
export const needsPane = () => props()?.view === "needs-you";

// FORK(astrolabe): the same view as a panel in the main layout's panel-body stack, beside Files and
// Changes (props {view: "needs-you", bare: true}; the tab bar's Needs you button opens it). It
// takes the panel's background and draws the header Files and Changes draw with `bare`.
export const needsPanel = () => needsPane() && props()?.bare === true;

// What the background needs-you copy counted (approvals, forms and blocked agents, deduplicated).
export function pendingCount() {
  const n = shared("astrolabe.state")?.pendingCount;
  return Number.isFinite(n) && n > 0 ? Math.floor(n) : 0;
}

// The panel's header: 32 pt, a medium "Needs you", the count on the right.
export function panelHeader(t) {
  const n = pendingCount();
  return h_flex().id("ny-panel-header").h(32).flex_none().px(14).gap(8).items_center().text_size(12.5)
    .child(div().font_medium().text_color(t.foreground).child("Needs you"))
    .child(div().flex_1())
    .when(n > 0, (el) => el.child(div().flex_none().px(6).h(18).rounded(5).bg(t.blocked + "26").text_size(10.5).font_semibold().text_color(t.blocked).flex().items_center().child(n > 99 ? "99+" : String(n))));
}

// The pane's Approvals group (header(g) draws it like any section), agents' questions among them, or
// null when none wait.
export function approvalGroup() {
  const state = shared("astrolabe.state");
  const listed = (items) => (Array.isArray(items) ? items : []).filter((i) => i && typeof i.id === "string");
  const questions = listed(state?.forms).filter((f) => f.inputKind === "question");
  const members = [
    ...listed(state?.needsYou).map((i) => ({ address: `approval:${i.id}`, id: i.id, status: "blocked" })),
    ...questions.map((f) => ({ address: `question:${f.id}`, id: f.id, status: "blocked", asks: String(f.title ?? "").replace(REVIEW_HIDDEN, " ").trim() || "A question for you" })),
  ];
  return members.length ? { id: "sec-approvals", label: questions.length ? "Approvals and questions" : "Approvals", status: "blocked", members } : null;
}

// One approval's or question's row: the app's own card, named by id and nothing else.
export const approvalRow = (m) => div().id(`ny-${m.id}`).w_full().min_w(0).flex_none().py(2)
  .when(Boolean(m.asks), (el) => el.child(div().pb(6).font_medium().child(m.asks)))
  .child(m.asks ? questionCard(m.id) : approvalCard(m.id));

// FORK(review-items): review items waiting on the person (docs/fork/review-items.md), as a group
// above the agents in the needs-you pane and panel, on a layout without the Asks panel (which
// lists them there). Rows come from shared "astrolabe.reviews", which any mod can write, so each is
// checked again: the rules of astrolabe-needs-you's paneReviews, which counts them (a test keeps
// the two in step). This pane opens an item's file; it writes no answer.
const REVIEW_KINDS = { plan: "Plan", slate: "Questions", findings: "Findings", risk: "Risk", handoff: "Handoff" };
const REVIEW_ID = /^[a-z0-9-]{1,64}$/;
const REVIEW_TERMINAL = /^[A-Za-z0-9_][A-Za-z0-9_.:-]{0,127}$/;
const REVIEW_HIDDEN = /[\p{Cc}\p{Cf}\p{Cs}\u00ad\u034f\u115f\u1160\u17b4\u17b5\u180b-\u180f\u2028\u2029\u2800\u3164\uffa0\u{e0000}-\u{e007f}\u{e0100}-\u{e01ef}]/gu;
const reviewPath = (p) => typeof p === "string" && p.startsWith("/") && !/^\/[\\/]/.test(p) && p.length <= 4096 && !p.split(/[\\/]/).includes("..");
export function openReviews(value) {
  const out = [];
  const seen = new Set();
  for (const o of Array.isArray(value?.rows) ? value.rows : []) {
    if (out.length >= 64) break;
    if (!o || o.state !== "open" || o.clearing || !reviewPath(o.dir) || !REVIEW_ID.test(String(o.id ?? "")) || !Object.hasOwn(REVIEW_KINDS, o.kind)) continue;
    const key = `review:${o.id}@${o.dir}`;
    if (seen.has(key)) continue;
    seen.add(key);
    const title = typeof o.title === "string" ? Array.from(o.title.replace(REVIEW_HIDDEN, " ").replace(/\s+/g, " ").trim()).slice(0, 120).join("") : "";
    out.push({
      address: key, key, dir: o.dir, id: o.id, kind: o.kind, title: title || o.id, status: "blocked",
      file: reviewPath(o.file) ? o.file : null,
      terminal: REVIEW_TERMINAL.test(String(o.terminal ?? "")) ? o.terminal : null,
      blocking: o.urgency === "blocking",
      waiting: o.waiting !== false,
      raisedMs: Number.isFinite(o.raisedMs) && o.raisedMs > 0 ? o.raisedMs : null,
    });
  }
  return out;
}

// The Asks panel is on this layout (astrolabe): it lists the items, so this pane doesn't.
function asksOnLayout(node) {
  if (!node || typeof node !== "object") return false;
  if (node.id === "asks" && node.content?.mod === "astrolabe-asks") return true;
  return (Array.isArray(node.children) ? node.children : []).some(asksOnLayout);
}

// The pane's Review items group (header(g) draws it like any section), or null when none wait.
export function reviewGroup() {
  if (asksOnLayout(layout())) return null;
  const members = openReviews(shared("astrolabe.reviews"));
  return members.length ? { id: "sec-reviews", label: "Review items", status: "blocked", members } : null;
}

const waited = (ms) => {
  const m = Math.max(0, Math.floor((Number(ms) || 0) / 60000));
  if (m < 1) return "just now";
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  return h < 24 ? `${h}h` : `${Math.floor(h / 24)}d`;
};

// Opens an item's file in the Doc pane beside its session's pane, drawn untrusted (images, raw
// HTML and diagrams off), naming the item by review_dir and review_id.
export function openReview(m) {
  const a = m.terminal ? agents().find((x) => x.address === m.terminal) : null;
  const beside = { direction: "right", ...(a?.pane ? { pane: a.pane } : {}) };
  // A slate opens in the Decisions pane, which answers it; every other kind in the Doc pane.
  if (m.kind === "slate") return run("pane.split", { ...beside, mod: "decisions", props: { review_dir: m.dir, review_id: m.id, review_waiting: m.waiting !== false } });
  run("pane.split", { ...beside, mod: "astrolabe-doc", props: { file: m.file, untrusted: true, review_dir: m.dir, review_id: m.id, ...(a ? { agent: m.terminal } : {}) } });
}

// One item's card: kind, title, how long it waited, then Review and Jump to terminal.
export function reviewRow(m, t, now = Date.now()) {
  const detail = [m.blocking ? "the session waits for this" : "", m.raisedMs ? waited(now - m.raisedMs) : ""].filter(Boolean).join(" · ");
  const button = (id, label, primary, click) => h_flex().id(id).flex_none().h(24).px(8).rounded(6).items_center().text_size(11).font_medium().cursor_pointer()
    .when(primary, (el) => el.bg(t.accent).text_color(t.accent_foreground ?? t.background))
    .when(!primary, (el) => el.bg(t.raised ?? t.surface).border_1().border_color(t.border).text_color(t.foreground))
    .on_click(click).child(label);
  return div().id(`ny-${m.key}`).w_full().min_w(0).flex_none().py(2).child(
    v_flex().w_full().min_w(0).overflow_hidden().px(12).py(8).gap(6).rounded(8).bg(t.surface).border_1().border_color(m.blocking ? t.accent + "40" : t.border)
      .child(h_flex().w_full().min_w(0).gap(8).items_center()
        .child(div().flex_none().px(6).h(18).rounded(5).bg(t.blocked + "26").text_size(10.5).font_semibold().text_color(t.blocked).flex().items_center().child(REVIEW_KINDS[m.kind]))
        .child(div().flex_1().min_w(0).truncate().text_size(12).font_medium().text_color(t.foreground).tooltip(m.title).child(m.title)))
      .when(Boolean(detail), (el) => el.child(div().w_full().min_w(0).truncate().text_size(11).text_color(t.dim).child(detail)))
      .child(h_flex().w_full().min_w(0).gap(8).items_center()
        .when(Boolean(m.file), (el) => el.child(button(`ny-review-${m.key}`, m.kind === "plan" ? "Review plan" : "Review", true, () => openReview(m))))
        .when(Boolean(m.terminal), (el) => el.child(button(`ny-review-jump-${m.key}`, "Jump to terminal", false, () => run("pane.focus", { terminal: m.terminal }))))));
}

// The sort menu's height for upstream's sorts plus these (31 per entry).
export const menuHeight = (upstream) => upstream + 31 * FORK_SORTS.length;

// The needs-you list also sorts by priority, under upstream's section headers.
export const prioritySort = (id) => id === "needs";

// terminals() by address, built once per snapshot: every row asks.
const maps = new WeakMap();
function byAddress(all) {
  let m = maps.get(all);
  if (!m) maps.set(all, (m = new Map(all.map((t) => [t.address, t]))));
  return m;
}
// Any process can set a label or a name, so a value is drawn on one line with
// control, bidi and invisible characters dropped, and cut to `max` characters.
// ZWJ and ZWNJ stay: they join emoji (👨‍👩‍👧) and spell words (Persian); so do
// variation selectors (❤️). Tag characters go: they hide text, at the cost of
// subdivision flags. outside-agents drops the same set.
const DROP = /[\u0000-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u180e\u200b\u200e\u200f\u2028-\u202e\u2060-\u2064\u2066-\u206f\u3164\ufeff\uffa0\ufff9-\ufffb\u{e0000}-\u{e007f}]+/gu;
// Code points that belong to the one before them: a cut never ends just before one.
const JOINED = /^[\p{M}\u200d\ufe0e\ufe0f\u{1f3fb}-\u{1f3ff}\u{e0020}-\u{e007f}]$/u;
const segmenter = typeof Intl !== "undefined" && typeof Intl.Segmenter === "function" ? new Intl.Segmenter() : null;
const text = (v, max = 80) => {
  if (typeof v !== "string") return null;
  // Only look at what can show: a huge label would cost every redraw.
  const room = max * 8 + 16;
  const long = v.length > room;
  const s = (long ? v.slice(0, room) : v).replace(DROP, " ").trim();
  if (!s) return null;
  // Cut by whole characters (grapheme clusters where Intl has them), so a flag,
  // an accent or a skin tone at the cut stays whole.
  const parts = segmenter ? Array.from(segmenter.segment(s), (g) => g.segment) : clusters(s);
  if (parts.length <= max && !long) return s;
  return `${parts.slice(0, max - 1).join("").trimEnd()}\u2026`;
};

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

// A label's value on the terminal, cleaned, or null.
const label = (terminal, key, max) => text(terminal?.labels?.[key], max);

// The terminal's own name, or null.
export function nameOf(all, address) {
  return text(byAddress(all).get(address)?.name);
}

export function taskOf(all, address) {
  return label(byAddress(all).get(address), "task", 200);
}

// What a project group is called and keyed by: the `project` label, else the space.
// The key is the whole cleaned label, so two long labels that share their
// first 80 characters stay two groups; only the shown name is cut.
function project(a, terminal) {
  const p = label(terminal, "project");
  return p ? { key: `p:${label(terminal, "project", 1024)}`, label: p } : { key: `s:${a.space}`, label: a.space_name || "" };
}

// A row names its space when its header is a project, which can span spaces.
export function namesSpace(id, all, address) {
  return id === "project" && label(byAddress(all).get(address), "project") !== null;
}

// The list in this sort's order: needs-you keeps only the agents that need you
// (`urgency(a)` is 4 when it or one of its sub-agents is blocked); grouped by
// project gathers each project behind its first agent, keeping their order.
export function order(id, list, all, urgency) {
  if (id === "needs") return list.filter((a) => urgency(a) === 4);
  if (id !== "project") return list;
  const terminals = byAddress(all);
  const keys = [];
  const members = new Map();
  for (const a of list) {
    const { key } = project(a, terminals.get(a.address));
    if (!members.has(key)) { keys.push(key); members.set(key, []); }
    members.get(key).push(a);
  }
  return keys.flatMap((k) => members.get(k));
}

// Grouped by project: one header per project over `rest` (already in order()).
// Other sorts keep `groups` as upstream built them.
export function groups(id, built, pinnedGroups, rest, all) {
  if (id !== "project") return built;
  const terminals = byAddress(all);
  const out = [...pinnedGroups];
  for (const a of rest) {
    const { key, label: name } = project(a, terminals.get(a.address));
    const gid = `proj-${key}`;
    if (out.at(-1)?.id === gid) out.at(-1).members.push(a);
    else out.push({ id: gid, label: name, status: null, members: [a] });
  }
  return out;
}

// The row with its task line under it, or the row alone. The two hover and
// click as one: a click on the task line focuses the agent too. The line starts
// under the name: past the row's icon when it has one (16 px + a 9 px gap).
export function withTask(row, a, all, t, collapsed) {
  const task = collapsed ? null : taskOf(all, a.address);
  if (!task) return row;
  // The row paints and clicks for itself; the task line does the same for its
  // own strip, so nothing is painted (or focused) twice.
  return div()
    .id(`with-task-${a.address}`)
    .flex_none()
    .child(row)
    .child(div().id(`task-${a.address}`).rounded(8).when(a.focused, (el) => el.bg(t.selected)).hover((s) => s.bg(t.hover)).cursor_pointer()
      .on_click(() => run("pane.focus", { pane: a.pane }))
      .pl(a.program?.icon ? 33 : 8).pr(8).pb(4).mt(-4).text_size(11.5).truncate().text_color(t.dim).child(task));
}

// The row's detail: a tab the person named, when the agent is alone in it;
// else the terminal's own name; else upstream's detail.
export function detailOf(all, address, personNamedTab, upstream) {
  return (personNamedTab ? upstream : null) ?? nameOf(all, address) ?? upstream;
}

// True when every agent in `list` is in one space: a row naming it says nothing.
const soles = new WeakMap();
export function soleSpace(list) {
  if (!soles.has(list)) soles.set(list, list.length > 0 && list.every((a) => a.space === list[0].space));
  return soles.get(list);
}

// The priority sorts' pairs: agents that share a tab with another listed agent
// (a Claude session and the peer it is working with). `on`: the sort is a
// priority one; else nothing pairs. A pinned agent never pairs (it stays alone
// under Pinned); its partner still shows under the pair's header. Each pair
// sorts as one group: the most urgent member's rank (`rankOf`), then the newest
// member's `since`, then the newest member's `seq`, so a pair stays contiguous
// and lands whole in one section. A lone agent's values are its own, which
// keeps upstream's order for everything that is not a pair.
export function pairs(list, on, rankOf, since) {
  const byTab = new Map();
  for (const a of on ? list : []) {
    if (!byTab.has(a.tab)) byTab.set(a.tab, []);
    byTab.get(a.tab).push(a);
  }
  const group = new Map();
  for (const a of list) {
    const tabmates = byTab.get(a.tab);
    const mates = tabmates && tabmates.length > 1 && !a.pinned ? tabmates.filter((b) => !b.pinned) : null;
    const m = mates ?? [a];
    group.set(a.address, {
      mates,
      tabmates: tabmates ?? [a],
      rank: Math.max(...m.map((b) => rankOf(b) ?? 0)),
      since: Math.max(...m.map(since)),
      seq: Math.max(...m.map((b) => b.seq ?? 0)),
    });
  }
  const of = (a) => group.get(a.address);
  const sec = {
    paired: (a) => Boolean(of(a)?.mates),
    rank: (a) => of(a)?.rank ?? rankOf(a),
    since: (a) => of(a)?.since ?? since(a),
    seq: (a) => of(a)?.seq ?? a.seq ?? 0,
    tabmates: (a) => of(a)?.tabmates ?? [a],
  };
  // Upstream's priority order (rank, then newest stamp, then newest seq), keyed
  // on each agent's group first so a pair stays together.
  sec.compare = (x, y) => sec.rank(y) - sec.rank(x) || sec.since(y) - sec.since(x) || sec.seq(y) - sec.seq(x)
    || since(y) - since(x) || (y.seq ?? 0) - (x.seq ?? 0);
  return sec;
}

const isClaude = (a) => a.program?.key === "claude";

// sheet-side keys its sections by status name: a pair's section is its most
// urgent member's (ranks as both lists count them: blocked 4 … idle 1), a lone
// agent's its own `state`.
const STATUS_OF_RANK = { 4: "blocked", 3: "done", 2: "working", 1: "idle" };
export function sectionOf(sec, a, state) {
  return (sec.paired(a) && STATUS_OF_RANK[sec.rank(a)]) || state || "idle";
}

// A pair member's name: its harness (Claude Code, Antigravity) when no tabmate
// runs the same one, else null for upstream's name (its own title), so two
// Claude sessions in one tab stay tellable apart. The header says the goal.
export function pairName(a, sec) {
  if (!sec.paired(a) || !a.program?.name) return null;
  const same = sec.tabmates(a).filter((b) => b.program?.key === a.program.key).length;
  return same > 1 ? null : a.program.name;
}

// What a pair's header says: the tab's name when someone named it, else the
// Claude member's title (`label(a)`, upstream's cleaned title), after the space
// when the list spans spaces.
function pairTitle(a, sec, tabs, label, sole) {
  const tab = tabs.get(a.tab);
  const mates = sec.tabmates(a);
  const goal = tab?.named && tab.name ? tab.name : label(mates.find(isClaude) ?? mates[0]);
  return text(sole ? goal : `${a.space_name || ""} · ${goal}`) ?? "";
}

// A section's rows: `withKids(a, i)` for each member, with each pair's members
// behind a dim header and a rail. The header is a row, not a group: it neither
// folds nor counts. `list`: the whole list, for whether it spans spaces.
export function pairRows(members, withKids, t, sec, tabs, label, list) {
  const out = [];
  const sole = soleSpace(list);
  for (let i = 0; i < members.length; i++) {
    const a = members[i];
    if (!sec.paired(a)) {
      out.push(...withKids(a, i));
      continue;
    }
    const rows = [];
    let j = i;
    for (; j < members.length && members[j].tab === a.tab && sec.paired(members[j]); j++) rows.push(...withKids(members[j], j));
    i = j - 1;
    out.push(div()
      .id(`pair-${a.tab}`)
      .flex()
      .flex_col()
      .flex_none()
      .child(div().id(`pair-head-${a.tab}`).flex().items_center().px(8).pt(4).h(22).flex_none().text_size(11).text_color(t.dim)
        .child(div().truncate().child(pairTitle(a, sec, tabs, label, sole))))
      .child(div().flex().flex_col().flex_none().ml(12).border_l(1.5).border_color(t.input ?? t.border).children(rows)));
  }
  return out;
}

// Minutes left on a prompt cache that started `when` (ms), at `now`, with a
// `ttlMin`-minute lifetime; 0 once it has run out.
export function cacheLeft(when, now, ttlMin) {
  return Math.max(0, Math.ceil((when + ttlMin * 60000 - now) / 60000));
}

// Lifetimes (minutes) for the estimate, by program key, when a status line
// publishes no expiry. `agents.cacheTtlMin` is a number (Claude's, as before) or
// an object by key (`{"claude": 60, "antigravity": 30}`). Claude Code's default
// is 60 (its one-hour cache; the API's own default is 5); other harnesses have
// none until set, so their rows keep the plain age.
function ttlFor(key) {
  const set = shared("agents.cacheTtlMin");
  const raw = set !== null && typeof set === "object" ? set[key] : key === "claude" ? set : undefined;
  const n = Number(raw);
  if (Number.isFinite(n) && n > 0) return n;
  return key === "claude" ? 60 : null;
}

// The `cache_until` label (Unix seconds) a harness's status line publishes,
// as ms, or null. A past time, or 0, is a cold cache, however long ago: the
// status line says cold explicitly so the row never falls back to a guess.
// Any process can set a label, so only a whole number counts, and a future
// time at most a day ahead.
export function cacheUntil(terminal, now) {
  const v = label(terminal, "cache_until", 16);
  if (v === null || !/^\d{1,11}$/.test(v)) return null;
  const ms = Number(v) * 1000;
  return ms - now <= 86400000 ? ms : null;
}

// Whether a finished row's prompt cache ran out: exactly when timeColumn draws nothing for it.
export function cacheCold(a, when, now, all = []) {
  if (a.status !== "done" && a.status !== "idle") return false;
  const until = cacheUntil(byAddress(all).get(a.address), now);
  if (until !== null) return until <= now;
  const ttl = ttlFor(a.program?.key);
  return ttl !== null && Boolean(when) && !cacheLeft(when, now, ttl);
}

// The row's time column. A finished row (done or idle) shows the time left on
// its prompt cache instead of its age: "cached 42m", green while warm, in the text color
// under 10 minutes, and nothing once it ran out; a tooltip says where the
// number came from. The exact source is the `cache_until` label the
// harness's status line publishes (Claude Code hands its status line the
// expiry). Without one, a harness with a lifetime (`ttlFor`) gets an estimate
// from the row's last status change (`when`): the list redraws when an agent's
// status changes, so that is the turn's end while the app is open, but a turn
// that ended while it was closed reads warmer than it is. `all`: terminals().
export function timeColumn(a, when, now, t, duration, size = 11, all = []) {
  const cell = div().flex_none().text_size(size);
  const age = () => cell.text_color(t.dim).child(duration(now - when));
  if (a.status !== "done" && a.status !== "idle") return age();
  const until = cacheUntil(byAddress(all).get(a.address), now);
  const ttl = until === null ? ttlFor(a.program?.key) : null;
  if (until === null && ttl === null) return age();
  const left = until !== null ? Math.max(0, Math.ceil((until - now) / 60000)) : cacheLeft(when, now, ttl);
  const source = until !== null ? "from its status line" : `estimated: ${ttl}m from its last status change`;
  // Green while warm (cheap to resume), plain when it is about to go, nothing once cold.
  const tip = div().id(`cache-${a.address}`).flex_none().text_size(size);
  if (!left) return tip;
  return tip.text_color(left < 10 ? t.foreground : (t.done ?? t.dim))
    .tooltip(`Prompt cache warm: ${left}m left (${source})`).child(`cached ${left}m`);
}

// FORK(outside-agents): the agents outside Herdr's terminals this sort shows
// (`list`: shared "fork.outside-agents", from defaults/mods/outside-agents).
function outsiders(id, list) {
  const all = Array.isArray(list) ? list : [];
  return id === "needs" ? all.filter((a) => a.status === "blocked") : all;
}

// The empty list's message for this sort, or null for upstream's. `any`: an agent
// in a Herdr terminal reports; nothing to say when agents outside Herdr show.
export function empty(id, any, outside) {
  if (outsiders(id, outside).length) return "";
  return id === "needs" && (any || (Array.isArray(outside) && outside.length)) ? "No agents need you." : null;
}

// FORK(custom-look): a row's height, as `tall` in tokens.js, which this folder has no copy of.
const tall = (height) => Math.round(height * (Number(shared("look.rows")) || 1));

// FORK(outside-agents): an "Elsewhere" header and a row for each agent outside
// Herdr's terminals, after the rest; nothing on the narrow rail. `status(a)`
// draws upstream's status mark for the agent's status and reason. There is no pane to go to, so a row does nothing.
export function outside(t, id, collapsed, list, status) {
  const shown = collapsed ? [] : outsiders(id, list);
  if (!shown.length) return [];
  const header = div()
    .id("outside-agents")
    .flex()
    .px(8)
    .pt(8)
    .h(tall(30))
    .flex_none()
    .gap(6)
    .items_center()
    .text_size(11)
    .font_medium()
    .child(div().text_color(t.dim).child("Elsewhere"))
    .child(div().text_color(t.dim).child(String(shown.length)));
  const row = (a) => div()
    .id(`outside-row-${a.id}`)
    .flex_none()
    .child(div()
      .flex()
      .px(8)
      .h(tall(30))
      .rounded(8)
      .items_center()
      .gap(9)
      .child(div().flex().flex_1().min_w(0).gap(5).items_center()
        .child(div().min_w(0).max_w(a.title ? 120 : 200).truncate().text_color(a.status === "idle" ? t.muted : t.foreground).child(a.name))
        .when(Boolean(a.title), (el) => el.child(div().flex_1().min_w(0).truncate().text_color(t.dim).child(`\u00b7 ${a.title}`))))
      .child(status(a)))
    .when(Boolean(a.task), (el) => el.child(div().pl(8).pr(8).pb(4).mt(-4).text_size(11.5).truncate().text_color(t.dim).child(a.task)));
  return [header, ...shown.map(row)];
}
