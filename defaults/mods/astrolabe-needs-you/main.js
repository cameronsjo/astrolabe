// FORK(astrolabe): Exception-first unified Needs-You queue.
// Watches ~/.local/state/astrolabe/state.json via watchFolder and deduplicates relay
// approvals/egress/forms against herdr-app agents() (FORK(attention)) and Factory gates.
// Three kinds of copy (copyRole): the background copy (src/window/fork_mods.rs, on every layout)
// owns the macOS Dock setBadge count, shared "astrolabe.state" and a toast for each new relay approval,
// and takes astrolabe-needs-you.open, .refresh, .oldest-ask and .form; a layout block (a person's own
// layout may name one) and a pane (astrolabe-needs-you.open) only draw the queue, so no two copies badge.
// The astrolabe layout has no block since CAM-2541: its Asks row and panel (astrolabe-asks) draw the
// relay's approvals and forms from shared "astrolabe.state". A relay approval is drawn by the app's native
// approvalCard (src/fork/astrolabe_card.rs), given only the item's id: a read-only summary with Review
// and Deny. Approve exists only in the review window the app draws itself. No mod API approves or denies.

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { approvalCard } from "herdr-native";
import { agents, checking, exec, focused, home, layout, nextCommand, notify, panes, props, readTextFile, reviewItems, run, setBadge, setShared, shared, terminals, theme, watchFolder } from "herdr";
import { TEXT, RADIUS, lift, sink, dim, dimMore } from "./tokens.js";
// FORK(review-items): the review items sessions raised (reviews.js).
import { MAX_ROWS, REVIEW_LABELS, openCount, paneReviews, reviewDirs, scanAll, sortRows, waitedLabel } from "./reviews.js";

const KIND_LABELS = {
  tool: "Tool",
  pi_confirm: "Confirm",
  pi_select: "Select",
  terminal_approval: "Terminal",
  egress: "Network",
  url_open: "Link",
  factory: "Factory",
  form: "Form",
};

const REASON_LABELS = {
  permission: "Approval needed",
  question: "Waiting for answer",
  auth: "Sign in required",
  error: "Needs attention",
  waiting: "Waiting for input",
};

// True when a watchFolder batch touches state.json or reports the watched directory itself
// (overflow/rescan). Skips sibling writes like events.jsonl (written per streamed token).
function stateFileChanged(changed, stateDir, statePath) {
  if (!changed.length) return true;
  const plain = (p) => String(p ?? "").replace(/^\\\\\?\\/, "").replace(/[\\/]+/g, "/").replace(/(.)\/+$/, "$1");
  const dir = plain(stateDir);
  const file = plain(statePath);
  const name = file.slice(file.lastIndexOf("/") + 1);
  return changed.some((raw) => {
    if (typeof raw !== "string" || !raw) return true;
    const p = plain(raw);
    const base = p.slice(p.lastIndexOf("/") + 1);
    return p === dir || p === file || base === name;
  });
}

function find(node, id) {
  if (node?.id === id) return node;
  for (const child of node?.children ?? []) {
    const found = find(child, id);
    if (found) return found;
  }
  return null;
}

// The sidebar's rail goes by its width, matching agents and spaces.
const narrow = () => (find(layout(), "sidebar")?.size?.px ?? Infinity) < 160;

// Which copy this is, from its props: "background" (fork_mods.rs passes background: true),
// "pane" (opened by astrolabe-needs-you.open), else "block" (a layout names it).
function copyRole(props) {
  if (props?.background === true) return "background";
  if (props?.view === "pane") return "pane";
  return "block";
}

// astrolabe-needs-you.open: the agents list's own needs-you view (agents/fork.js needsPane) as a pane beside
// the focused one, named PANE_NAME; a second open focuses it.
const PANE_NAME = "Needs you";
function paneSplitArgs() {
  return { direction: "right", mod: "agents", props: { view: "needs-you" } };
}

// The needs-you pane in the visible tab, if one is open.
function openNeedsPane(all, tab) {
  return all.find((p) => p.mod === "agents" && p.name === PANE_NAME && p.tab === tab) ?? null;
}

// What a astrolabe-needs-you.<command> asks of the background copy ("open:<x>" is open), or null.
// "oldest-ask" (Linear CAM-2380) ignores any payload: it only ever picks by age.
function commandAction(command) {
  const name = String(command ?? "").split(":")[0];
  return name === "open" || name === "refresh" || name === "oldest-ask" || name === "form" ? name : null;
}

