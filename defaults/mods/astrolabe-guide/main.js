// FORK(astrolabe-actions): the Interaction guide: every shared part in every state, drawn by the
// parts themselves (actions.js, tokens.js), so it can't fall behind them. The three buttons at the
// top really run. The rules in words are in docs/fork/interactions.md.

import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { theme } from "herdr";
import { action, commands, load, failure, plain } from "astrolabe/actions.js";
import { TEXT, RADIUS, quiet } from "astrolabe/tokens.js";

const RECAP = { id: "guide-recap", label: "Recap", doing: "Recapping", done: "Recapped", limit: 600_000, stopped: "Nothing was saved.", run: async () => {} };
const READ = { id: "guide-read", doing: "Reading the tracker", limit: 60_000, failed: "The tracker didn't answer.", run: async () => {} };
const RAW = "gh: could not connect to api.github.com\nexit code 1";

// A part held in one state. `ago`: how long its run has been going. The part is kept between draws,
// so its Details opens.
const held = new Map();
function posed(make, spec, id, state, ago = 0, more = {}) {
  if (!held.has(id)) held.set(id, make({ ...spec, id: `guide-${id}` }));
  return Object.assign(held.get(id), { state, at: null, now: { at: Date.now() - ago, args: [], commands: new Set(), remote: 0 } }, more);
}

const SECTIONS = [
  { title: "Buttons that do work", hint: "For anything that runs a command, calls Claude or talks to GitHub.", cells: [
    ["Ready", "Says the verb.", (t) => posed(action, RECAP, "ready", "ready").view(t)],
    ["Main button", "The one thing a pane is for. Gold still only means it needs you.", (t) => posed(action, { ...RECAP, label: "Send" }, "main", "ready").view(t, { primary: true })],
    ["Pressed", "The first 0.3 s. It's locked, so a double click can't start two.", (t) => posed(action, RECAP, "pressed", "working").view(t)],
    ["Working", "Same height, so nothing jumps. Only this action is locked.", (t) => posed(action, RECAP, "working", "working", 1_000).view(t)],
    ["Working for a while", "After 5 s, the time shows it's alive.", (t) => posed(action, RECAP, "slow", "working", 42_000).view(t)],
    ["Stopping", "Until the command has really ended.", (t) => posed(action, RECAP, "stopping", "stopping", 43_000).view(t)],
    ["Stopped", "Says what did or didn't happen.", (t) => posed(action, RECAP, "stopped", "stopped").view(t)],
    ["Done", "Two seconds, then Ready again. No toast if the result is on screen.", (t) => posed(action, RECAP, "done", "done").view(t)],
    ["Failed", "One plain sentence. The raw output is behind Details, with Copy.", (t) => posed(action, RECAP, "failed", "failed", 0, { error: { says: "Claude didn't answer.", details: RAW } }).view(t)],
    ["Not available", "The reason is written out, never just “Busy”.", (t) => posed(action, { ...RECAP, label: "Merge" }, "off", "ready").view(t, { why: "Checks are still running" })],
  ] },
  { title: "Panes that load", hint: "The first load, and every refresh after it.", cells: [
    ["Loading", "After 0.3 s, so a quick load doesn't flicker.", (t) => posed(load, READ, "loading", "working", 1_000).pane(t)],
    ["Slow", "The time, then a way out.", (t) => posed(load, READ, "loading-slow", "working", 12_000).pane(t)],
    ["Empty", "Says why, and gives one next step.", (t) => quiet(div, t, { id: "guide-empty", title: "No tasks are ready", hint: "Tasks marked Ready in the tracker show here.", action: { label: "Open tracker", onClick() {} } })],
    ["Nothing matches", "A filter is hiding things. That isn't the same as empty.", (t) => quiet(div, t, { id: "guide-none", title: "Nothing is in review", action: { label: "Show all 14", onClick() {} } })],
    ["Failed", "Always has Try again.", (t) => posed(load, READ, "load-failed", "failed", 0, { error: { says: READ.failed, details: RAW } }).pane(t)],
    ["Out of date", "The old rows stay. A failed refresh never empties a list.", (t) => v_flex().w_full().px(8).gap(8).text_size(TEXT.body)
      .child("Retry backoff").child("Relay reconnect").child(posed(load, READ, "stale", "failed", 0, { at: Date.now() - 125_000, error: { says: READ.failed, details: "" } }).stale(t))],
  ] },
  { title: "Taking things away", hint: "Do it at once and offer Undo, instead of asking first.", cells: [
    ["Can be put back", "Undo stays for 20 s. The sidebar's foot can keep it 10 min more. When it sends something out, the send waits 8 s.", (t) => h_flex().gap(12).items_center().text_size(TEXT.meta)
      .child(div().text_color(t.muted).child("Cleared")).child(plain(t, "guide-undo", "Undo", () => {}))],
    ["Can't be put back", "Ask in place, name the thing, and put the verb on both buttons. The yes goes where the first button was.", (t) => v_flex().gap(8).items_center().text_size(TEXT.body)
      .child("End auth-fix? Its shell closes.").child(h_flex().gap(8).child(plain(t, "guide-keep", "Keep it", () => {}, true)).child(plain(t, "guide-end", "End it", () => {})))],
  ] },
];

export default class Guide extends View {
  init(_props, cx) {
    commands(cx); // Tab and ⌘. reach it from the start
    const live = (id, label, run) => action({ ...RECAP, id: `guide-try-${id}`, label, limit: 20_000, run });
    this.tries = [
      live("works", "It works", (go) => go.cx.sleep(2_000)),
      live("fails", "It fails", async (go) => { await go.cx.sleep(1_000); throw failure("Claude didn't answer.", RAW); }),
      live("hangs", "It never answers", async (go) => { for (;;) { await go.cx.sleep(200); go.check(); } }),
    ];
  }

  render() {
    const t = theme();
    const grid = () => div().flex().flex_wrap().gap(12);
    const cell = (name, words, part) => v_flex().w(268).max_w_full().gap(4)
      .child(v_flex().h(176).p(8).justify_center().items_center().rounded(RADIUS.card).border_1().border_color(t.border).child(part))
      .child(div().text_size(TEXT.body).font_medium().child(name))
      .child(div().text_size(TEXT.meta).text_color(t.dim).child(words));
    const head = (title, hint) => v_flex().gap(4)
      .child(div().text_size(TEXT.title).font_semibold().child(title))
      .child(div().text_size(TEXT.meta).text_color(t.dim).child(hint));
    return v_flex().id("astrolabe-guide").size_full().min_h(0).bg(t.background).text_color(t.foreground).overflow_y_scrollbar()
      .child(v_flex().p(24).gap(24)
        .child(v_flex().gap(12).child(head("Interaction guide", "Every action you can start, you can follow, stop and repeat. These three run for real; the last one stops itself after 20 seconds."))
          .child(grid().items_start().gap(24).children(this.tries.map((a) => a.view(t)))))
        .children(SECTIONS.map((s) => v_flex().gap(12).child(head(s.title, s.hint)).child(grid().children(s.cells.map(([name, words, part]) => cell(name, words, part(t))))))));
  }
}
