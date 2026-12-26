// FORK(astrolabe-asks): the Asks panel and the sidebar's Asks row (Linear CAM-2359).
//
// Three kinds of copy (copyRole):
// - the background copy (src/window/fork_mods.rs): polls `forgectl attention list --json`
//   while the astrolabe layout shows, publishes the rows as shared "astrolabe.asks", keeps the
//   Since you left recap as shared "astrolabe.recap", and takes astrolabe-asks.open,
//   .parked and .refresh;
// - the sidebar block (props {part: "row"}): one Asks row with the count, which opens the panel;
// - the dock (props {part: "dock"}): the panel's list kept open right of the sheet, a layout
//   block shown only while the layout's Asks panel option is on;
// - the panel (an overlay): the tray beside the sidebar's foot, Needs you and Parked as its two
//   tabs (tray.js): the relay's waiting approvals first (CAM-2541), then one row per ask, the first
//   open with its buttons;
// - the script detail (an overlay, props {part: "script", name}, CAM-2361): a staged desk
//   script, its hash and Skip. It has no Run: see rows.js.
//
// Every row opens where the yes happens (a PR in the Diff pane, which has its own Merge); a desk
// question is answered in its row, on a click, through the app's askAnswer (FORK(ask-answer)).
// Nothing here approves, runs or merges anything else. A relay approval is the app's native card (Review and
// Deny), named by id: Approve is only in the review window the app draws itself.
// The script detail's Skip, on a click, is undone in the desk dashboard. Without a click it makes one
// write: `forgectl desk tidy`, once an hour, withdraws questions whose pull requests have merged.

import { View, div } from "gpui-kit";
import { approvalCard } from "herdr-native";
import { v_flex, h_flex, InputState, Input, ScrollHandle, TextView } from "gpui-base";
import { agents, askAnswer, askAnswerReady, checking, closeOverlay, exec, layout, nextCommand, notify, openOverlay, panes, props, reviewAnswer, reviewFile, run, settings, setShared, shared, spaces, theme, window } from "herdr";
import { arrange, countRows, listedRows, restLine, laterLine, rowVerb, deskTab, DESK_TAB, ASKS_TAB, AWAY_MS, RECAP_TTL_MS, parseAttention, asksFrom, complete, sourceNotes, snapshot, recapLines, recapLine, awayLabel, scriptView, readFailure, noScriptFlag, forgectlError, skipArgv, askTarget, deskName, prPane, awaySpend, spendShown, relayAsks, waitingRows, inboxCount, inboxLine, ageLabel, agentName, askView, askLinkConfirm, typedAnswer, answerHint, answerResult, tidied, clean, reviewRows, openReviews, changedReviews, REVIEW_CHIPS, reviewVerb, canApprove, canClear } from "./rows.js";
import { LEDGER_KEY, spentToday } from "./cost.js";
import { TEXT, RADIUS, rise, riseSoon, lift, sink, liftText, brighten, dim, dimMore } from "./tokens.js";
import { look, star } from "./parts.js"; // FORK(astrolabe-parts)
import { Tray, TRAY_W, TRAY_H } from "./tray.js";