// The session a "form:<session>" command names, or null. Only a relay session id's characters.
// No leading "-", so astrolabe-ctl never reads one as an option.
const SESSION = /^[A-Za-z0-9_][A-Za-z0-9_-]{0,127}$/;
function commandSession(command) {
  const s = String(command ?? "");
  const at = s.indexOf(":");
  const id = at < 0 ? "" : s.slice(at + 1);
  return SESSION.test(id) ? id : null;
}

// astrolabe-needs-you.oldest-ask: the blocked agent waiting longest, or null. Oldest core `since`
// first; an agent with no time goes after every timed one; ties go to the lower `seq`. Agents
// outside Herdr's terminals have no pane and are not in agents(). A relay approval goes before
// any of these (jumpToOldest): an unanswered one times out as a no, and the relay gives no time
// it was asked.
function oldestAsk(list) {
  const blocked = (Array.isArray(list) ? list : []).filter((a) => a && a.status === "blocked" && (a.pane || a.address));
  const time = (a) => (Number.isFinite(a.since) ? a.since : Infinity);
  blocked.sort((x, y) => time(x) - time(y) || (x.seq ?? 0) - (y.seq ?? 0));
  return blocked[0] ?? null;
}

// The background copy reads state.json again every this many badge ticks, so a missed folder
// event can't keep a new approval from the badge, the toast and the Asks row (CAM-2541).
const REREAD_TICKS = 5;

// The background copy is never drawn, so live data doesn't wake it: it recounts on this tick
// for agents that turn blocked (it publishes only when the count or the file changed).
const BADGE_TICK_MS = 2000;
// FORK(review-items): review folders are read every this many badge ticks (4 s).
const REVIEW_TICKS = 2;
// A missing state folder (no relay yet) rejects the watch: try again, backing off to the second.
const WATCH_RETRY_MS = [5000, 60000];

// One line with no control, format (bidi, zero-width, tag) or filler characters: a title is
// the agent's text, and the toast and the cards must read as the native card does.
const UNSAFE = /[\p{Cc}\p{Cf}\p{Cs}\u00ad\u034f\u115f\u1160\u180e\u3164\uffa0\u2028\u2029\u{e0000}-\u{e007f}]/gu;
function cleanLine(text) {
  return String(text ?? "").replace(UNSAFE, " ").replace(/\s+/g, " ").trim();
}

function formatReason(reason, attention) {
  const att = cleanLine(attention);
  if (reason === "attention" && att) return att;
  const raw = cleanLine(reason);
  if (!raw) return "Waiting for input in terminal";
  return REASON_LABELS[raw.toLowerCase()] ?? raw;
}

// An approval's or form's id: the same rule Asks lists by (astrolabe-asks/rows.js `relayAsks`),
// so what is badged and toasted is what Asks draws.
function itemId(id) {
  return typeof id === "string" && id.length > 0 && id.length <= 256;
}

// FORK(astrolabe-sessions): the relay's sessions as a list for the sidebar's Chats section
// (astrolabe-agents tree.js `relayChats`): the live ones, published alone in shared "astrolabe.sessions" so
// the tree reads no approval state. Only the fields a row draws, each type-checked; text stays
// raw here and the tree cleans it. state.json `sessions` maps id -> entry (astrolabe AGENTS.md).
const RELAY_SESSION = /^[A-Za-z0-9_-]{1,64}$/;
const SESSION_LIST_MAX = 256;
function relaySessions(map) {
  if (!map || typeof map !== "object" || Array.isArray(map)) return [];
  const out = [];
  for (const [id, e] of Object.entries(map)) {
    if (out.length >= SESSION_LIST_MAX) break;
    // Only live ones: the registry keeps every exited session, which must not crowd out the cap.
    if (!RELAY_SESSION.test(id) || id === "unattributed" || !e || typeof e !== "object" || e.live !== true) continue;
    const str = (v) => (typeof v === "string" ? v : null);
    out.push({
      id,
      harness: str(e.harness),
      space: str(e.space),
      mode: str(e.mode),
      live: true,
      topic: str(e.topic),
      state: str(e.state),
      createdAtMs: Number.isFinite(e.createdAtMs) ? e.createdAtMs : 0,
    });
  }
  return out;
}

