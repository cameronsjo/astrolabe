// FORK(astrolabe): Exception-first unified Needs-You queue.
// Watches ~/.local/state/astrolabe/state.json via watchFolder and deduplicates relay
// approvals/egress/forms against herdr-app agents() (FORK(attention)) and Factory gates.
// Three kinds of copy (copyRole): the background copy (src/window/fork_mods.rs, on every layout)
// owns the macOS Dock setBadge count, shared "astrolabe.state" and a toast for each new relay approval,
// and takes astrolabe-needs-you.open, .refresh, .oldest-ask, .form, .clear and .keep; a layout block (a person's own
// layout may name one) and a pane (astrolabe-needs-you.open) only draw the queue, so no two copies badge.
// The astrolabe layout has no block since CAM-2541: its Asks row and panel (astrolabe-asks) draw the
// relay's approvals and forms from shared "astrolabe.state". A relay approval is drawn by the app's native
// approvalCard (src/fork/astrolabe_card.rs), given only the item's id: a read-only summary with Review
// and Deny. Approve exists only in the review window the app draws itself. No mod API approves or denies.

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { approvalCard, questionCard } from "herdr-native";
import { agents, checking, exec, focused, home, layout, nextCommand, notify, panes, props, readTextFile, reviewAnswer, reviewItems, run, setBadge, setShared, shared, terminals, theme, watchFolder } from "herdr";
import { TEXT, RADIUS, lift, sink } from "astrolabe/tokens.js";
import { actions, commands, failure } from "astrolabe/actions.js";
// FORK(review-items): the review items sessions raised (reviews.js).
import { MAX_ROWS, paneReviews, reviewDirs, scanAll, sortRows } from "./reviews.js";

const NO_PAGE = "The relay's form page could not be opened: astrolabe-ctl did not answer.";

const KIND_LABELS = {
  tool: "Tool",
  pi_confirm: "Confirm",
  pi_select: "Select",
  terminal_approval: "Terminal",
  egress: "Network",
  url_open: "Link",
  factory: "Factory",
  form: "Form",
  question: "Question",
};

const REASON_LABELS = {
  permission: "Approval needed",
  question: "Waiting for answer",
  auth: "Sign in required",
  error: "Needs attention",
  waiting: "Waiting for input",
};

// True when a watchFolder batch touches state.json or reports the watched directory itself
// (overflow/rescan). Skips sibling writes like events.jsonl (streamed deltas batched up to 100 ms).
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
  return name === "open" || name === "refresh" || name === "oldest-ask" || name === "form" || name === "clear" || name === "keep" ? name : null;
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
// Clearing an item tells its session, which can't be taken back: Undo has this long first.
const UNDO_MS = 8000;
const GONE_MS = 15000; // how long a cleared item is hidden if the scans still list it
const STAYS_MS = 86_400_000; // a failure stays until it is dismissed
// An item with an answer file already there can't be closed (as canClear, astrolabe-asks/rows.js).
const CLOSEABLE = new Set(["open", "superseded", "expired", "orphaned"]);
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

const isQuestion = (form) => form?.inputKind === "question" && Array.isArray(form.questions) && form.questions.length > 0;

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
      // An agent's question has the app's own card; another form opens the relay's page.
      kind: isQuestion(form) ? "question" : "form",
      title: form.title ?? "Input needed",
      detail: isQuestion(form) ? "" : form.inputKind ?? "",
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

// FORK(astrolabe-inbox): whether this layout has the sidebar's Needs you row: there Home is
// the one list (Linear CAM-2797).
const asksShown = (tree) => find(tree, "asks")?.content?.mod === "astrolabe-asks";

// FORK(astrolabe-inbox): the forgectl rows something is stopped on, as the Asks background copy
// counted them in shared "astrolabe.asks" `count`. Counted only where Asks is drawn; elsewhere
// the needs-you pane is the list, and it has no forgectl rows.
function asksCount(asks, tree) {
  if (!asksShown(tree)) return 0;
  const n = asks?.count;
  return Number.isInteger(n) && n > 0 ? n : 0;
}

