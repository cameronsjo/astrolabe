// FORK(astrolabe-cost): the cost feed and the Cost pane (CAM-2386). Two kinds of copy:
// - the background copy (src/window/fork_mods.rs, on every layout) keeps today's spend in shared
//   "astrolabe.cost.ledger", warns once when the rate-limit pace or the daily line is crossed, and
//   takes astrolabe-cost.open (the tab row's cost chip and the palette send it);
// - the pane (props {"view":"pane"}) draws spend today against the daily line, the rate-limit
//   pace with its reset time, the fullest context and one row per session.
// The tab row's chip (astrolabe-tabs) and the pane header's context chip (sheet-pane) read the
// same labels through their copies of cost.js. Limits warn; nothing here stops or slows an agent.
//
// FORK(spend): the labels are the live figure; the history under them (#443) comes from
// the spend ledger Herdr keeps from agents' transcripts (src/fork/spend.rs). The background copy
// has it scanned and bumps shared "astrolabe.cost.history"; the pane asks for sums and draws them.

import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { agents, checking, focused, nextCommand, notify, panes, props, run, setShared, settings, shared, spendHistory, spendScan, terminals, theme } from "herdr";
import {
  DASH, LEDGER_KEY, LINE_KEY, PACE_WARN, WINDOW_MS, advance, clock, contextOf, dailyLine, money, pace, paceStep, percent,
  runsOutAt, sameLedger, sessionToday, spentToday, spentYesterday,
} from "astrolabe/cost.js";
import { commands } from "astrolabe/actions.js";
import { COST_CUTS, costLook, costPad, quietRow } from "./costlook.js";
import { BY, HISTORY_KEY, PROGRESS_MS, RANGES, SCAN_MS, SCAN_SOON_MS, SCAN_START_MS, historyNote, historyRow, missingNote, readingNote, transcripts } from "./history.js";
import { look } from "astrolabe/parts.js";
import { headRow, paneName } from "astrolabe/toolbar.js";
import { TEXT, RADIUS, lift, sink, widthFits } from "astrolabe/tokens.js";

export const PANE_NAME = "Usage";
// Spend and pace move slowly; the background copy is never drawn, so it polls.
const TICK_MS = 5000;
const PANE_MS = 30000;
// The narrowest a summary tile gets (px) before the row wraps.
const TILE_MIN = 180;

// Which copy this is: "background" (fork_mods.rs passes background: true), else "pane".
const roleOf = (p) => (p?.background === true ? "background" : "pane");

// The Cost pane in this tab, if one is open.
export const openCostPane = (all, tab) => all.find((p) => p.mod === "astrolabe-cost" && p.tab === tab) ?? null;