function parseStateSnapshot(raw) {
  if (!raw || typeof raw !== "string") return null;
  try {
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
    return {
      version: typeof parsed.version === "number" ? parsed.version : 1,
      relayPid: typeof parsed.relayPid === "number" ? parsed.relayPid : 0,
      port: typeof parsed.port === "number" ? parsed.port : 48110,
      pendingCount: typeof parsed.pendingCount === "number" ? parsed.pendingCount : 0,
      needsYou: Array.isArray(parsed.needsYou) ? parsed.needsYou : [],
      forms: Array.isArray(parsed.forms) ? parsed.forms : [],
      sessions: relaySessions(parsed.sessions),
    };
  } catch {
    return null;
  }
}

function dedupeNeedsYou(relayItems, forms, herdrAgents) {
  const out = [];
  const seenKeys = new Set();

  for (const item of relayItems ?? []) {
    if (!item || !itemId(item.id)) continue;
    // By id alone, as Asks lists them (rows.js `relayAsks`), so both count the same set (CAM-2797).
    const key = `relay::${item.id}`;
    if (seenKeys.has(key)) continue;
    seenKeys.add(key);
    out.push({
      source: "relay",
      id: item.id,
      sessionId: item.sessionId ?? "",
      spaceId: item.spaceId ?? "default",
      kind: item.kind ?? "tool",
      title: item.title ?? "Approval needed",
      detail: item.detail ?? "",
      options: Array.isArray(item.options) ? item.options : [],
      remainingAwakeMs: typeof item.remainingAwakeMs === "number" ? item.remainingAwakeMs : 0,
    });
  }

  for (const form of forms ?? []) {
    if (!form || !itemId(form.id)) continue;
    const key = `form::${form.id}`;
    if (seenKeys.has(key)) continue;
    seenKeys.add(key);
    out.push({
      source: "form",
      id: form.id,
      sessionId: form.sessionId ?? "",
      spaceId: form.spaceId ?? "default",
      kind: "form",
      title: form.title ?? "Input needed",
      detail: form.inputKind ?? "",
      options: [],
      remainingAwakeMs: 0,
    });
  }

  // Deduplicate blocked herdr-app terminal agents that already have a relay approval open.
  const relaySessions = new Set(out.map((item) => item.sessionId).filter(Boolean));
  for (const agent of herdrAgents ?? []) {
    if (!agent || agent.status !== "blocked") continue;
    const sessionKey = agent.sessionId ?? agent.address ?? agent.tab ?? "";
    if (sessionKey && relaySessions.has(sessionKey)) continue;
    out.push({
      source: "herdr-agent",
      id: `agent:${sessionKey || agent.title || "unknown"}`,
      sessionId: sessionKey,
      spaceId: agent.space ?? "default",
      kind: "terminal_approval",
      title: cleanLine(agent.title || agent.program?.name) || "Blocked agent",
      detail: formatReason(agent.reason, agent.attention),
      options: [],
      pane: agent.pane ?? null,
      address: agent.address ?? null,
      tab: agent.tab ?? null,
      remainingAwakeMs: 0,
      // FORK(astrolabe-inbox): what the Asks panel's row for it draws (waitingAgents).
      name: cleanLine(agent.pane_name || agent.tab_name || agent.title || agent.program?.name) || "agent",
      reason: typeof agent.reason === "string" ? agent.reason : "",
      attention: typeof agent.attention === "string" ? cleanLine(agent.attention).slice(0, 200) : "",
      since: Number.isFinite(agent.since) ? agent.since : null,
    });
  }

  return out;
}

// FORK(astrolabe-inbox): whether this layout draws the Asks list (its row or its dock): there
// the Asks panel is the one list (Linear CAM-2797).
function asksShown(tree) {
  const onLayout = (id) => find(tree, id)?.content?.mod === "astrolabe-asks";
  return onLayout("asks") || onLayout("asks-dock");
}

// FORK(astrolabe-inbox): the forgectl rows the Asks panel lists, as the Asks background copy
// counted them in shared "astrolabe.asks" `count`. Counted only where Asks is drawn; elsewhere
// the needs-you pane is the list, and it has no forgectl rows.
function asksCount(asks, tree) {
  if (!asksShown(tree)) return 0;
  const n = asks?.count;
  return Number.isInteger(n) && n > 0 ? n : 0;
}

// FORK(astrolabe-inbox): the waiting agents as published in "astrolabe.state" `waitingAgents`,
// so the Asks panel lists the same agents this copy counted: every one, by pane or, with no
// pane, by terminal address.
function waitingAgents(items) {
  return (items ?? []).filter((i) => i.source === "herdr-agent")
    .map((i) => ({ pane: i.pane, address: i.address, name: i.name, reason: i.reason, attention: i.attention, since: i.since, space: i.spaceId }));
}