// Every forgectl row the Asks panel lists above its folded line (`listed`), counted or not.
function asksListed(asks, tree) {
  if (!asksShown(tree)) return 0;
  const n = asks?.listed;
  return Number.isInteger(n) && n > 0 ? n : asksCount(asks, tree);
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

// The page in what `astrolabe-ctl pane-url` prints: {"ok":true,"data":{"url":"…"}}.
function pageUrl(stdout) {
  try { return loopbackUrl(JSON.parse(stdout).data.url); } catch { return null; }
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
    this.clearing = new Map(); // key -> { step: "undo" | "writing" | "gone" }, for items being cleared
    this.scan = null; // the read going on
    this.opens = actions({ id: "ny-form", label: "Open form", doing: "Opening", limit: 15000, stopped: "Nothing was opened.",
      // No Stop: astrolabe-ctl may start the relay, and ending it would end the relay too.
      run: (go, sessionId) => { go.commit(); return this.openSessionPane(sessionId, (command, args) => go.exec(command, args, { timeout: 30000 })); } });

    if (checking()) return;

    if (this.role !== "background") commands(cx); // Tab and ⌘. reach it from the start
    if (this.role === "background") {
      cx.spawn(async (cx) => {
        for (;;) {
          const command = await nextCommand();
          const action = commandAction(command);
          // FORK(astrolabe-inbox): on a layout with the Asks row, its panel is the one list (CAM-2797).
          if (action === "open") (asksShown(layout()) ? run("astrolabe-asks.show", {}) : this.openPane(cx));
          else if (action === "refresh") { void this.scanReviews(); await this.reload(); }
          else if (action === "oldest-ask") this.jumpToOldest(cx);
          else if (action === "form") void this.openForm(commandSession(command));
          else if (action === "clear") this.clear(command.slice("clear:".length), cx);
          else if (action === "keep") this.keep(command.slice("keep:".length));
        }
      });
      cx.timer.every(BADGE_TICK_MS, () => {
        this.ticks = ((this.ticks ?? 0) + 1) % REREAD_TICKS;
        if (this.ticks === 0) void this.reload();
        this.reviewTicks = ((this.reviewTicks ?? 0) + 1) % REVIEW_TICKS;
        if (this.reviewTicks === 0 && !this.scan) void this.scanReviews();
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
        // The folder also holds the relay's event log, written as a model streams (deltas batched up
        // to 100 ms): skip disk reads when the watch batch only touched sibling files (events.jsonl,
        // sockets, etc.).
        if (!stateFileChanged(changed, this.stateDir, this.statePath)) continue;
        if (await this.reload()) cx.notify();
      }
    });
  }

  // FORK(review-items): reads every review folder and publishes the rows when they changed. One read
  // at a time: a call during one asks for one more after it, and waits for that one, so what a
  // caller sees next was read after it asked. A folder that can't be read keeps its last rows.
  scanReviews() {
    this.rescan = true;
    this.scan ??= (async () => {
      try {
        while (this.rescan) { this.rescan = false; await this.readReviews(); }
      } finally {
        this.scan = null;
      }
    })();
    return this.scan;
  }

  async readReviews() {
    try {
      const dirs = reviewDirs(typeof terminals === "function" ? terminals() : []);
      // No folder named and none listed: nothing to read or clear.
      if (dirs.length === 0 && !this.reviews?.length) return;
      this.reviewsByDir = await scanAll(dirs, reviewItems, this.reviewsByDir, Date.now(), this.reviewsSeen);
      this.publishReviews();
    } catch {
      // A failed scan keeps the rows last published; the next tick tries again.
    }
  }

  // Every item found, waiting ones first.
  found() { return sortRows([...this.reviewsByDir.values()].flat()); }

  // Publishes the rows when they changed. One being cleared says so (`clearing`: "undo" while it can
  // be taken back, then "writing"), and one that was cleared is gone before the next scan says it.
  publishReviews() {
    const found = this.found();
    const keys = new Set(found.map((r) => r.key));
    for (const [key, c] of this.clearing) if (c.step === "gone" && (!keys.has(key) || Date.now() - c.at > GONE_MS)) this.clearing.delete(key);
    const step = (r) => this.clearing.get(r.key)?.step;
    const rows = found.filter((r) => step(r) !== "gone").slice(0, MAX_ROWS).map((r) => (step(r) ? { ...r, clearing: step(r) } : r));
    if (JSON.stringify(rows) === JSON.stringify(this.reviews)) return;
    this.reviews = rows;
    setShared("astrolabe.reviews", { rows });
    this.publish();
  }

  // astrolabe-needs-you.clear:<key>, from the Asks panel. The wait is here, not in the panel, so
  // closing the panel doesn't lose it. An app that quits during the wait clears nothing.
  clear(key, cx) {
    const r = this.closeable(key);
    if (this.clearing.has(key) || !r) return;
    const c = { step: "undo", raisedMs: r.raisedMs };
    this.clearing.set(key, c);
    this.publishReviews();
    cx.timer.after(UNDO_MS, () => { if (this.clearing.get(key) === c) void this.close(key, c); });
  }

  closeable(key) { return this.found().find((r) => r.key === key && CLOSEABLE.has(r.state)); }

  // Undo: nothing was written yet.
  keep(key) {
    if (this.clearing.get(key)?.step !== "undo") return;
    this.clearing.delete(key);
    this.publishReviews();
  }

  // Writes closed.json, unless the item was answered, went away or was raised anew during the wait.
  async close(key, c) {
    await this.scanReviews();
    if (this.clearing.get(key) !== c) return; // Undo, during that read
    const r = this.closeable(key);
    if (r && r.raisedMs === c.raisedMs) {
      c.step = "writing";
      this.publishReviews();
      try {
        await reviewAnswer(r.dir, r.id, "closed", { reason: "dismissed" }, { waiting: r.waiting });
        c.step = "gone";
        c.at = Date.now();
      } catch (e) {
        await this.scanReviews();
        // Refused because it was just answered or closed elsewhere: nothing is left to clear.
        if (!this.closeable(key)) return void (this.clearing.delete(key), this.publishReviews());
        const what = Array.from(cleanLine(r.title)).slice(0, 60).join("") || r.id;
        const why = Array.from(cleanLine(e?.message ?? e)).slice(0, 160).join("") || "The app refused it";
        notify({ title: `${what} wasn't cleared`, body: `${why}. Click to try again.`, level: "error", timeout: STAYS_MS, verb: "Try again", action: { name: `astrolabe-needs-you.clear:${key}` } });
      }
    }
    if (c.step !== "gone") this.clearing.delete(key);
    this.publishReviews();
    await this.scanReviews();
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
    // on the astrolabe layout, the Asks panel's blocking forgectl rows. Asks draws the same sum.
    const waiting = waitingAgents(items);
    // The asks count is the Asks copy's last poll; this tick republishes it within 2 s.
    // FORK(review-items): plus the review items a session can't go on without. The Asks panel lists them,
    // or, on a layout without it, the agents mod's needs-you pane (agents/fork.js reviewGroup).
    // Checked as that pane checks them. One that blocks nothing counts only where Asks isn't drawn:
    // Asks says "1 to look at" for it, and without Asks the number is all that would show it.
    const reviewsHere = paneReviews({ rows: this.reviews }).filter((r) => r.blocking || !asksShown(typeof layout === "function" ? layout() : null)).length;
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

  // A toast for each relay approval or agent's question not seen before, so one waiting while the sidebar is
  // hidden or another layout shows is still seen before it times out as a no. The first
  // read after start toasts what is already waiting, once.
  toastNew(items) {
    const toasts = items.filter((i) => i.source === "relay" || i.kind === "question");
    const ids = toasts.map((i) => i.id);
    const fresh = [...new Set(ids.filter((id) => !this.toasted?.has(id)))];
    this.toasted = new Set(ids);
    if (fresh.length === 0) return;
    const news = toasts.filter((i) => fresh.includes(i.id));
    const asks = news.filter((i) => i.kind === "question").length;
    const one = fresh.length === 1 ? news[0] : null;
    const what = one ? Array.from(cleanLine(one.title)).slice(0, 80).join("") || (asks ? "an agent's question" : "a tool call") : "";
    const many = [[fresh.length - asks, "approval"], [asks, "question"]].filter(([n]) => n > 0).map(([n, word]) => `${n} ${word}${n === 1 ? "" : "s"}`).join(" and ");
    const body = one ? `${asks ? "Question" : "Approval"} waiting: ${what}` : `${many} waiting`;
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
    const relay = dedupeNeedsYou(this.current()?.needsYou, this.current()?.forms, []).length > 0 || this.unreadable() || paneReviews({ rows: this.reviews }).some((r) => r.blocking); // FORK(review-items)
    if (relay) {
      if (asksShown(layout())) return run("astrolabe-asks.show", {});
      return this.openPane(cx);
    }
    const target = oldestAsk(agents());
    const cmd = target ? buildFocusCommand({ pane: target.pane, address: target.address }) : null;
    // FORK(astrolabe-inbox): no agent waits, but the Asks panel lists rows, counted or not: open it,
    // so the jump never says "Nothing needs you" beside a count or "10 to look at".
    if (!cmd && asksListed(typeof shared === "function" ? shared("astrolabe.asks") : null, layout()) > 0) return run("astrolabe-asks.show", {});
    // FORK(review-items): one no session is stopped on comes after a waiting agent.
    if (!cmd && paneReviews({ rows: this.reviews }).length > 0) return asksShown(layout()) ? run("astrolabe-asks.show", {}) : this.openPane(cx);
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
    const ask = (...command) => exec(...command); // raw-exec: a command from another pane, so a toast answers it
    try { await this.openSessionPane(sessionId, ask); } catch (e) { notify({ title: "Needs you", body: e?.says ?? NO_PAGE, level: "warning" }); }
  }

  // Opens the relay's page for a session in a browser pane, or throws why it can't.
  async openSessionPane(sessionId, ask) {
    const res = await ask("astrolabe-ctl", buildCtlArgs("pane-url", sessionId)).catch((e) => { throw failure(NO_PAGE, String(e?.message ?? e)); });
    if (res.code !== 0) throw failure(NO_PAGE, res.stderr);
    const url = pageUrl(res.stdout);
    if (!url) throw failure(NO_PAGE, "astrolabe-ctl gave no page on this computer.");
    run("browser.open", { url, profile: "agent" });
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
              // A question is read here whole; any other title is cut to its line.
              .when(item.kind !== "question", (el) => el.truncate().tooltip(title))
              .text_size(TEXT.meta)
              .font_medium()
              .text_color(t.foreground)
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
      .when(item.kind === "question", (el) => el.child(questionCard(item.id)))
      .when(item.kind === "form", (el) =>
        el.child(
          this.opens.of(item.id).view(t, { small: true, primary: true, args: [item.sessionId], why: item.sessionId ? null : "It names no session." }),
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

  render(_props, cx) {
    const t = theme();
    // A pane goes by its own width (its cards fill it); only the sidebar block becomes a rail.
    const collapsed = this.role === "block" && narrow();
    const items = dedupeNeedsYou(this.current()?.needsYou, this.current()?.forms, agents());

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
            .bg(items.length > 0 ? t.blocked + "26" : t.raised)
            .text_size(TEXT.meta)
            .font_semibold()
            .text_color(items.length > 0 ? t.blocked : t.dim)
            .tooltip(items.length > 0 ? `${items.length} ${items.length === 1 ? "item needs" : "items need"} you` : "All clear")
            .child(items.length > 0 ? String(items.length) : "0"),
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
          .when(items.length > 0, (el) =>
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
                .child(String(items.length)),
            ),
          )
          .child(div().flex_1()),
      )
      .when(items.length === 0, (el) =>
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
      .when(items.length > 0 && this.unreadable(), (el) =>
        el.child(div().id("ny-unreadable").px(16).py(4).text_size(TEXT.meta).text_color(t.blocked).child(this.idleText())),
      )
      .when(items.length > 0, (el) =>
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
            .children(items.map((item) => this.renderCard(item, t))),
        ),
      );
  }
}