// The selected row's outline: the accent at 28 % (Cameron 2026-12-11: no gold left edge), else the border color.
const faintAccent = (t) => (/^#[0-9a-f]{6}$/i.test(t.accent ?? "") ? `${t.accent}47` : t.border);
// Fewer borders (polish pass, item 10): a border only where it holds input or a warning. A floating
// panel gets a faint ring over its shadow; a row or block inside it sits on one fill step instead.
const hexFg = (t) => /^#[0-9a-f]{6}$/i.test(t.foreground ?? "");
const ring = (t) => (hexFg(t) ? `${t.foreground}14` : t.border);
const fill = (t) => (hexFg(t) ? `${t.foreground}0a` : t.hover);

const ASKS = "astrolabe.asks";
const RECAP = "astrolabe.recap";
const OPEN = "astrolabe.asks.open";
// The relay's state, as the background needs-you copy publishes it (CAM-2541).
const RELAY = "astrolabe.state";
// FORK(review-items): the review items sessions raised, as the background needs-you copy read them.
const REVIEWS = "astrolabe.reviews";
// How long an answered row shows as Sent before the background copy's read must say so (it reads every 4 s).
const SENT_HOLD_MS = 15000;
// The same for an answered question: forgectl is polled every 30 s, and once right after the answer.
const ANSWERED_HOLD_MS = 45000;
const ROW_NODE = "asks";
const DOCK_NODE = "asks-dock";

// forgectl is polled this often while the astrolabe layout shows and the window is up.
const POLL_MS = 30000;
const FORGECTL_TIMEOUT_MS = 15000;
// Questions whose pull requests have merged close by themselves: forgectl asks GitHub this often.
const TIDY_MS = 60 * 60 * 1000;
const TIDY_TIMEOUT_MS = 60000;
// The away check runs this often; it reads two window flags and the agents list.
const AWAY_TICK_MS = 5000;

// The script detail's height, 8 px in from the sheet's top left corner.
const PANEL_H = 780;
// Its width, with a 380 px list beside the script.
const SCRIPT_W = 1040;
const LIST_W = 380;
const STATUS_TIMEOUT_MS = 10000;
const SHEET_TOP = 46;
const INSET = 8;

// The mascot, standing, from the all-clear screen: a body layer and a scarf layer.
const MASCOT_BODY = ["         ▗▙▗▙", "▗▄▄▄▄▄▄▄▄▟▛██▄", "█████████████▀▀", "▝▜▛▜▛▀▀▀▀▜▛▜▖"];
const MASCOT_SCARF = [" ", "      ▀▀▀▙▖", "         █▌", " "];

function find(node, id) {
  if (node?.id === id) return node;
  for (const child of node?.children ?? []) {
    const found = find(child, id);
    if (found) return found;
  }
  return null;
}

export function copyRole(p) {
  if (p?.background === true) return "background";
  if (typeof p?.overlay === "string" && p.overlay) return p.part === "script" ? "script" : "panel";
  return p?.part === "dock" ? "dock" : "row";
}

// What an astrolabe-asks.<command> asks of the background copy, or null. "open" toggles the tray on
// Needs you and "parked" on Parked; "show" opens Needs you and never closes it (the oldest-ask jump,
// CAM-2541).
export function commandAction(command) {
  const name = String(command ?? "").split(":")[0];
  return name === "open" || name === "refresh" || name === "show" || name === "parked" ? name : null;
}

// Where the script detail opens: the sheet's top left corner, in window px. A folded or hidden
// sidebar leaves the sheet an 8 px margin on the left.
export function panelSpot(tree, zoom = 1) {
  const side = find(tree, "sidebar");
  // Layout sizes are any mod's to set (layout.resize): kept to sane bounds.
  const px = (v, max) => Math.min(max, Math.max(0, Number(v) || 0));
  const x = !side || side.hidden ? INSET : px(side.size?.px ?? 268, 1200) + INSET;
  // The offline banner (astrolabe-trouble, CAM-2391) sits over the sheet while it shows.
  const banner = find(tree, "trouble-banner");
  const drop = banner && !banner.hidden ? px(banner.size?.px, 200) : 0;
  return { x: x * zoom, y: (SHEET_TOP + drop + INSET) * zoom };
}

// The tray sits right of the sidebar with its foot at the window's: asked for below the window, the
// app moves a popup up until all of it shows, 8 px in.
const BELOW = 100000;
export const traySpot = (tree, zoom = 1) => ({ x: panelSpot(tree, zoom).x, y: BELOW });

// A click on a foot row while the tray is open first closes the tray (a click beside a popup
// closes it), then reaches the row: a close this recent on the same tab counts as that click's own.
const REOPEN_MS = 400;

// shared OPEN: { id, tab } while the tray is open ({ id, script: true } for the script detail), { closedAt, tab } after it
// closed. tab: "needs" or "parked", which the sidebar's two rows read to draw the open one lit.
export function panelOpen(value) {
  return typeof value?.id === "string" && value.id ? value.id : null;
}

// Opens the tray on a tab, turns an open one to it, or closes one that is on it already. `keep`: an
// open one stays open.
function togglePanel(tab = "needs", keep = false, now = Date.now()) {
  const state = shared(OPEN);
  const open = panelOpen(state);
  const other = (state?.tab ?? "needs") !== tab;
  if (open && other && !state.script) return setShared(OPEN, { ...state, tab });
  if (open && keep && !other) return;
  if (open && other) closeOverlay(open); // the script detail has no tabs: the tray takes its place
  else if (open) {
    closeOverlay(open);
    setShared(OPEN, { closedAt: now, tab });
    return;
  }
  if (Number.isFinite(state?.closedAt) && now - state.closedAt < REOPEN_MS && (state.tab ?? "needs") === tab) return;
  const zoom = Number(settings()?.zoom) || 1;
  const id = openOverlay({ mod: "astrolabe-asks", kind: "popup", frame: "none", at: traySpot(layout(), zoom), width: TRAY_W, height: TRAY_H });
  setShared(OPEN, { id, tab });
  run("astrolabe-asks.refresh", {});
}

// Goes where a row's yes happens.
function openRow(row) {
  const o = row?.open;
  if (!o) return;
  // A PR opens in the Diff pane beside its repo's terminal, else in a browser tab.
  if (o.kind === "pr") { const split = prPane(o, panes(), spaces()); if (split) run("pane.split", split); else run("browser.open", { url: o.url, place: "tab" }); }
  else if (o.kind === "pane") run("pane.focus", { pane: o.pane });
  else if (o.kind === "script") openScript(o.name);
  // A desk ask or held launches: the desk's own screen for it, in a new tab on this computer.
  else if (o.kind === "desk") { const args = deskTab(spaces(), o.asks ? ASKS_TAB : DESK_TAB); if (args) run("tab.new", args); }
}

// The script detail, in the panel's place.
function openScript(name) {
  const zoom = Number(settings()?.zoom) || 1;
  const id = openOverlay({ mod: "astrolabe-asks", kind: "popup", frame: "none", at: panelSpot(layout(), zoom), width: SCRIPT_W, height: PANEL_H, props: { part: "script", name } });
  setShared(OPEN, { id, script: true });
}

export default class Asks extends View {
  init(_props, cx) {
    this.role = copyRole(props());
    if (this.role === "panel" || this.role === "script") riseSoon(this, cx);
    this.later = false; // the folded rows are shown
    this.rowsAt = ScrollHandle.new(); // so an opened question is scrolled into view
    if (checking()) return;
    if (this.role === "panel") this.tray = new Tray(this, cx);
    if (this.role === "script") {
      this.sel = String(props().name ?? "");
      this.view = null;
      this.why = null; // why the detail could not be read: readFailure's { title, said, desk }
      this.busy = false;
      this.said = null; // what Skip answered
      this.handle = cx.focus_handle();
      this.handle.focus();
      cx.spawn(async (cx) => { await this.load(); cx.notify(); });
      return;
    }
    if (this.role !== "background") return;

    // A panel open when the app last quit is gone now.
    setShared(OPEN, null);
    this.polling = false;
    this.leftAt = null;
    this.before = null;
    cx.spawn(async (cx) => {
      for (;;) {
        const action = commandAction(await nextCommand());
        if (action === "open") togglePanel();
        else if (action === "parked") togglePanel("parked");
        else if (action === "show") togglePanel("needs", true);
        else if (action === "refresh") await this.poll(true);
      }
    });
    cx.timer.every(POLL_MS, () => void this.poll(false));
    cx.timer.every(TIDY_MS, () => void this.tidy());
    cx.timer.every(AWAY_TICK_MS, () => this.away());
    cx.spawn(async () => this.poll(false));
  }

  // Polls forgectl and publishes what it says. Skipped while the astrolabe layout is not
  // shown or the window is hidden, unless `force` (the panel just opened).
  async poll(force) {
    if (this.polling) return;
    if (!force && ((!find(layout(), ROW_NODE) && !find(layout(), DOCK_NODE)) || window()?.visible === false)) return;
    this.polling = true;
    const was = shared(ASKS);
    // A failed poll keeps the rows it last read and says why; it never empties the list.
    // `count`: the rows something is stopped on, which the needs-you copy adds to the one count (CAM-2797).
    const failed = (failure) => { const raw = Array.isArray(was?.raw) ? was.raw : []; return { at: Date.now(), raw, count: countRows(raw), listed: listedRows(raw), sources: null, failure }; };
    let next;
    try {
      const r = await exec("forgectl", ["attention", "list", "--json"], { timeout: FORGECTL_TIMEOUT_MS });
      const parsed = r.code === 0 ? parseAttention(r.stdout) : null;
      next = parsed ? { at: Date.now(), raw: parsed.raw, count: countRows(parsed.raw), listed: listedRows(parsed.raw), sources: parsed.sources, failure: null } : failed(r.code === 0 ? "its answer could not be read" : `it exited ${r.code}`);
    } catch {
      next = failed("forgectl is not installed or did not answer");
    } finally {
      this.polling = false;
    }
    if (JSON.stringify({ ...was, at: 0 }) !== JSON.stringify({ ...next, at: 0 })) setShared(ASKS, next);
  }

  // `desk tidy` withdraws each question whose named pull requests have all merged (closed, never
  // answered). Best effort: a forgectl without it, or GitHub not answering, leaves the list as it is.
  async tidy() {
    if (!find(layout(), ROW_NODE) && !find(layout(), DOCK_NODE)) return;
    try {
      const r = await exec("forgectl", ["desk", "tidy", "--json"], { timeout: TIDY_TIMEOUT_MS });
      if (tidied(r) > 0) await this.poll(true);
    } catch {}
  }

  // Keeps the recap: the window going inactive or hidden starts an absence; coming back
  // after AWAY_MS or more writes the agents that changed meanwhile. The panel never opens
  // by itself; the Asks row says how much changed.
  away() {
    const w = window();
    if (!w) return;
    const recap = shared(RECAP);
    if (recap && !(Date.now() - (recap.backAt ?? 0) < RECAP_TTL_MS)) setShared(RECAP, null);
    const gone = w.active === false || w.visible === false;
    if (gone && this.leftAt === null) {
      this.leftAt = Date.now();
      this.before = snapshot(agents());
      this.spentAtLeave = spentToday(shared(LEDGER_KEY), this.leftAt);
    } else if (!gone && this.leftAt !== null) {
      const now = Date.now();
      if (now - this.leftAt >= AWAY_MS) {
        // Each absence replaces the last one's recap, even with nothing to say.
        const lines = recapLines(this.before, agents(), now, shared("astrolabe.trouble")?.crashed);
        // Spend while away: today's total now less what it was at the leave, the same day only
        // (the ledger starts over at midnight). The ledger is the cost mod's (CAM-2386).
        const spend = awaySpend(this.spentAtLeave, spentToday(shared(LEDGER_KEY), now), this.leftAt, now);
        setShared(RECAP, lines.length > 0 ? { leftAt: this.leftAt, backAt: now, lines, spend } : null);
      }
      this.leftAt = null;
      this.before = null;
      this.spentAtLeave = null;
    }
  }

  render() {
    const t = theme();
    if (this.role === "panel") return rise(this.tray ? this.tray.draw(t) : div(), this.risen);
    if (this.role === "script") return rise(this.script(t), this.risen);
    if (this.role === "dock") return this.dock(t);
    return this.row(t);
  }

  // Everything the inbox lists, read once per draw: the relay's approvals and forms, the waiting
  // agents the needs-you copy counted, and forgectl's rows. `n` is the one count (CAM-2797).
  inbox() {
    const data = shared(ASKS);
    const state = shared(RELAY);
    const relay = relayAsks(state);
    const waiting = waitingRows(state, spaces());
    // Only the blocking rows count; `yours`, reviews that block nothing and the folded rows are listed.
    const { blocking, yours, later } = arrange(asksFrom(data?.raw));
    const names = new Map(agents().map((a) => [a.address, agentName(a)]));
    const reviews = reviewRows(shared(REVIEWS), names, Date.now(), this.answered());
    // A recap past its age is not drawn, even before the background copy drops it.
    const last = shared(RECAP);
    const recap = last && Date.now() - Number(last.backAt) < RECAP_TTL_MS && Array.isArray(last.lines) && last.lines.length > 0 ? last : null;
    return { data, relay, waiting, blocking, yours, later, reviews, recap, n: inboxCount(relay, waiting, blocking, reviews), uncounted: yours.length + openReviews(reviews).filter((r) => !r.blocking && !r.clearing).length };
  }

  // The sidebar's Needs you row (CAM-2797): a dot, "Needs you" and the one count; "· N changes
  // while away" after an absence; "· 10 to look at", quiet, when only uncounted rows are listed;
  // "· all clear" with nothing listed above the folded line. On the rail, the count alone.
  row(t) {
    const { data, relay, uncounted, n, recap } = this.inbox();
    const rest = restLine(uncounted);
    // Before the relay's file is first read, or while it won't parse, nothing says "all clear".
    const known = complete(data) && relay.read && !relay.unreadable;
    const changes = recap ? recap.lines.length : 0;
    const side = find(layout(), "sidebar");
    const narrow = (side?.size?.px ?? Infinity) < 160;
    const open = Boolean(panelOpen(shared(OPEN))) && shared(OPEN).tab !== "parked";
    const apr = relay.approvals.length;
    // The row's words beyond the count: an approval times out as a deny, so it is named
    // (under a look in the tooltip: there the row is filled and says only how many).
    const why = relay.unreadable ? "relay state unreadable" : apr > 0 ? `${apr} ${apr === 1 ? "approval" : "approvals"} waiting` : !relay.read ? "reading…" : !known && n + uncounted > 0 ? "partly read" : "";
    const ink = t.accent_foreground ?? t.background;
    const pill = (el) => el.child(div().id("asks-count").flex_none().h(18).px(8).rounded(RADIUS.card).flex().items_center().bg(t.accent).text_color(ink).text_size(TEXT.meta).font_semibold().child(String(n)));

    if (narrow) {
      const tip = `Needs you: ${[n, why, rest || (!why && known && n === 0 ? "all clear" : "")].filter((w) => w !== "").join(", ")}`;
      return h_flex().size_full().bg(t.chrome).items_center().justify_center().child(
        div().id("asks-rail").size(22).rounded(RADIUS.control).flex().items_center().justify_center().cursor_pointer()
          .bg(n > 0 ? look(t)?.fill ?? t.accent : t.raised).text_color(n > 0 ? look(t)?.ink ?? ink : t.dim).text_size(TEXT.meta).font_semibold()
          .tooltip(tip)
          .on_click(() => togglePanel())
          .child(known || n > 0 ? String(n) : "?"),
      );
    }

    const own = look(t); // the look's own colors: the row that waits on you is filled, with a star
    const dot = (on) => (own && on ? star(own.ink) : div().size(8).rounded(RADIUS.pill).flex_none().bg(on ? t.accent : t.border));
    const row = h_flex().id("asks-row").h(34).px(own ? 8 : 12).rounded(RADIUS.card).items_center().gap(8).cursor_pointer()
      .text_size(TEXT.body)
      .on_click(() => togglePanel());
    const quietRow = (el) => el.hover(lift(t)).active(sink);
    // The row's words after "Needs you", and the tooltip that has them in full with the count.
    const notes = () => {
      // An approval or an unreadable relay file outranks the away note: either may time out as a deny.
      const urgent = apr > 0 || relay.unreadable;
      const away = changes > 0 && !urgent ? `${changes} ${changes === 1 ? "change" : "changes"} while away` : "";
      // The row is narrow and cuts its end, so what is listed but not counted goes before a note that
      // can wait.
      const said = (urgent ? [why, rest] : [rest, away || why]).filter(Boolean).join(", ");
      return { said, tip: `Needs you: ${[n, why, rest, away].filter(Boolean).join(", ")}` };
    };
    let styled;
    if (own) {
      // The look's two foot rows (Parked, in astrolabe-agents, is the other): filled only while something
      // is stopped on you; else a plain row with one number for all there is to look at.
      const { tip } = notes();
      const name = div().flex_1().min_w(0).truncate().child("Needs you");
      const end = (words) => div().flex_none().text_size(TEXT.meta).child(words);
      if (n > 0) {
        // Outlined while its panel is open; the outline is there, unseen, when it is closed, so nothing moves.
        styled = row.tooltip(tip).bg(own.fill).border_1().border_color(open ? own.ink : own.fill).text_color(own.ink).hover(dim).active(dimMore)
          .child(dot(true)).child(name.font_semibold()).child(end(String(n)).id("asks-count").font_semibold());
      } else {
        const total = restLine(uncounted + changes);
        // No full read: never "all clear".
        const says = [total, known ? "" : why || (data && relay.read ? "could not read" : "reading…")].filter(Boolean).join(", ") || "all clear";
        styled = quietRow(row).tooltip(total ? tip : `Needs you: ${says}`).when(open, (el) => el.bg(t.selected))
          .child(name.text_color(total ? t.foreground : t.dim)).child(end(says).text_color(t.dim));
      }
    } else if (n > 0 || changes > 0) {
      // Something waits, or changed while away: the mock's gold-edged row with the count.
      const { said, tip } = notes();
      const words = said ? `· ${said}` : "";
      styled = quietRow(row).when(said !== "", (el) => el.tooltip(tip)).bg(open ? t.selected ?? t.hover : t.accent + "14").border_1().border_color(t.accent + "40")
        .child(dot(n > 0))
        .child(div().flex_none().font_medium().text_color(t.foreground).child("Needs you"))
        .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(t.muted).child(words));
      if (n > 0) styled = pill(styled);
    } else if (!known) {
      // No full read: never "all clear".
      styled = quietRow(row).when(open, (el) => el.bg(t.hover)).child(dot(false))
        .child(div().flex_none().font_medium().text_color(t.foreground).child("Needs you"))
        .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(t.muted).child(why ? `· ${[rest, why].filter(Boolean).join(", ")}` : data && relay.read ? "· could not read" : "· reading…"));
    } else {
      styled = quietRow(row).when(open, (el) => el.bg(t.hover)).child(dot(false))
        .child(div().flex_none().font_medium().text_color(t.muted).child("Needs you"))
        .child(div().flex_1().text_size(TEXT.meta).text_color(t.muted).child(rest ? `· ${rest}` : "· all clear"));
    }
    return v_flex().size_full().bg(t.chrome).px(8).pb(8).justify_end().child(styled);
  }

  async close() {
    if ((this.role === "panel" || this.role === "script") && panelOpen(shared(OPEN)) === props().overlay) setShared(OPEN, { closedAt: Date.now(), tab: shared(OPEN).tab });
  }

  // The staged scripts, from the background copy's last read.
  scripts() {
    return asksFrom(shared(ASKS)?.raw).filter((r) => r.open?.kind === "script");
  }

  // Reads the selected item. The view drawn is the one this read returned; nothing reads the
  // item again between drawing and a click.
  async load() {
    const name = this.sel;
    // Any mod can open this overlay with any props: only a desk item name reaches forgectl.
    if (!deskName(name)) {
      this.view = null;
      this.why = { title: "That is not a desk item.", said: "", desk: false };
      return;
    }
    const row = this.scripts().find((r) => r.open.name === name);
    try {
      let r = await exec("forgectl", ["desk", "status", name, "--json", "--script"], { timeout: STATUS_TIMEOUT_MS });
      if (noScriptFlag(r)) r = await exec("forgectl", ["desk", "status", name, "--json"], { timeout: STATUS_TIMEOUT_MS });
      if (name !== this.sel) return;
      let parsed = null;
      try { parsed = r.code === 0 ? JSON.parse(r.stdout) : null; } catch { parsed = null; }
      this.view = parsed ? scriptView(parsed, row?.worker, name) : null;
      this.why = this.view ? null : readFailure(r);
    } catch {
      if (name !== this.sel) return;
      this.view = null;
      this.why = readFailure(null);
    }
  }

  select(name, cx) {
    if (!name || name === this.sel) return;
    this.sel = name;
    this.view = null;
    this.why = null;
    this.said = null;
    cx.notify();
    cx.spawn(async (cx) => { await this.load(); cx.notify(); });
  }

  // Skip by click: moves a waiting item to skipped/. The dashboard's u brings it back.
  skip(cx) {
    const argv = skipArgv(this.view);
    if (!argv || this.busy) return;
    const name = this.sel;
    this.busy = true;
    cx.notify();
    cx.spawn(async (cx) => {
      let said;
      try {
        const r = await exec("forgectl", argv, { timeout: STATUS_TIMEOUT_MS });
        said = r.code === 0 ? "Skipped. The desk dashboard's u brings it back." : `Skip failed: ${forgectlError(r) || `forgectl exited ${r.code}.`}`;
      } catch {
        said = "Skip failed: forgectl did not answer.";
      }
      // The answer belongs to the item it was for, not to one selected since.
      if (name === this.sel) this.said = said;
      this.busy = false;
      await this.load();
      run("astrolabe-asks.refresh", {});
      cx.notify();
    });
  }

  script(t) {
    const mono = settings()?.font ?? "JetBrains Mono";
    const list = this.scripts();
    const v = this.view;
    const move = (d, cx) => {
      if (list.length === 0) return;
      const i = list.findIndex((r) => r.open.name === this.sel);
      const next = list[Math.max(0, Math.min(list.length - 1, (i < 0 ? 0 : i + d)))];
      this.select(next.open.name, cx);
    };
    const side = v_flex().id("script-list").w(LIST_W).flex_none().min_h(0).gap(4).pr(16)
      .child(div().text_size(TEXT.title).font_semibold().mb(8).child(`Scripts · ${list.length}`))
      .child(v_flex().id("script-rows").flex_1().min_h(0).gap(4).overflow_y_scrollbar()
        .children(list.map((r) => {
          const on = r.open.name === this.sel;
          return v_flex().id(`script-${r.key}`).flex_none().p(12).gap(2).rounded(RADIUS.card).cursor_pointer()
            .bg(on ? t.selected ?? t.hover : t.popover).border_1().border_color(on ? faintAccent(t) : "#00000000")
            .hover(lift(t)).active(sink)
            .on_click((_e, cx) => this.select(r.open.name, cx))
            .child(div().font_family(mono).truncate().child(r.title))
            .when(Boolean(r.detail), (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).truncate().child(r.detail)));
        })))
      .child(h_flex().flex_none().gap(12).pt(8).text_size(TEXT.meta).text_color(t.dim).child("J K  move").child("Esc  close"));

    const body = v_flex().id("script-detail").flex_1().min_w(0).min_h(0).gap(12).pl(24);
    if (!v) {
      body.child(this.why ? this.failure(t, this.why) : div().text_color(t.muted).child("Reading the script…"));
    } else {
      const ask = askTarget(v, agents());
      const canSkip = Boolean(skipArgv(v)) && !this.busy;
      body
        .child(h_flex().items_center().gap(8)
          .child(div().flex_1().min_w(0).text_size(TEXT.title).font_semibold().truncate().child(v.title))
          .child(this.button(t, "script-close", "Close", () => this.closePanel())))
        .when(!v.partial, (el) => el.child(div().text_size(TEXT.meta).text_color(t.muted).child(`${v.who ? `Staged by ${v.who} · ` : ""}from ${v.folder || "an unknown folder"} (as the stager reported) · runs in your home folder`)))
        // What finishing looks like, in one line: the ask is done once the script is run or skipped.
        .when(v.pending, (el) => el.child(div().id("script-next").text_color(t.foreground).child("To finish: read it, then run it in the desk, or skip it.")))
        // An older forgectl can't send the script: say so and what to do, not a hash warning.
        .when(v.partial, (el) => el.child(v_flex().id("script-partial").flex_none().gap(4).p(12).rounded(RADIUS.card).bg(t.canvas)
          .child(div().font_medium().child("Your forgectl is too old to show the script here"))
          .child(div().text_color(t.muted).child("Open the desk to read it and run it. A newer forgectl shows it in this window."))
          .when(Boolean(v.sha), (box) => box.child(div().font_family(mono).text_size(TEXT.mono).text_color(t.dim).child(`sha256 ${v.sha}`)))))
        .when(!v.partial, (el) => el.child(v_flex().id("script-hash").flex_none().gap(2).p(12).rounded(RADIUS.card).bg(t.canvas)
          .when(v.hash !== "matches" || v.hidden, (el) => el.border_1().border_color(t.ansi1 ?? t.border))
          .child(div().text_color(v.hash === "matches" ? t.foreground : t.ansi1 ?? t.foreground).child(
            v.hash === "matches" ? "Hash matches the one recorded when it was queued"
              : v.hash === "changed" ? "This script changed after it was staged. It can't be run. Ask for it to be staged again."
              : "The hash could not be checked."))
          .when(Boolean(v.sha), (el) => el.child(div().font_family(mono).text_size(TEXT.mono).text_color(t.dim).child(`sha256 ${v.sha}`)))
          .when(v.hidden, (el) => el.child(div().text_color(t.ansi1 ?? t.foreground).child("It holds characters that don't show. Read it on the desk dashboard before you run it.")))))
        // No scroll box here: the window measures one by its text but draws it at its full max height,
        // which pushed the buttons' line out of a window that hugs its body. The note is 600 characters at most.
        .when(Boolean(v.note), (el) => el.child(div().id("script-note").flex_none().p(12).rounded(RADIUS.card).bg(t.canvas).text_size(TEXT.body).child(v.note)))
        .when(!v.partial, (el) => el.child(v_flex().id("script-lines").flex_1().min_h(0).p(12).rounded(RADIUS.card).bg(t.canvas)
          .font_family(mono).text_size(TEXT.mono).overflow_y_scrollbar()
          .children(v.lines.map((l) => h_flex().gap(12).items_start()
            .child(div().w(32).flex_none().text_color(t.dim).child(String(l.n)))
            .child(div().flex_1().min_w(0).child(l.t || " "))))
          .when(v.more > 0, (el) => el.child(div().pt(8).text_color(t.dim).child(`${v.more} more lines: read them on the desk dashboard.`)))))
        .when(!v.pending, (el) => el.child(div().text_color(t.muted).child(`It is ${v.state || "not waiting"} now.`)))
        .child(h_flex().flex_none().gap(8).items_center()
          .child(v.pending ? this.deskButton(t) : this.quiet(t, "script-desk", "Open the desk", "Only a waiting script is run from the desk."))
          .child(canSkip ? this.button(t, "script-skip", "Skip", (_e, cx) => this.skip(cx)) : this.quiet(t, "script-skip", "Skip", "Only a waiting script can be skipped."))
          .child(ask ? this.button(t, "script-ask", `Ask ${ask.name || "its agent"} about it`, () => {
              // Again at the click: an agent that turned blocked since the draw takes no focus.
              const now = askTarget(this.view, agents());
              if (!now) return;
              this.closePanel();
              run("pane.focus", { pane: now.pane });
            })
            : this.quiet(t, "script-ask", "Ask its agent about it", "The agent that staged it isn't open here, or it is waiting on a prompt."))
          .child(div().flex_1()))
        .when(v.pending, (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child("Run it from the desk. Skip drops it; the desk's u key brings it back.")))
        .when(Boolean(this.said), (el) => el.child(div().text_size(TEXT.meta).text_color(t.muted).child(this.said)))
        .when(v.output !== null, (el) => el.child(v_flex().id("script-output").flex_none().max_h(160).p(12).rounded(RADIUS.card).bg(t.canvas)
          .font_family(mono).text_size(TEXT.mono).overflow_y_scrollbar()
          .child(div().text_size(TEXT.meta).text_color(t.dim).mb(4).child("OUTPUT"))
          .child(div().child(v.output))));
    }

    // As tall as its body, up to PANEL_H: only a drawn script needs the full height. h_flex centers
    // its children, which left a short message floating halfway down an empty window.
    const full = Boolean(v) && !v.partial;
    return h_flex().id("asks-script").track_focus(this.handle).w(SCRIPT_W).max_h(PANEL_H).when(full, (el) => el.h(PANEL_H)).items_stretch().p(24)
      .bg(t.popover).border_1().border_color(ring(t)).rounded(RADIUS.card).shadow_md()
      .text_size(TEXT.body).text_color(t.foreground)
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
      // Keys move and close only. No key skips, focuses or runs anything.
      .on_key_down((e, cx) => {
        if (e.key === "j" || e.key === "down") move(1, cx);
        else if (e.key === "k" || e.key === "up") move(-1, cx);
        else if (e.key === "escape") this.closePanel();
      })
      .child(side)
      .child(body);
  }

  // A read that failed: what happened, forgectl's own words, and what to press next.
  failure(t, why) {
    return v_flex().id("script-failure").flex_1().min_w(0).gap(12)
      .child(h_flex().items_center().gap(8)
        .child(div().flex_1().min_w(0).text_size(TEXT.title).font_semibold().child(why.title))
        .child(this.button(t, "script-close", "Close", () => this.closePanel())))
      .when(Boolean(why.said), (el) => el.child(div().id("script-said").p(12).rounded(RADIUS.card).bg(t.canvas).text_color(t.muted).child(why.said)))
      .child(h_flex().flex_none().gap(8).items_center()
        .when(why.desk, (el) => el.child(this.deskButton(t)))
        .child(this.button(t, "script-retry", "Try again", (_e, cx) => {
          this.why = null;
          cx.notify();
          cx.spawn(async (cx) => { await this.load(); cx.notify(); });
        })));
  }

  // Opens the desk dashboard in a terminal tab the person drives: scripts run there, never here.
  deskButton(t) {
    if (!deskTab(spaces())) return this.quiet(t, "script-desk", "Open the desk", "Open a space on this computer first: the desk runs here.");
    return this.button(t, "script-desk", "Open the desk", () => {
      // Again at the click: the active space may have changed since the draw.
      const args = deskTab(spaces());
      if (!args) return;
      this.closePanel();
      run("tab.new", args);
    });
  }

  // A disabled button: drawn, not clickable, with why in its tooltip.
  quiet(t, id, label, why) {
    return h_flex().id(id).flex_none().h(28).px(12).rounded(RADIUS.control).items_center().border_1().border_color(this.edge(t))
      .text_color(t.dim).text_size(TEXT.meta).font_medium().tooltip(why).child(label);
  }

  // The dock is a layout block, not an overlay: a row's verb leaves it where it is.
  closePanel() {
    if (this.role === "dock") return;
    closeOverlay(props().overlay);
    setShared(OPEN, { closedAt: Date.now(), tab: shared(OPEN)?.tab });
  }

  // The dock: the attention inbox (CAM-2797) as one list that fills its block, with no Close (the
  // layout option hides it).
  dock(t) {
    const { data, relay, waiting, blocking, yours, later, reviews, recap, n, uncounted } = this.inbox();
    // Everything listed above the folded line; the sidebar's count is `n` alone.
    const total = n + uncounted;
    const changed = changedReviews(reviews);
    const lines = recap ? recap.lines.map(recapLine) : [];
    const known = complete(data);
    const notes = data ? sourceNotes(data.sources, data.failure) : [];
    const mono = settings()?.font ?? "JetBrains Mono";

    const frame = v_flex().id("asks-dock-body").size_full().min_w(0).p(16).gap(12)
      .bg(t.background).border_1().border_color(t.border).rounded(RADIUS.card).text_size(TEXT.body).text_color(t.foreground);
    // It sits right of the sheet's 8 px margin, on the chrome; its own 8 px keeps it off the window's edge.
    const placed = (el) => v_flex().id("asks-dock").size_full().min_w(0).pr(8).pb(8).child(el);
    // "Needs you  1 blocking · 3 for you": everything listed above the folded line.
    const header = (line) => h_flex().flex_none().items_center().gap(12)
      .child(div().flex_none().text_size(TEXT.title).font_semibold().child("Needs you"))
      .child(div().flex_1().min_w(0).truncate().text_size(TEXT.body).text_color(t.muted).child(line));

    if (total === 0 && later.length === 0 && lines.length === 0 && reviews.length === 0 && known && relay.read) {
      return placed(frame.gap(16)
        .child(header("nothing waiting"))
        .child(v_flex().flex_1().items_center().justify_center().gap(24)
          .child(this.mascot(t, mono))
          .child(div().text_size(TEXT.body).text_color(t.muted).child("Nothing is waiting on you."))
          .children(notes.map((note, i) => div().id(`asks-note-${i}`).text_size(TEXT.meta).text_color(t.muted).child(note)))));
    }

    // One list: what something is stopped on, then the rest, then one line for what can wait.
    // The relay's approvals and forms (an unanswered approval is a deny) and its unreadable-file line
    // are in the first part, so nothing that can time out sits below or folds.
    const open = openReviews(reviews);
    const rowOf = (r) => ({ key: r.key, el: r.open?.kind === "ask" ? this.askEl(t, r) : this.rowEl(t, r) });
    const plain = (els) => els.map((el) => ({ el }));
    const section = (text) => div().flex_none().mt(8).text_size(TEXT.meta).text_color(t.muted).child(text);
    const rest = [...plain(open.filter((r) => !r.blocking).map((r) => this.reviewEl(t, r))), ...yours.map(rowOf)];
    const titled = n > 0 && rest.length > 0;
    const list = [
      ...(titled ? plain([section("Blocking")]) : []),
      // FORK(review-items): a review item the session can't go on without is a card on top.
      ...plain(open.filter((r) => r.blocking).map((r) => this.reviewCard(t, r))),
      ...plain(this.relayEls(t, relay)),
      ...plain(waiting.map((r) => this.rowEl(t, r))),
      ...blocking.map(rowOf),
      ...(lines.length > 0 ? plain([this.recap(t, recap, lines)]) : []),
      ...(titled ? plain([section("For you")]) : []),
      ...rest,
      ...(later.length > 0 ? plain([this.laterEl(t, later)]) : []),
      ...(this.later ? later.map(rowOf) : []),
    ];
    // The open question's place in the list, for ask() to scroll to.
    this.askAt = this.asking ? list.findIndex((x) => x.key === this.asking.key) : -1;

    return placed(frame
      .child(header((known && relay.read) || total > 0 ? inboxLine(total, n) : ""))
      .when(total === 0 && !(known && relay.read), (el) => el.child(div().flex_none().text_color(t.muted).child(data ? "The asks could not be read." : "Reading the asks…")))
      .when(!relay.read, (el) => el.child(div().id("asks-relay-reading").flex_none().text_size(TEXT.meta).text_color(t.muted).child("Reading the relay's approvals…")))
      .child(v_flex().id("asks-rows").gap(4).flex_1().min_h(0).overflow_y_scrollbar().track_scroll(this.rowsAt)
        .children(list.map((x) => x.el))
        // FORK(review-items): what changed since the person looked: sent, changed, ended, expired.
        .when(changed.length > 0, (el) => el.child(section("Changed since you looked")).children(changed.map((r) => this.reviewEl(t, r)))))
      .children(notes.map((note, i) => div().id(`asks-note-${i}`).flex_none().text_size(TEXT.meta).text_color(t.muted).child(note))));
  }

  // A relay approval, as the app's own card, named by id and nothing else.
  approval(a) {
    return div().id(`asks-apr-${a.id}`).w_full().min_w(0).flex_none().my(4).child(approvalCard(a.id));
  }

  // Asks the needs-you copy to open the relay's page for a form's session.
  formAct(f) {
    return f.session ? { label: "Fill in", click: () => { this.closePanel(); run(`astrolabe-needs-you.form:${f.session}`); } } : { label: "Fill in", why: "The relay named no session for this form." };
  }

  // The relay's part of the list: each approval as its card; each form as a row whose Fill in asks the background needs-you copy to open the relay's
  // page for that session (it checks the session against the file it read); a line when the
  // relay's file won't parse.
  relayEls(t, relay) {
    const out = [];
    for (const a of relay.approvals) out.push(this.approval(a));
    for (const f of relay.forms) {
      const row = { key: `form-${f.id}`, label: "Form", title: f.title, detail: "the relay's form" };
      out.push(this.rowEl(t, row, this.formAct(f)));
    }
    // Counted as one waiting item, so it is a row with a verb: Read again asks the needs-you copy
    // to read the file now.
    if (relay.unreadable) {
      const row = { key: "relay-unreadable", label: "Relay", title: "The relay's state could not be read", detail: "an approval may be waiting that is not listed here" };
      out.push(this.rowEl(t, row, { label: "Read again", click: () => run("astrolabe-needs-you.refresh", {}) }));
    }
    return out;
  }

  // A button's outline: the tray's fill is lighter than the dock's, so there it takes the stronger one.
  edge(t) {
    return this.tray ? t.input ?? t.border : t.border;
  }

  // A row's verb (Review, Fill in, Answer): a neutral outline, 12/500, radius 6. Gold is kept for
  // needs-you marks; the native approval card draws its own Review, so a list of verbs reads calm.
  button(t, id, label, click) {
    return h_flex().id(id).flex_none().h(28).px(12).rounded(RADIUS.control).items_center().border_1().border_color(this.edge(t))
      .text_color(t.foreground).text_size(TEXT.meta).font_medium().cursor_pointer()
      .hover(lift(t)).active(sink).on_click(click).child(label);
  }

  // A secondary action (See result, Show all): a quiet outline.
  quietButton(t, id, label, click) {
    return h_flex().id(id).flex_none().h(28).px(12).rounded(RADIUS.control).items_center().border_1().border_color(this.edge(t))
      .text_color(t.muted).text_size(TEXT.meta).font_medium().cursor_pointer()
      .hover(lift(t)).active(sink).on_click(click).child(label);
  }

  // What can wait, on one line.
  laterEl(t, later) {
    return h_flex().id("asks-later").flex_none().py(8).px(12).gap(12).items_center()
      .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(t.muted).child(laterLine(later)))
      .child(this.quietButton(t, "asks-later-show", this.later ? "Hide" : "Show", (_e, cx) => { this.later = !this.later; cx.notify(); }));
  }

  // One row of the inbox, drawn flat over a hairline, not as a card inside the panel's card.
  // It holds the kind, the ask as a title over who asked and where, and one verb. Every row has a verb (CAM-2797); one that can't act here is drawn
  // quiet with why. `verb`: { label, click } or { label, why }, else rowVerb's for the row.
  // The dock is narrow, so the kind stacks over the words and the title keeps its width.
  // `plain`: inside a card that draws its own fill.
  rowEl(t, r, verb = null, plain = false) {
    const act = verb ?? this.rowAction(r);
    const words = v_flex().flex_1().min_w(0).gap(2)
      .child(div().text_size(TEXT.meta).text_color(t.dim).truncate().child(r.label))
      .child(div().min_w(0).font_medium().whitespace_normal().child(r.title))
      .when(Boolean(r.detail), (el) => el.child(div().min_w(0).truncate().text_size(TEXT.meta).text_color(t.dim).child(r.detail)));
    const id = `asks-open-${r.key}`;
    return h_flex().id(`asks-${r.key}`).flex_none().gap(12).items_center().py(12).px(12).rounded(RADIUS.card)
      .when(!plain, (el) => el.bg(fill(t)))
      .child(words)
      .child(act.click ? this.button(t, id, act.label, act.click) : this.quiet(t, id, act.label, act.why));
  }

  // FORK(ask-answer): a desk question. Answer opens it in place: the asker's steps and links, a box,
  // and only the answers the ask takes. One is open at a time; its draft stays while the panel is up.
  askEl(t, r) {
    const sent = this.answeredNow(r.key);
    if (sent) return this.rowEl(t, { ...r, detail: sent.said }, { label: "Answered", why: "forgectl has it. The row leaves at the next read." });
    if (this.asking?.key !== r.key) return this.rowEl(t, r, { label: rowVerb(r), click: (_e, cx) => this.ask(r, cx) });
    return v_flex().id(`ask-${r.key}`).flex_none().rounded(RADIUS.card).bg(fill(t))
      .child(this.rowEl(t, r, { label: "Close", click: (_e, cx) => this.ask(null, cx) }, true))
      .child(div().px(12).pb(12).min_w(0).child(this.askBody(t, r)));
  }

  // What was answered here, until forgectl's next read shows it: { at, said }, else null.
  answeredNow(key) {
    const sent = this.answeredAsks?.get(key);
    return sent && Date.now() - sent.at < ANSWERED_HOLD_MS ? sent : null;
  }

  // The open question's body, or its reading line until it is read.
  askBody(t, r) {
    const a = this.asking?.key === r.key ? this.asking : null;
    const v = a?.view;
    const body = v_flex().id(`ask-body-${r.key}`).min_w(0).gap(12);
    if (!v) {
      body.child(a?.why
        ? v_flex().id("ask-failed").gap(8).child(div().child(a.why.title))
          .when(Boolean(a.why.said), (el) => el.child(div().text_size(TEXT.meta).text_color(t.muted).child(a.why.said)))
          .child(h_flex().gap(8).child(this.button(t, "ask-again", "Try again", (_e, cx) => this.ask(r, cx, true))).child(this.askDesk(t)))
        : div().text_color(t.muted).child("Reading the question…"));
    } else {
      const who = [v.from ? `from ${v.from}` : "", v.at ? `asked ${ageLabel(Date.now() - v.at)}${Date.now() - v.at < 60000 ? "" : " ago"}` : ""].filter(Boolean).join(" · ");
      body
        .when(Boolean(who), (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(who)))
        .when(Boolean(v.steps), (el) => el.child(div().id("ask-steps").min_w(0).text_color(t.muted)
          .child(TextView.markdown(`ask-md-${v.id}`, v.steps).raw_html(false).selectable(true)
            .on_link_click((url, cx) => { if (this.asking !== a) return; a.pendingLink = askLinkConfirm(url); cx.notify(); }))))
        .when(Boolean(a.pendingLink), (el) => el.child(h_flex().id("ask-link-confirm").px(8).py(4).gap(8).items_center().rounded(RADIUS.control).bg(t.background)
          .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(t.muted).child(a.pendingLink.prompt))
          .child(this.button(t, "ask-link-open", "Open", (_e, cx) => {
            if (this.asking !== a || !a.pendingLink) return;
            const target = a.pendingLink;
            a.pendingLink = null;
            cx.notify();
            run("browser.open", { url: target.url, place: "tab" });
          }))
          .child(this.quietButton(t, "ask-link-cancel", "Cancel", (_e, cx) => {
            if (this.asking !== a) return;
            a.pendingLink = null;
            cx.notify();
          }))))
        .when(v.links.length > 0, (el) => el.child(h_flex().gap(8).flex_wrap().children(v.links.map((l, i) =>
          this.quietButton(t, `ask-link-${i}`, l.label && l.label !== l.host ? `${l.label} · ${l.host}` : l.host, () => run("browser.open", { url: l.url, place: "tab" }))))))
        .child(this.answerEl(t, r, a, v));
    }
    return body;
  }

  // The answers the ask takes: the box with Send, Done, Snooze a week.
  answerEl(t, r, a, v) {
    if (!v.open) return div().id("ask-closed").text_color(t.muted).child(`It is ${v.state || "closed"} now, so it takes no answer.`);
    // An older forgectl can't record an answer from the app as the person's: say so before they type.
    if (this.canAnswer === false) return v_flex().id("ask-old").gap(8)
      .child(div().text_color(t.muted).child("Your forgectl is too old to take an answer here. Answer it on the desk, or update forgectl."))
      .child(h_flex().child(this.askDesk(t)));
    const act = (id, label, kind, value) => (a.busy ? this.quiet(t, id, label, "The answer is being sent.") : this.button(t, id, label, (_e, cx) => this.answer(r, kind, value, cx)));
    const send = (_e, cx) => this.sendTyped(r, cx);
    const hint = answerHint(v.allow);
    return v_flex().id("ask-answer").gap(8)
      .when(Boolean(hint), (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(hint)).child(h_flex().gap(8).items_center()
        .child(Input.new(a.box).flex_1().min_w(0).h(32).px(8).rounded(RADIUS.control).border(1).border_color(t.input ?? t.border).focus((s) => s.border_color(t.ring ?? t.accent)).bg(t.background).text_size(TEXT.body).text_color(t.foreground))
        .child(a.busy ? this.quiet(t, "ask-send", "Sending…", "The answer is being sent.") : this.tray ? this.tray.button(t, "ask-send", "Send", send, "main") : this.button(t, "ask-send", "Send", send))))
      .child(h_flex().gap(8).items_center()
        .when(v.allow.has("done"), (el) => el.child(act("ask-done", "Done", "done")))
        .when(v.allow.has("snooze"), (el) => el.child(act("ask-snooze", "Snooze a week", "snooze", "7d"))))
      .when(Boolean(a.said), (el) => el.child(div().id("ask-said").text_size(TEXT.meta).text_color(t.ansi1 ?? t.foreground).child(a.said)));
  }

  askDesk(t) {
    const tab = deskTab(spaces(), ASKS_TAB);
    return tab ? this.quietButton(t, "ask-desk", "Open the desk", () => { this.closePanel(); run("tab.new", tab); })
      : this.quiet(t, "ask-desk", "Open the desk", "Open a space on this computer first: the desk runs here.");
  }

  // Opens a question in its row and reads it, or closes the open one (`r` null). `focus`: false when
  // nobody clicked it, so the box doesn't take the keys.
  ask(r, cx, again = false, focus = true) {
    const was = this.asking;
    this.drafts ??= new Map();
    if (was) this.drafts.set(was.key, was.box.value());
    if (!r || (was?.key === r.key && !again)) { this.asking = null; cx.notify(); return; }
    const a = { key: r.key, view: null, why: null, busy: false, said: null, pendingLink: null,
      box: InputState.new({ value: this.drafts.get(r.key) ?? "", placeholder: "Your answer" }) };
    a.box.on("submit", (_e, cx) => this.sendTyped(r, cx));
    this.asking = a;
    cx.notify();
    cx.spawn(async (cx) => {
      try {
        const [read, ready] = await Promise.all([
          exec("forgectl", ["desk", "asks", r.open.id, "--json"], { timeout: STATUS_TIMEOUT_MS }),
          this.canAnswer === true ? true : askAnswerReady().catch(() => false),
        ]);
        this.canAnswer = ready === true;
        let parsed = null;
        try { parsed = read.code === 0 ? JSON.parse(read.stdout) : null; } catch { parsed = null; }
        a.view = parsed ? askView(parsed, r.open.id) : null;
        if (!a.view) a.why = { title: "The question could not be read.", said: forgectlError(read) };
      } catch {
        a.why = { title: "forgectl did not answer.", said: "It isn't installed where Astrolabe looks, or it took too long." };
      }
      if (this.asking !== a) return;
      cx.notify();
      // Once it is drawn: the whole question in view, and, since the person clicked Answer, the box takes the keys.
      cx.timer.after(60, () => {
        if (this.asking !== a) return;
        const at = this.tray ? this.tray.rows.find((x) => x.key === a.key)?.i ?? -1 : this.askAt;
        if (at >= 0) this.rowsAt.scroll_to_item(at);
        if (focus && a.view?.open && this.canAnswer && answerHint(a.view.allow)) a.box.focus();
      });
    });
  }

  sendTyped(r, cx) {
    const a = this.asking;
    if (a?.key !== r.key || !a.view || a.busy) return;
    const typed = typedAnswer(a.box.value(), a.view.allow);
    if (typed) return this.answer(r, typed.kind, typed.value, cx);
    if (!a.box.value().trim()) return;
    a.said = "This question takes a link that starts with http:// or https://.";
    cx.notify();
  }

  // Answers the question on screen, once. The typed text stays until forgectl says it has it.
  answer(r, kind, value, cx) {
    const a = this.asking;
    if (a?.key !== r.key || !a.view?.open || a.busy || !a.view.allow.has(kind)) return;
    a.busy = true;
    a.said = null;
    cx.notify();
    cx.spawn(async (cx) => {
      let done;
      try {
        done = answerResult(await (value === undefined ? askAnswer(a.view.id, kind) : askAnswer(a.view.id, kind, value)), a.view.id);
      } catch (e) {
        done = { ok: false, why: clean(String(e?.message ?? e), 200) || "forgectl did not answer." };
      }
      a.busy = false;
      if (done.ok) {
        this.answeredAsks ??= new Map();
        const said = kind === "snooze" ? "Snoozed for a week" : kind === "done" ? "Marked done" : "Answer sent";
        this.answeredAsks.set(r.key, { at: Date.now(), said: done.unheard ? `${said}. Its agent could not be told right away.` : said });
        this.drafts?.delete(r.key);
        // The tray drops the row at once, so what it would have said is a notice.
        if (this.tray && done.unheard) notify({ title: "Needs you", body: `${said}. Its agent could not be told right away.`, level: "warning" });
        if (this.asking === a) {
          this.asking = null;
          this.tray?.handle.focus(); // the box goes with its row; the arrow keys go on from here
        }
        run("astrolabe-asks.refresh", {});
      } else {
        a.said = `Not sent: ${done.why}`;
        if (this.asking !== a) notify({ title: "Needs you", body: `The answer was not sent: ${done.why}`, level: "warning" });
      }
      cx.notify();
    });
  }

  // FORK(review-items): a review item the session waits on, as a card over the list: kind, title,
  // who and how long, then its verb and, for a plan or a risk call, Approve.
  reviewCard(t, r) {
    const age = r.at ? ageLabel(Date.now() - r.at) : "";
    return v_flex().id(`asks-${r.key}`).flex_none().gap(8).p(12).rounded(RADIUS.card).bg(fill(t)).border_1().border_color(r.clearing ? t.border : t.accent + "40")
      .child(h_flex().gap(8).items_center()
        .child(div().flex_none().text_size(TEXT.meta).text_color(r.clearing ? t.muted : t.accent).child(r.label))
        .child(div().flex_1().min_w(0).truncate().font_medium().text_color(r.clearing ? t.muted : t.foreground).child(r.title))
        .when(Boolean(age) && !r.clearing, (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.muted).child(`blocking · ${age}`))))
      .child(div().min_w(0).truncate().text_size(TEXT.meta).text_color(t.dim).child(r.detail))
      .when(Boolean(r.clearing), (el) => el.child(this.reviewCleared(t, r)))
      .when(!r.clearing, (el) => el.child(h_flex().gap(8).items_center()
        .child(this.reviewVerbEl(t, r))
        .when(canApprove(r), (el) => el.child(this.reviewApprove(t, r)))
        .child(div().flex_1())
        .when(canClear(r), (el) => el.child(this.reviewClear(t, r)))));
  }

  // FORK(review-items): a review item as a row: waiting ones take their verb; changed ones are dimmed
  // with a chip saying what happened, and Clear wherever the item still allows it.
  reviewEl(t, r) {
    const done = r.state !== "open" || Boolean(r.clearing);
    const words = v_flex().flex_1().min_w(0).gap(2)
      .child(div().text_size(TEXT.meta).text_color(t.dim).truncate().child(r.label))
      .child(div().min_w(0).font_medium().truncate().text_color(done ? t.muted : t.foreground).child(r.title))
      .child(div().min_w(0).truncate().text_size(TEXT.meta).text_color(t.dim).child(r.detail));
    const chip = r.clearing ? null : REVIEW_CHIPS[r.state];
    return h_flex().id(`asks-${r.key}`).flex_none().gap(12).items_center().py(12).px(12).rounded(RADIUS.card).bg(fill(t))
      .child(words)
      .when(Boolean(chip), (el) => el.child(div().flex_none().px(8).rounded(RADIUS.pill).border_1().border_color(t.border).text_size(TEXT.meta).text_color(t.muted).child(chip)))
      .when(Boolean(r.clearing), (el) => el.child(this.reviewCleared(t, r)))
      .when(!r.clearing && (r.state === "open" || r.state === "superseded"), (el) => el.child(this.reviewVerbEl(t, r)))
      .when(!r.clearing && canClear(r), (el) => el.child(this.reviewClear(t, r)));
  }

  // Opens the item: a handoff resumes (an answer); anything else opens its file in the Doc pane
  // beside the session's agent, where notes go to that agent.
  reviewVerbEl(t, r) {
    const id = `asks-open-${r.key}`, act = this.reviewAct(r);
    return act.click ? this.button(t, id, act.label, act.click) : this.quiet(t, id, act.label, act.why);
  }

  // The verb itself, { label, click } or { label, why } while it can't act.
  reviewAct(r) {
    const label = r.state === "superseded" ? "Review" : reviewVerb(r);
    if (r.review.kind === "handoff" && r.state === "open") {
      return this.answering?.has(r.key) ? { label, why: "The answer is being written." } : { label, click: (_e, cx) => this.answerReview(r, { choice: "resume" }, cx) };
    }
    return r.review.file ? { label, click: () => this.openReview(r) } : { label, why: "The item names no file to open." };
  }

  approveAct(r) {
    return this.answering?.has(r.key) ? { label: "Sending…", why: "The answer is being written." }
      : { label: "Approve", tip: "Approves the plan as it is in its file now. Notes go from the Doc pane.", click: (_e, cx) => this.answerReview(r, { choice: "approve" }, cx) };
  }

  reviewApprove(t, r) {
    const id = `asks-approve-${r.key}`, act = this.approveAct(r);
    if (!act.click) return this.quiet(t, id, act.label, act.why);
    return h_flex().id(id).flex_none().h(28).px(12).rounded(RADIUS.control).items_center().bg(t.accent)
      .text_color(t.accent_foreground ?? t.background).text_size(TEXT.meta).font_medium().cursor_pointer()
      .tooltip(act.tip)
      .hover(lift(t)).active(sink).on_click(act.click).child(act.label);
  }

  // The background needs-you copy waits 8 s, then tells the session: until then Undo takes it back.
  reviewClear(t, r) {
    return this.busyButton(t, `asks-clear-${r.key}`, "Clear", r, () => run(`astrolabe-needs-you.clear:${r.key}`, {}));
  }

  reviewCleared(t, r) {
    return h_flex().flex_none().h(28).gap(12).items_center()
      .child(div().flex_none().text_size(TEXT.meta).text_color(t.muted).child("Cleared"))
      .when(r.clearing === "undo", (el) => el.child(this.button(t, `asks-undo-${r.key}`, "Undo", () => run(`astrolabe-needs-you.keep:${r.key}`, {}))));
  }

  // A button that writes an answer: quiet while one is being written for the row.
  busyButton(t, id, label, r, click) {
    if (this.answering?.has(r.key)) return this.quiet(t, id, label, "The answer is being written.");
    return this.quietButton(t, id, label, click);
  }

  openReview(r) {
    const v = r.review;
    const a = v.terminal ? agents().find((x) => x.address === v.terminal) : null;
    this.closePanel();
    // A slate opens in the Decisions pane, which answers it with reviewAnswer.
    if (v.kind === "slate") return run("pane.split", { direction: "right", ...(a?.pane ? { pane: a.pane } : {}), mod: "decisions", props: { review_dir: v.dir, review_id: v.id, review_waiting: v.waiting !== false } });
    // untrusted: the Doc pane draws it with images and raw HTML off (docs/fork/review-items.md).
    run("pane.split", { direction: "right", ...(a?.pane ? { pane: a.pane } : {}), mod: "astrolabe-doc", props: { file: v.file, untrusted: true, review_dir: v.dir, review_id: v.id, ...(a ? { agent: v.terminal } : {}) } });
  }

  // The rows this panel answered, until the background copy's read shows them answered or the
  // SENT_HOLD_MS passes: drawn as Sent, so a second click can't answer again.
  answered() {
    const now = Date.now();
    this.sent ??= new Map();
    for (const [key, a] of this.sent) if (now - a.at > SENT_HOLD_MS) this.sent.delete(key);
    return new Set(this.sent.keys());
  }

  // Writes response.json (create-only, docs/fork/review-items.md). An answer is bound
  // to the file's hash read now: if the file changed after it was raised, the app refuses it.
  answerReview(r, fields, cx) {
    const v = r.review;
    this.answering ??= new Set();
    this.sent ??= new Map();
    if (this.answering.has(r.key) || this.sent.has(r.key)) return;
    this.answering.add(r.key);
    cx.notify();
    cx.spawn(async (cx) => {
      try {
        const { sha } = await reviewFile(v.dir, v.id);
        await reviewAnswer(v.dir, v.id, "response", fields, { waiting: v.waiting, sha });
        this.sent.set(r.key, { at: Date.now() });
      } catch (e) {
        const why = clean(String(e?.message ?? e), 160) || "the app refused it";
        notify({ title: "Needs you", body: `The answer was not sent: ${why}`, level: "warning" });
      } finally {
        this.answering.delete(r.key);
        run("astrolabe-needs-you.refresh", {});
        cx.notify();
      }
    });
  }

  // A forgectl row's or a waiting agent's verb, and what it does.
  rowAction(r) {
    const label = rowVerb(r);
    if (r?.open?.kind === "desk" && !deskTab(spaces())) return { label, why: "Open a space on this computer first: the desk runs here." };
    if (r?.kind === "agent" && !r.open) return { label, why: "This agent has no pane to go to." };
    if (r?.open?.kind === "pane") {
      // Only an agent that is still here: the count may be a tick old. Focus only.
      const o = r.open;
      return { label, click: () => {
        this.closePanel();
        if (o.pane && agents().some((a) => a.pane === o.pane)) run("pane.focus", { pane: o.pane });
        else if (o.terminal && agents().some((a) => a.address === o.terminal)) run("pane.focus", { terminal: o.terminal });
      } };
    }
    return { label, click: () => { this.closePanel(); openRow(r); } };
  }

  // Since you left: a card with a faint gold outline above the list; each line has its own verb.
  recap(t, recap, lines) {
    const spend = spendShown(recap.spend);
    const label = `${awayLabel(recap.leftAt, recap.backAt)}${spend !== null ? ` · spent $${spend.toFixed(2)}` : ""}`;
    const dotColor = { blocked: t.accent, done: t.done ?? t.ansi2, working: t.accent, gone: t.blocked };
    return v_flex().flex_none().my(4).gap(8).px(16).py(12).rounded(RADIUS.card).bg(t.surface).border_1().border_color(faintAccent(t))
      .child(h_flex().items_center().gap(8)
        .child(div().flex_1().text_size(TEXT.meta).text_color(t.muted).child(label))
        .child(div().id("asks-read").text_size(TEXT.meta).text_color(t.muted).cursor_pointer().on_click(() => setShared(RECAP, null)).child("Mark as read")))
      .children(lines.map((l) => h_flex().id(`asks-recap-${l.address}`).gap(12).items_center()
        .child(div().size(8).rounded(RADIUS.pill).flex_none().bg(dotColor[l.status] ?? t.border))
        .child(h_flex().flex_1().min_w(0).gap(8)
          .child(div().min_w(0).truncate().font_medium().child(l.name))
          .child(div().flex_1().min_w(0).truncate().text_color(t.muted).child(l.text))
          .when(Boolean(l.wait), (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.muted).child(l.wait))))
        .when(Boolean(l.pane) && Boolean(l.go), (el) => el.child(this.quietButton(t, `asks-go-${l.address}`, l.go, () => {
          this.closePanel();
          // Only a pane an agent is in now: a pane named in an old recap may be gone or reused.
          if (agents().some((a) => a.pane === l.pane)) run("pane.focus", { pane: l.pane });
        })))));
  }

  mascot(t, mono) {
    const layer = (lines, color) => v_flex().children(lines.map((s, i) => div().id(`sp-${color}-${i}`).h(26).whitespace_nowrap().text_color(color).child(s.replace(/ /g, " "))));
    return div().relative().font_family(mono).text_size(TEXT.title).line_height("26px")
      .child(layer(MASCOT_BODY, t.accent))
      .child(div().absolute().top_0().left_0().child(layer(MASCOT_SCARF, t.ansi5)));
  }
}