function badgeTextForCount(count) {
  if (!Number.isFinite(count) || count <= 0) return null;
  return count > 99 ? "99+" : String(Math.floor(count));
}

// The relay's own page: http on 127.0.0.1 with a port and no user part, else null.
function loopbackUrl(text) {
  let u;
  try { u = new URL(text); } catch { return null; }
  return u.protocol === "http:" && u.hostname === "127.0.0.1" && u.port && !u.username && !u.password ? u.href : null;
}

function buildCtlArgs(action, id) {
  if (action === "pane-url") return ["pane-url", "session", id];
  return ["status"];
}

// A relay approval: the app's native summary card, named by id and nothing else. Its Review
// opens the app's own review window, where Approve is.
function renderRelayCard(item) {
  return div().id(`ny-${item.id}`).w_full().min_w(0).flex_none().child(approvalCard(item.id));
}

function buildFocusCommand(item) {
  if (item?.pane) return { command: "pane.focus", args: { pane: item.pane } };
  if (item?.address) return { command: "pane.focus", args: { terminal: item.address } };
  if (item?.tab) return { command: "tab.select", args: { id: item.tab } };
  return null;
}

function formatRemainingAwake(ms) {
  if (!Number.isFinite(ms) || ms <= 0) return "";
  const mins = Math.ceil(ms / 60000);
  if (mins < 60) return `${mins}m left`;
  return `${Math.floor(mins / 60)}h ${mins % 60}m left`;
}

export default class NeedsYou extends View {
  init(_props, cx) {
    this.role = copyRole(props());
    this.snapshot = null;
    const base = (typeof home === "function" ? home() : null) || "~";
    this.stateDir = `${base}/.local/state/astrolabe`;
    this.statePath = `${this.stateDir}/state.json`;
    this.watch = null;
    this.raw = undefined; // the state.json text last parsed; undefined before the first read
    this.reads = 0; // reload() calls started, so an older read never overwrites a newer one
    this.published = null; // what the background copy last published
    this.toasted = null; // relay approval ids already toasted; null before the first publish
    // FORK(review-items): the review items every `review_dir` label names (reviews.js).
    this.reviews = []; // the rows last published as shared "astrolabe.reviews"
    this.reviewsByDir = new Map(); // the last good read of each folder
    this.reviewsSeen = new Map(); // when each delivered item was first seen
    this.scanning = false;

    if (checking()) return;

    if (this.role === "background") {
      cx.spawn(async (cx) => {
        for (;;) {
          const command = await nextCommand();
          const action = commandAction(command);
          // FORK(astrolabe-inbox): on a layout with the Asks row, its panel is the one list (CAM-2797).
          if (action === "open") (asksShown(layout()) ? run("astrolabe-asks.show", {}) : this.openPane(cx));
          else if (action === "refresh") { await this.reload(); await this.scanReviews(); }
          else if (action === "oldest-ask") this.jumpToOldest(cx);
          else if (action === "form") await this.openForm(commandSession(command));
        }
      });
      cx.timer.every(BADGE_TICK_MS, () => {
        this.ticks = ((this.ticks ?? 0) + 1) % REREAD_TICKS;
        if (this.ticks === 0) void this.reload();
        this.reviewTicks = ((this.reviewTicks ?? 0) + 1) % REVIEW_TICKS;
        if (this.reviewTicks === 0) void this.scanReviews();
        this.publish();
      });
    }

    cx.spawn(async (cx) => {
      if (await this.reload()) cx.notify();
      let retry = WATCH_RETRY_MS[0];
      for (;;) {
        let changed;
        try {
          this.watch = watchFolder(this.stateDir);
          changed = await this.watch;
        } catch {
          await new Promise((done) => cx.timer.after(retry, done));
          retry = Math.min(retry * 2, WATCH_RETRY_MS[1]);
          if (await this.reload()) cx.notify();
          continue;
        }
        if (!Array.isArray(changed)) break;
        retry = WATCH_RETRY_MS[0];
        // The folder also holds the relay's event log, written per streamed token: skip disk reads
        // when the watch batch only touched sibling files (events.jsonl, sockets, etc.).
        if (!stateFileChanged(changed, this.stateDir, this.statePath)) continue;
        if (await this.reload()) cx.notify();
      }
    });
  }