// A terminal's address as `parent` names it: bare on this computer, `machine/t3` elsewhere.
const bare = (address) => String(address ?? "").replace(/^[^/]*\//, "");

// One row per session: the agents that are not another agent's helper, with their helper count.
export function sessions(agentList, terminalList, ledger, now) {
  const all = Array.isArray(terminalList) ? terminalList : [];
  const byAddress = new Map();
  const helperCounts = new Map();
  for (const t of all) {
    if (!t) continue;
    byAddress.set(t.address, t);
    if (t.parent) helperCounts.set(t.parent, (helperCounts.get(t.parent) ?? 0) + 1);
  }
  const helpers = (address) => {
    const b = bare(address);
    const exact = helperCounts.get(address) ?? 0;
    return b === address ? exact : exact + (helperCounts.get(b) ?? 0);
  };
  return (Array.isArray(agentList) ? agentList : [])
    .filter((a) => a && !byAddress.get(a.address)?.parent)
    .map((a) => {
      const t = byAddress.get(a.address);
      return {
        address: a.address,
        pane: a.pane ?? null,
        space: a.space ?? null,
        name: a.pane_name || t?.name || a.tab_name || a.program?.name || a.address,
        harness: a.program?.name ?? DASH,
        context: contextOf(t),
        spend: sessionToday(ledger, a.address, now),
        helpers: helpers(a.address),
      };
    });
}

// The rows with a number first, and the line for the rest: most agents report nothing, and a row of
// dashes for each says it many times. `all`: the person asked to see them.
export function quietLine(rows, all) {
  const says = rows.filter((r) => r.context !== null || r.spend !== null);
  const n = rows.length - says.length;
  if (!n) return { rows, words: null };
  const who = says.length ? (n === 1 ? "The other agent reports" : "The other agents report") : n === 1 ? "Your agent reports" : "Your agents report";
  return { rows: all ? [...says, ...rows.filter((r) => !says.includes(r))] : says, words: `${who} no usage`, label: `${all ? "Hide" : "Show"} ${n === 1 ? "it" : "them"}` };
}

// The warnings a tick should post: the pace past PACE_WARN at most once per step in each
// five-hour stretch of the clock (epoch-aligned, so a long stretch at 80% that crosses one toasts
// once more) (not per reported window: any process can set the labels, and a
// new reset time each tick must not mean a toast each tick), spend past the daily line once per
// day. `sent` is the set of keys already posted (kept by the caller).
export function warnings(limit, spend, line, day, sent, now) {
  const out = [];
  const step = paceStep(limit?.pct);
  if (step > 0) {
    const key = `pace:${step}:${Math.floor(now / WINDOW_MS)}`;
    if (!sent.has(key)) out.push({ key, title: `Rate limit at ${percent(limit.pct)}`, body: `This window resets at ${clock(limit.reset)}. Agents keep running.` });
  }
  if (line !== null && spend !== null && spend >= line) {
    const key = `line:${day}`;
    if (!sent.has(key)) out.push({ key, title: `Spend today passed ${money(line)}`, body: `${money(spend)} so far. Agents keep running.` });
  }
  return out;
}

export default class Cost extends View {
  init(_props, cx) {
    this.role = roleOf(props());
    this.sent = new Set();
    if (this.role === "pane") {
      const line = dailyLine(shared(LINE_KEY));
      this.line = InputState.new({ value: line === null ? "" : String(line), placeholder: "none" });
      // Empty clears the line; text that isn't a sum keeps the saved one and shows it again.
      const save = () => {
        const text = this.line.value().trim().replace(/^\$/, "");
        if (text === "") return setShared(LINE_KEY, null);
        const n = dailyLine(text);
        if (n !== null) return setShared(LINE_KEY, n);
        const saved = dailyLine(shared(LINE_KEY));
        this.line.set_value(saved === null ? "" : String(saved));
      };
      this.line.on("submit", save);
      this.line.on("focus", (_e, cx) => { this.typing = true; cx.notify(); });
      this.line.on("blur", (_e, cx) => { this.typing = false; save(); cx.notify(); });
      this.range = "7d";
      this.by = "project";
      this.history = null; // the last sums, dimmed while those for another choice load
      this.shown = null; // the { range, by } they are for
      this.historyError = null;
      this.asked = null; // what those sums are for
      this.asks = 0;
    }
    if (checking()) return;
    // The pane redraws as time passes, not only when a value changes: the window tells the time.
    // The history's ranges end now, so its sums are asked for again too.
    if (this.role === "pane") commands(cx); // Tab reaches its buttons from the start
    if (this.role === "pane") {
      return void cx.timer.every(PANE_MS, (cx) => { this.asked = null; cx.notify(); });
    }
    cx.spawn(async (cx) => {
      for (;;) {
        const c = String(await nextCommand()).split(":")[0];
        if (c === "open") this.openPane(cx);
      }
    });
    this.tick();
    cx.timer.every(TICK_MS, () => this.tick());
    cx.spawn((cx) => this.scan(cx));
  }

  // The background copy's scan of agents' transcripts, for as long as the app runs.
  async scan(cx) {
    let wait = SCAN_START_MS;
    // The pane hears of new turns, of a backlog's progress now and then, and of its end.
    let reading = true, told = 0;
    for (;;) {
      await cx.sleep(wait);
      wait = SCAN_MS;
      try {
        const { added, behind } = await spendScan(transcripts(terminals()));
        const now = Date.now();
        if (behind ? now - told >= PROGRESS_MS : added > 0 || reading) {
          setShared(HISTORY_KEY, now);
          told = now;
        }
        reading = behind;
        if (behind) wait = SCAN_SOON_MS;
      } catch (e) {
        console.log(`astrolabe-cost: ${e?.message ?? e}`);
      }
    }
  }

  // Asks for the shown range and grouping once per change of either, or of the ledger.
  load(cx) {
    const want = `${this.range} ${this.by} ${shared(HISTORY_KEY) ?? ""}`;
    if (this.asked === want) return;
    this.asked = want;
    const ask = ++this.asks;
    const query = { range: this.range, by: this.by };
    cx.spawn(async (cx) => {
      let history = null, error = null;
      try { history = await spendHistory(query); } catch (e) { error = String(e?.message ?? e); }
      if (this.asks !== ask) return; // a later ask is on its way
      // Sums for another choice never stay beside a failed ask.
      if (history || this.shown?.range !== query.range || this.shown?.by !== query.by) [this.history, this.shown] = [history, query];
      this.historyError = error;
      cx.notify();
    });
  }

  // The background copy's tick: move the ledger on, publish it when it changed, warn.
  tick() {
    const now = Date.now();
    const all = terminals();
    const before = shared(LEDGER_KEY);
    const ledger = advance(before, all, now);
    if (!sameLedger(ledger, before)) setShared(LEDGER_KEY, ledger);
    // A day's keys are enough: the set never outgrows a few entries.
    if (this.sent.size > 32) this.sent.clear();
    for (const w of warnings(pace(all, now), spentToday(ledger), dailyLine(shared(LINE_KEY)), ledger.day, this.sent, now)) {
      this.sent.add(w.key);
      notify({ title: w.title, body: w.body, level: "warning", action: { name: "astrolabe-cost.open" } });
    }
  }

  // Focuses this tab's Cost pane, else splits one beside the focused pane and names it.
  openPane(cx) {
    const all = panes();
    const open = openCostPane(all, focused()?.tab);
    if (open) return run("pane.focus", { pane: open.pane });
    const before = new Set(all.map((p) => p.pane));
    run("pane.split", { direction: "right", mod: "astrolabe-cost", props: { view: "pane" } });
    let tries = 0;
    const name = (cx) => {
      const made = panes().find((p) => p.mod === "astrolabe-cost" && !before.has(p.pane));
      if (made) return run("pane.rename", { pane: made.pane, name: PANE_NAME });
      if (++tries < 10) cx.timer.after(100, name);
    };
    cx.timer.after(0, name);
  }

  render(cx) {
    if (this.role === "background") return div();
    this.load(cx);
    const t = theme();
    const now = Date.now();
    const all = terminals();
    const ledger = shared(LEDGER_KEY);
    const spend = spentToday(ledger, now);
    const line = dailyLine(shared(LINE_KEY));
    const limit = pace(all, now);
    const out = runsOutAt(limit, now);
    const running = sessions(agents(), all, ledger, now);
    const fullest = running.filter((r) => r.context !== null).sort((a, b) => b.context - a.context)[0] ?? null;
    const yesterday = spentYesterday(ledger, now);

    // Fullest context first under the look: that is the agent to look at.
    const list = quietLine(look(t) ? [...running].sort((a, b) => (b.context ?? -1) - (a.context ?? -1)) : running, this.all);
    const rows = list.rows;
    const quiet = list.words && { words: list.words, label: list.label, press: (cx) => { this.all = !this.all; cx.notify(); } };
    const top = headRow(t, "cost-title").children(paneName(t, PANE_NAME, spend === null ? "No spend reported" : `${money(spend)} today`));

    if (look(t)) {
      const width = (this.width ?? 720) / (settings().zoom || 1);
      const fits = widthFits(width, COST_CUTS, this.fits);
      if (this.width) this.fits = fits; // a guess before the first layout is no answer to hold to
      return v_flex().size_full().on_size_change(({ width }, cx) => { if (width !== this.width) { this.width = width; cx.notify(); } })
        .child(top).child(costLook(t, { width, fits, now, limit, rows, quiet, spend, yesterday, line, input: Input.new(this.line).h(22).bg(t.background).text_color(t.foreground), typing: this.typing, colors: shared("space.colors"), go: (pane) => run("pane.focus", { pane }), history: this.drawHistory(t, costPad(fits)) }));
    }

    const warn = (pct) => (pct !== null && pct >= PACE_WARN ? t.blocked : t.accent);
    const track = (id, pct, color, h = 10) => div().id(id).w_full().h(h).rounded(h / 2).bg(t.raised)
      .when(pct !== null, (el) => el.child(div().h(h).rounded(h / 2).bg(color).w(`${Math.max(0, Math.min(100, pct))}%`)));
    // A tile never gets narrower than its words: in a narrow pane the tiles wrap to rows.
    const tile = (id, label, big, note, bar) => v_flex().id(id).flex_1().flex_basis(TILE_MIN).min_w(TILE_MIN).p(16).gap(8).rounded(RADIUS.card).border(1).border_color(t.border)
      .child(div().text_color(t.dim).child(label))
      .child(div().id(`${id}-big`).text_size(TEXT.display).font_semibold().child(big))
      .child(note)
      .child(bar);
    const note = (text) => div().text_size(TEXT.meta).text_color(t.dim).child(text);

    const linePct = line !== null && spend !== null ? (spend / line) * 100 : null;
    const spendTile = tile("cost-spend", "Spend today", money(spend),
      h_flex().gap(8).items_center().flex_wrap().text_size(TEXT.meta).text_color(t.dim)
        .child("Daily line $")
        .child(Input.new(this.line).w(64).h(22).px(8).rounded(RADIUS.control).border(1).border_color(t.input).focus((s) => s.border_color(t.ring)).bg(t.background).text_color(t.foreground))
        .child(yesterday === null ? "" : `Yesterday ${money(yesterday)}.`),
      track("cost-spend-bar", linePct, warn(linePct)));
    const harness = limit?.terminal?.program?.name;
    const paceTile = tile("cost-pace", harness ? `Rate-limit pace · ${harness}` : "Rate-limit pace", percent(limit?.pct),
      note(limit ? `Of this window. Resets ${clock(limit.reset)}.${out ? ` At this pace you run out at ${clock(out)}.` : ""}` : "No harness reports a rate limit."),
      track("cost-pace-bar", limit?.pct ?? null, warn(limit?.pct ?? null)));
    const contextTile = tile("cost-context", "Fullest context", percent(fullest?.context),
      note(fullest ? `${fullest.name} · ${fullest.harness}` : "No harness reports context."),
      track("cost-context-bar", fullest?.context ?? null, warn(fullest?.context ?? null)));

    const grid = (el) => el.px(16).py(12).gap(16).items_center().border_b(1).border_color(t.border);
    // Cells give way before the Context bar does: each may shrink to half its width, cut with an ellipsis.
    const cell = (w, child) => div().w(w).min_w(w / 2).flex_shrink(1).truncate().child(child);
    const head = grid(h_flex().id("cost-head").border_t(1).text_size(TEXT.meta).text_color(t.dim))
      .child(cell(140, "Session")).child(cell(110, "Harness")).child(div().flex_1().min_w(60).truncate().child("Context used")).child(cell(90, "Today")).child(cell(90, "Helpers"));
    const row = (r) => grid(h_flex().id(`cost-row-${r.address}`))
      .when(Boolean(r.pane), (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click(() => run("pane.focus", { pane: r.pane })))
      .child(div().id(`cost-name-${r.address}`).w(140).min_w(70).flex_shrink(1).truncate().font_semibold().text_color(t.foreground).child(r.name))
      .child(cell(110, r.harness))
      .child(h_flex().flex_1().min_w(0).gap(12).items_center()
        .child(r.context === null ? div().text_color(t.dim).child(DASH) : track(`cost-ctx-${r.address}`, r.context, warn(r.context)))
        .when(r.context !== null, (el) => el.child(div().w(36).flex_none().child(percent(r.context)))))
      .child(cell(90, money(r.spend)))
      .child(cell(90, String(r.helpers)));

    const page = v_flex().id("cost-pane").flex_1().min_h(0).overflow_y_scrollbar()
      .child(h_flex().id("cost-tiles").flex_wrap().gap(12).p(16).child(spendTile).child(paceTile).child(contextTile))
      .child(head)
      .children(rows.map(row))
      .children(quiet ? [quietRow(t, quiet).px(16)] : [])
      .when(rows.length === 0 && !quiet, (el) => el.child(div().id("cost-empty").px(16).py(12).text_color(t.dim).child("No sessions running.")))
      .child(this.drawHistory(t, 16));
    return v_flex().size_full().bg(t.background).text_size(TEXT.body).text_color(t.foreground).child(top).child(page);
  }

  // The history: a range, a grouping, and a row per group. Cache reads have a column of their own.
  //   side: the space at its left and right.
  drawHistory(t, side) {
    const h = this.history;
    const grid = (el) => el.px(side).py(side > 16 ? 8 : 12).items_center().border_b(1).border_color(t.border);
    const cell = (w, child) => div().w(w).min_w(w / 2).flex_shrink(1).truncate().child(child);
    const pick = (field, [key, label]) => {
      const on = this[field] === key;
      return div().id(`cost-${field}-${key}`).px(8).py(4).rounded(RADIUS.control).text_size(TEXT.meta)
        .text_color(on ? t.foreground : t.dim).when(on, (el) => el.bg(t.selected))
        .when(!on, (el) => el.cursor_pointer().hover((s) => s.bg(t.raised)).active(sink).on_click((_e, cx) => { this[field] = key; cx.notify(); }))
        .child(label);
    };
    // Words and widths that fit half a window: two cut-off "Cache…" headings read the same.
    const line = (id, name, r) => grid(h_flex().id(id)).gap(8)
      .child(div().flex_1().min_w(70).truncate().child(name))
      .child(cell(44, r.turns)).child(cell(56, r.input)).child(cell(56, r.output)).child(cell(56, r.cacheRead)).child(cell(64, r.cacheWrite)).child(cell(80, r.cost));
    const words = { turns: "Turns", input: "New in", output: "Out", cacheRead: "Cached", cacheWrite: "To cache", cost: "Cost" };
    const groups = Array.isArray(h?.groups) ? h.groups : [];
    const old = h !== null && (this.shown.range !== this.range || this.shown.by !== this.by);
    return v_flex().id("cost-history").w_full().flex_none()
      .child(h_flex().px(side).pt(24).pb(8).gap(16).items_center().flex_wrap()
        .child(div().font_semibold().child("History"))
        .child(h_flex().gap(4).children(RANGES.map((o) => pick("range", o))))
        .child(h_flex().gap(4).children(BY.map((o) => pick("by", o)))))
      .when(Boolean(this.historyError), (el) => el.child(div().id("cost-history-error").px(side).py(8).text_size(TEXT.meta).text_color(t.blocked).child(this.historyError)))
      .when(Boolean(readingNote(h)), (el) => el.child(div().id("cost-history-reading").px(side).py(8).text_size(TEXT.meta).text_color(t.foreground).child(readingNote(h))))
      .when(Boolean(missingNote(h)), (el) => el.child(div().id("cost-history-missing").px(side).py(8).text_size(TEXT.meta).text_color(t.foreground).child(missingNote(h))))
      .when(groups.length > 0, (el) => el.child(v_flex().id("cost-history-table").when(old, (b) => b.opacity(0.5))
        .child(line("cost-history-head", BY.find(([k]) => k === this.shown.by)[1], words).text_size(TEXT.meta).text_color(t.dim))
        .children(groups.map((g) => line(`cost-history-${g.key}`, g.label, historyRow(g))))
        .child(line("cost-history-total", readingNote(h) ? "Total so far" : "Total", historyRow(h.total)).font_semibold())
        .child(div().id("cost-history-note").px(side).py(8).text_size(TEXT.meta).text_color(t.dim).child(historyNote(h)))))
      .when(h !== null && groups.length === 0, (el) => el.child(div().id("cost-history-empty").px(side).py(12).text_color(t.dim).child(readingNote(h) ? "No turns read in this range yet." : "No turns recorded in this range.")));
  }
}
