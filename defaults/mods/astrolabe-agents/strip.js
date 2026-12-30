// FORK(sidebar-strip): the collapsed sidebar. A mark for each agent that is doing something, under its
// project's color; the idle ones are a count. Pointing at a mark says its name and what it is doing.
// main.js decides which agents there are and what a click does; this file only picks words and draws.

import { div, image, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { TEXT, RADIUS, tall, lift, liftText, sink, dim, dimMore } from "astrolabe/tokens.js";
import { dash } from "astrolabe/parts.js";
import { named } from "astrolabe/card.js";

// The strip's width (px): a 36 px button with 8 px at each side.
export const STRIP_W = 52;
const WIDE = 36;

// The most idle agents a count's card names.
const NAMES = 6;

// Whether an agent has its own mark: everything but an idle one, unless it is the agent shown now or
// one with a helper that works or needs you (`status` is what its mark says).
export const marked = (status, shown) => status !== "idle" || shown;

// What an agent is doing, for its card. `status`: what its mark says. why: reasonOf's word. time: how
// long, or "". steps: its planned steps, or undefined.
export function doing(a, status, { why = null, time = "", steps = null } = {}) {
  const at = (words) => [words, time].filter(Boolean).join(", ");
  if (status === "blocked" && a.status !== "blocked") return "A helper needs you";
  if (status === "blocked") {
    // By the app's own reason: a line the agent wrote is shown as it is, never as one of these.
    const asks = { permission: "Waits for your approval", question: "Asks you a question", auth: "Needs you to sign in", error: "Stopped on an error" };
    return at(asks[a.reason] ?? why ?? "Needs you");
  }
  if (status === "crashed") return "Stopped unexpectedly";
  if (status === "working" && a.status === "idle") return "A helper is working";
  if (status === "working" && a.stalled) return at("Stalled");
  if (status === "working" && Array.isArray(steps) && steps.length > 1) {
    const done = steps.filter((s) => s.state === "done").length;
    return `Working, step ${Math.min(done + 1, steps.length)} of ${steps.length}`;
  }
  if (status === "working") return at("Working");
  if (status === "done") return at("Finished");
  return "Idle";
}

// A project in one line: "1 needs you, 2 working, 1 finished". statuses: what its agents' marks say.
export function summary(statuses) {
  const n = (...of) => statuses.filter((s) => of.includes(s)).length;
  const needs = n("blocked"), stopped = n("crashed"), working = n("working"), done = n("done");
  return [
    needs && `${needs} ${needs === 1 ? "needs" : "need"} you`,
    stopped && `${stopped} stopped`,
    working && `${working} working`,
    done && `${done} finished`,
  ].filter(Boolean).join(", ") || "Nothing running";
}

// A name for a card (a session's, a project's): control and format (bidi, zero-width) characters become spaces, and a
// long one is cut, since a card has no other limit on what a name holds.
export function brief(name) {
  const s = String(name ?? "").slice(0, 400).replace(/[\p{Cc}\p{Cf}]/gu, " ").replace(/\s+/g, " ").trim();
  const chars = Array.from(s);
  return chars.length > 48 ? `${chars.slice(0, 47).join("").trimEnd()}…` : s;
}

// The idle agents' names for their count's card, the first few and how many more.
export const listed = (names) => (names.length > NAMES ? `${names.slice(0, NAMES).join(", ")} and ${names.length - NAMES} more` : names.join(", "));

const button = (id, label, act) => div().id(id).flex().flex_none().items_center().justify_center().rounded(RADIUS.control)
  .cursor_pointer().accessibility_label(label).on_click(act);

// The head: the sidebar button (where the row above it holds the window's buttons and has no room), Home
// and Search.
export function stripHead(t, { expand, home, search, keys }) {
  const glyph = (id, icon, label, act) => button(id, label, act).size(32).text_color(t.dim).hover(liftText(t)).active(sink).child(svg(`mods/workspace-chrome/${icon}.svg`).size(16).flex_none());
  return v_flex().id("strip-head").flex_none().items_center().pb(4)
    .when(Boolean(expand), (el) => el.child(named(t, "strip-expand", glyph("strip-expand", "sidebar", "Expand sidebar", expand), "Expand sidebar", keys?.sidebar ?? "")))
    .child(named(t, "strip-home", button("strip-home", "Home", home).size(32).hover(dim).active(dimMore).child(image("mods/astrolabe-agents/logo.svg").w(24).h(24)), "Home", "What needs you, and what is running"))
    .child(named(t, "strip-search", glyph("strip-search", "search", "Search or run", search), "Search or run", keys?.palette ?? ""));
}

// A project's part of the strip.
//   p: { id, name, color, letter, agents: [{ a, shown, name, line, mark, open }], idle: [name], sum, open }
//   name: with the folder and machine that tell it from others.
//   letter: its square with a letter, on a layout that marks spaces so, in place of the dash.
//   expand: opens the sidebar, where the idle ones are.
export function stripProject(t, p, expand) {
  return v_flex().id(`strip-${p.id}`).flex_none().items_center().gap(2).pt(12)
    .child(named(t, `strip-proj-${p.id}`, button(`strip-proj-${p.id}`, p.name, p.open).w(WIDE).h(tall(16)).hover(lift(t)).active(sink).child(p.letter ?? dash(p.color)), p.name, p.sum))
    .children(p.agents.map(({ a, shown, name, line, mark, open }) => named(t, `ag-${a.address}`,
      button(`ag-${a.address}`, `${name}, ${line}`, open).w(WIDE).h(tall(28)).when(shown, (el) => el.bg(t.selected)).hover(lift(t)).active(sink).child(mark),
      name, `${line} · ${p.name}`)))
    .when(p.idle.length > 0, (el) => el.child(named(t, `strip-idle-${p.id}`,
      button(`strip-idle-${p.id}`, `${p.idle.length} idle in ${p.name}`, expand).w(WIDE).h(tall(24)).text_size(TEXT.meta).text_color(t.dim).hover(liftText(t)).active(sink).child(`+${p.idle.length}`),
      `${p.idle.length} idle`, listed(p.idle))));
}

// The plain terminals with no agent's row to stand under, as a count. shown: one of them is in front.
export function stripTerminals(t, n, shown, expand) {
  return h_flex().flex_none().justify_center().py(4).child(named(t, "strip-terminals",
    button("strip-terminals", `${n} terminal${n === 1 ? "" : "s"}`, expand).w(WIDE).h(tall(32)).gap(2).text_size(TEXT.meta).text_color(t.dim).when(shown, (el) => el.bg(t.selected)).hover(liftText(t)).active(sink)
      .child(svg("mods/workspace-chrome/terminal.svg").size(14).flex_none()).child(String(n)),
    `${n} terminal${n === 1 ? "" : "s"}`, "Not tied to an agent. Opens the sidebar."));
}