  // FORK(review-items): reads every review folder once (one scan at a time) and publishes the rows
  // when they changed. A folder that can't be read keeps its last rows.
  async scanReviews() {
    // A refresh during a scan asks for one more scan after it, so an answer shows at once.
    if (this.scanning) { this.rescan = true; return; }
    this.scanning = true;
    this.rescan = false;
    try {
      const dirs = reviewDirs(typeof terminals === "function" ? terminals() : []);
      // No folder named and none listed: nothing to read or clear.
      if (dirs.length === 0 && !this.reviews?.length) return;
      this.reviewsByDir = await scanAll(dirs, reviewItems, this.reviewsByDir, Date.now(), this.reviewsSeen);
      const rows = sortRows([...this.reviewsByDir.values()].flat()).slice(0, MAX_ROWS);
      if (JSON.stringify(rows) !== JSON.stringify(this.reviews)) {
        this.reviews = rows;
        setShared("astrolabe.reviews", { rows });
        this.publish();
      }
    } catch {
      // A failed scan keeps the rows last published; the next tick tries again.
    } finally {
      this.scanning = false;
    }
    if (this.rescan) await this.scanReviews();
  }

  // Reads state.json; true when its text changed (and the snapshot with it).
  async reload() {
    const read = ++this.reads;
    let raw;
    let failed = false;
    try {
      raw = await readTextFile(this.statePath);
    } catch {
      // A read that failed is not "no relay": the last good read stays, marked unreadable.
      failed = true;
    }
    if (read !== this.reads) return false;
    if (failed) {
      if (this.failed) return false;
      this.failed = true;
      this.publish();
      return true;
    }
    const was = this.failed;
    this.failed = false;
    if (raw === this.raw && !was) return false;
    this.raw = raw;
    this.snapshot = parseStateSnapshot(raw);
    if (this.snapshot) this.good = this.snapshot;
    else if (raw === null) this.good = null; // no file: no relay, nothing waiting
    this.publish();
    return true;
  }

  // Only the background copy publishes and badges; the copies on screen only draw.
  //
  // It fails open: a state file that is there and won't parse (a half-written file, say), or a
  // read that failed, counts as one waiting item on the badge, keeps the last good read's items,
  // and is published as `unreadable` so the Asks row never says "all clear" over it. Nothing is
  // published before the first read: Asks says it is still reading.
  publish() {
    if (this.role !== "background") return;
    if (this.raw === undefined && !this.failed) return;
    const unreadable = this.unreadable();
    const snap = this.current();
    const items = dedupeNeedsYou(snap?.needsYou, snap?.forms, agents());
    // FORK(astrolabe-inbox): one count (CAM-2797): the relay's items, the waiting agents and,
    // on the astrolabe layout, the Asks panel's forgectl rows. Asks draws the same sum.
    const waiting = waitingAgents(items);
    // The asks count is the Asks copy's last poll; this tick republishes it within 2 s.
    // FORK(review-items): plus the review items waiting on the person: the Asks panel lists them,
    // or, on a layout without it, the needs-you pane.
    // Counted as the pane lists them: checked the same way.
    const reviewsHere = paneReviews({ rows: this.reviews }).length;
    const count = items.length + reviewsHere + (unreadable ? 1 : 0) + asksCount(typeof shared === "function" ? shared("astrolabe.asks") : null, typeof layout === "function" ? layout() : null);
    const waitKey = JSON.stringify(waiting);
    if (this.published && this.published.count === count && this.published.raw === this.raw && this.published.unreadable === unreadable && this.published.waitKey === waitKey) return;
    this.published = { count, raw: this.raw, unreadable, waitKey };
    const { sessions = [], ...rest } = snap ?? { version: 1, relayPid: 0, port: 48110 };
    const merged = { ...rest, pendingCount: count, unreadable, waitingAgents: waiting };
    setShared("astrolabe.state", merged);
    setShared("astrolabe.sessions", sessions); // FORK(astrolabe-sessions): the sidebar's Chats
    // The sole macOS Dock badge owner, on every layout.
    setBadge(badgeTextForCount(count));
    // A bad read neither toasts nor forgets what was toasted, so the next good one re-toasts nothing.
    if (!unreadable) this.toastNew(items);
  }

  // A toast for each relay approval not seen before, so one waiting while the sidebar is
  // hidden or another layout shows is still seen before it times out as a no. The first
  // read after start toasts what is already waiting, once.
  toastNew(items) {
    const ids = items.filter((i) => i.source === "relay").map((i) => i.id);
    const fresh = [...new Set(ids.filter((id) => !this.toasted?.has(id)))];
    this.toasted = new Set(ids);
    if (fresh.length === 0) return;
    const one = fresh.length === 1 ? items.find((i) => i.source === "relay" && i.id === fresh[0]) : null;
    const what = one ? Array.from(cleanLine(one.title)).slice(0, 80).join("") || "a tool call" : "";
    const body = one ? `Approval waiting: ${what}` : `${new Set(fresh).size} approvals waiting`;
    notify({ title: "Needs you", body, level: "warning" });
  }

  // What the block says with nothing to list. Only a state file that was read and parsed can
  // say "all clear" (CAM-2550).
  idleText() {
    if (this.unreadable()) return "Could not read the relay's state.";
    if (this.raw === undefined) return "Reading the relay's state…";
    if (this.raw === null) return "No relay state found.";
    return "All clear — no pending decisions.";
  }

  // The read to list from: the last good one while the file is unreadable.
  current() {
    return this.unreadable() ? this.good ?? null : this.snapshot;
  }

  unreadable() {
    return this.failed === true || (typeof this.raw === "string" && this.snapshot === null);
  }

  // Focuses the visible tab's needs-you pane, else splits one and names it once it lands.
  openPane(cx) {
    const all = panes();
    const open = openNeedsPane(all, focused()?.tab);
    if (open) return run("pane.focus", { pane: open.pane });
    const before = new Set(all.map((p) => p.pane));
    run("pane.split", paneSplitArgs());
    let tries = 0;
    // Each timer callback gets its own cx; retries use that one, never openPane's.
    const name = (cx) => {
      const made = panes().find((p) => p.mod === "agents" && !before.has(p.pane));
      if (made) return run("pane.rename", { pane: made.pane, name: PANE_NAME });
      if (++tries < 10) cx.timer.after(100, name);
    };
    cx.timer.after(0, name);
  }

  // astrolabe-needs-you.oldest-ask: a relay approval first, then the blocked agent waiting longest.
  // A relay approval opens where its card is: the Asks panel on a layout with the Asks row, else
  // the needs-you pane. A blocked agent only gets focus: on a terminal showing a permission
  // prompt, the person's next Enter answers that prompt.
  jumpToOldest(cx) {
    // Forms are listed in Asks too.
    const relay = dedupeNeedsYou(this.current()?.needsYou, this.current()?.forms, []).length > 0 || this.unreadable() || openCount(this.reviews) > 0; // FORK(review-items)
    if (relay) {
      if (asksShown(layout())) return run("astrolabe-asks.show", {});
      return this.openPane(cx);
    }
    const target = oldestAsk(agents());
    const cmd = target ? buildFocusCommand({ pane: target.pane, address: target.address }) : null;
    // FORK(astrolabe-inbox): no agent waits, but the count holds the Asks panel's rows: open it,
    // so the jump never says "Nothing needs you" under a nonzero badge.
    if (!cmd && asksCount(typeof shared === "function" ? shared("astrolabe.asks") : null, layout()) > 0) return run("astrolabe-asks.show", {});
    if (!cmd) return notify({ title: "Needs you", body: "Nothing needs you.", level: "info" });
    run(cmd.command, cmd.args);
  }

  // astrolabe-needs-you.form:<session> (the Asks panel's Open on a form): the relay's page for
  // that session, only when the state file this copy read lists a form for it.
  async openForm(sessionId) {
    const forms = this.current()?.forms ?? [];
    if (!sessionId || !forms.some((f) => f?.sessionId === sessionId)) {
      return notify({ title: "Needs you", body: "That form is no longer waiting.", level: "info" });
    }
    if (!(await this.openSessionPane(sessionId))) {
      notify({ title: "Needs you", body: "The relay's form page could not be opened: astrolabe-ctl did not answer.", level: "warning" });
    }
  }

  // Opens the relay's page for a session in a browser pane; false when it could not.
  async openSessionPane(sessionId) {
    if (!sessionId) return false;
    try {
      const res = await exec("astrolabe-ctl", buildCtlArgs("pane-url", sessionId));
      const url = loopbackUrl((res.stdout || "").trim());
      if (res.code !== 0 || !url) return false;
      run("browser.open", { url, profile: "agent" });
      return true;
    } catch {
      return false;
    }
  }

  renderCard(item, t) {
    if (item.source === "relay") return renderRelayCard(item);
    const badge = KIND_LABELS[item.kind] ?? "Action";
    const ttl = formatRemainingAwake(item.remainingAwakeMs);
    const title = cleanLine(item.title) || "Approval needed";
    const detail = cleanLine(item.detail);
    const focusCmd = item.source === "herdr-agent" ? buildFocusCommand(item) : null;

    return v_flex()
      .id(`ny-${item.id}`)
      .w_full()
      .min_w(0)
      .flex_none()
      .overflow_hidden()
      .px(12)
      .py(8)
      .gap(8)
      .rounded(RADIUS.card)
      .bg(t.surface)
      .border_1()
      .border_color(t.border)
      .child(
        h_flex()
          .w_full()
          .min_w(0)
          .gap(8)
          .items_center()
          .child(
            div()
              .flex_none()
              .px(8)
              .h(18)
              .rounded(RADIUS.control)
              .bg(t.blocked + "26")
              .text_size(TEXT.meta)
              .font_semibold()
              .text_color(t.blocked)
              .flex()
              .items_center()
              .child(badge),
          )
          .child(
            div()
              .flex_1()
              .min_w(0)
              .truncate()
              .text_size(TEXT.meta)
              .font_medium()
              .text_color(t.foreground)
              .tooltip(title)
              .child(title),
          )
          .when(Boolean(ttl), (el) =>
            el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(ttl)),
          ),
      )
      .when(Boolean(detail), (el) =>
        el.child(
          div()
            .w_full()
            .min_w(0)
            .truncate()
            .text_size(TEXT.meta)
            .text_color(t.dim)
            .tooltip(detail)
            .child(detail),
        ),
      )
      .when(item.source === "form", (el) =>
        el.child(
          h_flex()
            .w_full()
            .min_w(0)
            .items_center()
            .child(
              h_flex()
                .id(`ny-form-${item.id}`)
                .flex_none()
                .h(24)
                .px(8)
                .rounded(RADIUS.control)
                .items_center()
                .bg(t.accent)
                .text_size(TEXT.meta)
                .font_medium()
                .text_color(t.accent_foreground ?? t.background)
                .cursor_pointer()
                .hover(dim).active(dimMore)
                .on_click(() => void this.openSessionPane(item.sessionId))
                .child("Open form"),
            ),
        ),
      )
      .when(Boolean(focusCmd), (el) =>
        el.child(
          h_flex()
            .w_full()
            .min_w(0)
            .items_center()
            .child(
              h_flex()
                .id(`ny-jump-${item.id}`)
                .flex_none()
                .h(24)
                .px(8)
                .gap(4)
                .rounded(RADIUS.control)
                .items_center()
                .bg(t.raised)
                .border_1()
                .border_color(t.border)
                .text_size(TEXT.meta)
                .font_medium()
                .text_color(t.foreground)
                .cursor_pointer()
                .hover(lift(t)).active(sink)
                .on_click(() => run(focusCmd.command, focusCmd.args))
                .child(svg("mods/workspace-chrome/terminal.svg").size(12).flex_none().text_color(t.muted))
                .child("Jump to terminal"),
            ),
        ),
      );
  }

  // FORK(review-items): a review item on a layout without the Asks panel: kind, title, how long
  // it waited, and Review, which opens its file in the Doc pane beside the session's terminal.
  // Answers are written there or in the Asks panel; this pane writes none.
  renderReviewCard(r, t) {
    const title = cleanLine(r.title) || r.id;
    const detail = [r.blocking ? "the session waits for this" : "", r.raisedMs ? waitedLabel(Date.now() - r.raisedMs) : ""].filter(Boolean).join(" · ");
    const focusCmd = r.terminal ? buildFocusCommand({ address: r.terminal }) : null;
    const button = (id, label, primary, click) => h_flex().id(id).flex_none().h(24).px(8).gap(4).rounded(RADIUS.control).items_center()
      .text_size(TEXT.meta).font_medium().cursor_pointer()
      .when(primary, (el) => el.bg(t.accent).text_color(t.accent_foreground ?? t.background).hover(dim).active(dimMore))
      .when(!primary, (el) => el.bg(t.raised).border_1().border_color(t.border).text_color(t.foreground).hover(lift(t)).active(sink))
      .on_click(click).child(label);
    return v_flex().id(`ny-${r.key}`).w_full().min_w(0).flex_none().overflow_hidden().px(12).py(8).gap(8)
      .rounded(RADIUS.card).bg(t.surface).border_1().border_color(r.blocking ? t.accent + "40" : t.border)
      .child(h_flex().w_full().min_w(0).gap(8).items_center()
        .child(div().flex_none().px(8).h(18).rounded(RADIUS.control).bg(t.blocked + "26").text_size(TEXT.meta).font_semibold().text_color(t.blocked).flex().items_center().child(REVIEW_LABELS[r.kind]))
        .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).font_medium().text_color(t.foreground).tooltip(title).child(title)))
      .when(Boolean(detail), (el) => el.child(div().w_full().min_w(0).truncate().text_size(TEXT.meta).text_color(t.dim).child(detail)))
      .child(h_flex().w_full().min_w(0).gap(8).items_center()
        .when(Boolean(r.file), (el) => el.child(button(`ny-review-${r.key}`, r.kind === "plan" ? "Review plan" : "Review", true, () => this.openReview(r))))
        .when(Boolean(focusCmd), (el) => el.child(button(`ny-review-jump-${r.key}`, "Jump to terminal", false, () => run(focusCmd.command, focusCmd.args)))));
  }

  // Opens a review item's file in the Doc pane, beside its session's pane when that is known.
  // untrusted: drawn with images and raw HTML off (docs/fork/review-items.md).
  openReview(r) {
    const a = r.terminal ? agents().find((x) => x.address === r.terminal) : null;
    run("pane.split", { direction: "right", ...(a?.pane ? { pane: a.pane } : {}), mod: "astrolabe-doc", props: { file: r.file, untrusted: true, review_dir: r.dir, review_id: r.id, ...(a ? { agent: r.terminal } : {}) } });
  }

  render(_props, cx) {
    const t = theme();
    // A pane goes by its own width (its cards fill it); only the sidebar block becomes a rail.
    const collapsed = this.role === "block" && narrow();
    const items = dedupeNeedsYou(this.current()?.needsYou, this.current()?.forms, agents());
    // FORK(review-items): where the Asks panel isn't on the layout, this pane lists the review
    // items waiting on the person, as the background copy published them.
    const reviews = asksShown(layout()) ? [] : paneReviews(shared("astrolabe.reviews"));
    const total = items.length + reviews.length;

    if (collapsed) {
      return v_flex()
        .size_full()
        .min_h(0)
        .bg(t.chrome)
        .border_t(1)
        .border_color(t.border)
        .py(12)
        .items_center()
        .child(
          div()
            .id("ny-rail-count")
            .size(22)
            .rounded(RADIUS.control)
            .flex()
            .items_center()
            .justify_center()
            .bg(total > 0 ? t.blocked + "26" : t.raised)
            .text_size(TEXT.meta)
            .font_semibold()
            .text_color(total > 0 ? t.blocked : t.dim)
            .tooltip(total > 0 ? `${total} ${total === 1 ? "item needs" : "items need"} you` : "All clear")
            .child(String(total)),
        );
    }

    return v_flex()
      .size_full()
      .min_h(0)
      .min_w(0)
      .bg(t.chrome)
      // A sidebar section's top rule; a pane has its own header above it.
      .when(this.role !== "pane", (el) => el.border_t(1).border_color(t.border))
      .text_size(TEXT.body)
      .child(
        h_flex()
          .px(16)
          .h(36)
          .pt(12)
          .pb(4)
          .flex_none()
          .items_center()
          .gap(8)
          .child(div().text_size(TEXT.meta).font_medium().text_color(t.dim).child("Needs you"))
          .when(total > 0, (el) =>
            el.child(
              div()
                .flex_none()
                .px(8)
                .h(18)
                .rounded(RADIUS.control)
                .bg(t.blocked + "26")
                .text_size(TEXT.meta)
                .font_semibold()
                .text_color(t.blocked)
                .flex()
                .items_center()
                .justify_center()
                .child(String(total)),
            ),
          )
          .child(div().flex_1()),
      )
      .when(total === 0, (el) =>
        el.child(
          div()
            .px(16)
            .py(4)
            .text_size(TEXT.meta)
            .text_color(t.dim)
            // Only a state file that was read and parsed can say "all clear" (CAM-2550).
            .child(this.idleText()),
        ),
      )
      // A bad read shows the last good items, and says so.
      .when(total > 0 && this.unreadable(), (el) =>
        el.child(div().id("ny-unreadable").px(16).py(4).text_size(TEXT.meta).text_color(t.blocked).child(this.idleText())),
      )
      .when(total > 0, (el) =>
        el.child(
          v_flex()
            .id("ny-list")
            .flex_1()
            .min_h(0)
            .min_w(0)
            .px(8)
            .pb(12)
            .gap(8)
            .overflow_y_scrollbar()
            .mode("always")
            .children(reviews.map((r) => this.renderReviewCard(r, t)))
            .children(items.map((item) => this.renderCard(item, t))),
        ),
      );
  }
}
