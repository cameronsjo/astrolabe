// FORK(browser, move): what the fork adds to upstream's sheet-pane header, reached from
// sheet-pane/main.js by marked seams (the sheet-tabs/fork-needs-you.js pattern), so an
// upstream change to main.js meets five short lines, not this code.
//   browserBar(p)              the browser bar for a pane with no terminal (a browser pane)
//   browserHead(view, t, p, cx) a browser pane's header: the bar, then split, zoom and close on hover;
//                              on the astrolabe layout two rows, the page tabs and then the bar
//   moveButton(t, pane, terminal) a terminal pane's move button: opens the move-pane dialog
//   netPill(t, p)              FORK(astrolabe-net): an agent pane's network pill (a list of zero or one), astrolabe layout only
//   workingMark(t)             FORK(astrolabe-still): a working agent's mark; still on the astrolabe layout
//   sessionName(p)             FORK(astrolabe-head): an agent pane's session name on the astrolabe layout, else null;
//                              a fork mod pane with no name of its own reads as the mod's title there, not its id
//   hoverButtons()             FORK(astrolabe-head): false on the astrolabe layout (no hover buttons there)
//   lookDraws(t, p)            FORK(astrolabe-parts): the theme names the look's colors, so headMark draws the status
//   headMark(t, p)             FORK(astrolabe-parts): that status, from the shared parts (a list of zero or one)
//   headSteps(t, p, width)     FORK(astrolabe-steps): the agent's step line (a list of zero or one)
//   headSized(view, width, cx) FORK(astrolabe-steps): notes the header's width, and redraws when it names more or fewer steps
//   takeOver(t, p)             FORK(astrolabe-head): a browser pane's Take over (a list of zero or one)
// Icons stay in mods/pane/, where the bar and the old pane header have always loaded them.

import { div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { props, run, openOverlay, layout, panes, terminals, spaces, browsers, shared, settings } from "herdr";
import BrowserBar from "./browser.js";
import { look, namedSteps, needsPill, spaceHue, statusMark, stepLine } from "./parts.js";

// A browser pane has no terminal. A mod pane has none either; it never shows the bar.
export function browserBar(p, cx) {
  return (props() ?? p)?.terminal == null ? new BrowserBar(cx) : null;
}

/** What a header keeps free at its end, px, `bare` with nothing there. On the astrolabe layout the
 *  window draws the fill button there when the tab has other panes (src/window/fork_fill.rs), with
 *  the count while the pane fills the tab, and at the end of two rows (`rows`) the grip beside it
 *  (src/window/pane_drag.rs). */
export function endRoom(p, bare, rows = false) {
  if (!stillMarks() || panes().filter((o) => o.tab === p.tab).length < 2) return bare;
  return p.zoomed ? 92 : rows && p.movable ? 76 : 42;
}

// The astrolabe layout's: two rows, what is open and then the bar. The window gives it the height
// (`HEAD_ROWS` in src/window/fork_browser.rs: 36 and 40 px) and puts the grip at the end of the first row.
function browserRows(view, t, p, cx) {
  const { pane } = p;
  const b = (browsers() ?? []).find((x) => x.browser === p.browser);
  return v_flex()
    .id(`pane-head-${pane}`)
    .size_full()
    .bg(t.background)
    .on_click(() => run("pane.focus", { pane }))
    .child(h_flex().id(`pane-tabs-${pane}`).h(36).flex_none().pl(8).pr(endRoom(p, 8, true)).gap(4).items_center().bg(t.chrome ?? t.surface)
      .child(view.bar.strip.render(t, p.pages ?? [], [view.bar.newPage(t, pane, b)].filter(Boolean)))
      .children(takeOver(t, p))) // FORK(astrolabe-head)
    .child(h_flex().id(`pane-tools-${pane}`).flex_1().min_h(0).px(8).items_center().text_size(12.5).border_b_1().border_color(t.border)
      .child(view.bar.render(t, p, cx, true)));
}

// A browser pane's header: the bar takes the place of the icon, name and folder.
export function browserHead(view, t, p, cx) {
  if (stillMarks()) return browserRows(view, t, p, cx);
  const pane = p.pane;
  return h_flex()
    .id(`pane-head-${pane}`)
    .size_full()
    .px(14)
    .gap(8)
    .items_center()
    .bg(t.background)
    .text_size(12.5)
    .on_hover((hovered, cx) => { view.hovered = hovered; cx.notify(); })
    .on_click(() => run("pane.focus", { pane }))
    .child(view.bar.render(t, p, cx, false, hoverButtons() && !view.hovered ? 4 * (20 + 8) : 0)) // the four below, with their gaps
    .children(takeOver(t, p)) // FORK(astrolabe-head)
    .when(view.hovered && hoverButtons(), el => el
      .child(view.button(t, `ph-r-${pane}`, "split-right", "pane.split", { direction: "right", pane }))
      .child(view.button(t, `ph-d-${pane}`, "split-down", "pane.split", { direction: "down", pane }))
      .child(view.button(t, `ph-z-${pane}`, p.zoomed ? "unzoom" : "zoom", "pane.zoom", { pane }))
      .child(view.button(t, `ph-x-${pane}`, "close", "pane.close", { pane })));
}

// Opens the move-pane dialog on this pane's terminal.
export function moveButton(t, pane, terminal) {
  return div()
    .id(`ph-m-${pane}`)
    .p(3)
    .rounded(4)
    .text_color(t.dim)
    .hover((s) => s.bg(t.hover).text_color(t.foreground))
    .on_click((_e, cx) => {
      cx.stop_propagation();
      openOverlay({ mod: "move-pane", kind: "dialog", width: 520, height: 420, props: { target: { pane, terminal } } });
    })
    .child(svg("mods/pane/move.svg").size(14));
}

// FORK(astrolabe-net): the network pill (CAM-2607, CAM-2397). It replaces the status row's
// one window-wide pill. Words for each posture the relay can name; anything else, a missing
// value included, reads "Net: unknown" and is styled as neither safe nor open, never as Off.
// The same table is astrolabe-status's formatNetworkPosture (a mod can't import another's code): change both.
export function netLabel(posture, allowCount = 0) {
  switch (posture) {
    case "off": return { label: "Net: Off", tone: "muted" };
    case "pkg_mgrs": return { label: "Net: Pkg Mgrs", tone: "accent" };
    case "allowlist": return { label: `Net: Allowlist (${allowCount})`, tone: "accent" };
    case "all": return { label: "Net: All", tone: "blocked" };
    default: return { label: "Net: unknown", tone: "unknown" };
  }
}

// Only agent panes on the astrolabe layout (the layout whose terminal menu is astrolabe-menu,
// as new-menu checks it) get a pill; shells, browsers, mod panes and other layouts get none.
export function showsNet(p, shown) {
  return shown?.terminal_menu === "astrolabe-menu" && Boolean(p?.terminal) && p?.program?.agent === true;
}

// The relay gives no posture for any pane yet: its sessions all read unknown (astrolabe#19),
// and a pane can't be matched to a relay session from a mod, which sees a browser's host only.
// So the pill reads "Net: unknown" until the app records which pane shows which session.
// A list of zero or one element, for children(): a pane with no pill adds nothing.
export function netPill(t, p) {
  if (!showsNet(p, layout())) return [];
  const n = netLabel(null);
  const color = n.tone === "blocked" ? t.blocked : n.tone === "accent" ? t.accent : n.tone === "muted" ? t.muted : t.dim;
  return [h_flex()
    .id(`ph-net-${p.pane}`)
    .flex_none()
    .h(20)
    .px(7)
    .gap(5)
    .items_center()
    .rounded(4)
    .when(n.tone === "unknown", (el) => el.border_1().border_color(t.border))
    .when(n.tone !== "unknown", (el) => el.bg(t.surface))
    .text_size(11)
    .font_medium()
    .text_color(color)
    .child(svg("mods/pane/globe.svg").size(11))
    .child(n.label)];
}

// FORK(astrolabe-still): nothing turns on the astrolabe layout (CAM-2542): a working agent's mark is
// a still dot there, as the sidebar's is. Other layouts keep upstream's spinner.
export function stillMarks(shown = layout()) {
  return shown?.terminal_menu === "astrolabe-menu";
}

export function workingMark(t) {
  return stillMarks()
    // A short bar, not a dot: a program-colored header gives working and done one ink.
    ? div().id("ph-working").w(12).h(5).flex_none().rounded(3).bg(t.working)
    : svg("mods/workspace-chrome/spinner.svg").size(12).flex_none().text_color(t.working).spin(900);
}

// FORK(astrolabe-parts): a theme that names the look's own colors has its header marks drawn by the
// shared parts: a filled "Needs you", a check when done, and the working mark in the project's hue;
// no program icon. A program that paints its own background keeps upstream's header, whose ink is
// picked to read on that background.
export const lookDraws = (t, p) => !p?.program_background && look(t) !== null;

export function headMark(t, p) {
  if (!lookDraws(t, p)) return [];
  if (p.status === "blocked") return [needsPill(t)];
  if (p.status === "done") return [statusMark(t, { status: "done" })];
  if (p.status !== "working") return [];
  return [workingMark({ ...t, working: paneHue(t, p) ?? t.working })];
}

// The hue of the project a pane's tab is in.
function paneHue(t, p) {
  const space = (spaces() ?? []).find((sp) => (sp?.tabs ?? []).some((tab) => tab?.id === p.tab));
  return spaceHue(t, space?.id, shared("space.colors"));
}

// FORK(astrolabe-steps): the steps the pane's agent planned, which astrolabe-agents reads into
// shared "astrolabe.steps" (its steps.js). Only on the layout with that sidebar: elsewhere nothing
// keeps the list fresh. The short line shares the free room with the folder, three parts to one up
// to its own width, so neither pushes the other out.
// `width`: the header's in window px, once measured. With room for two steps or more they are named
// under their marks, ahead of the folder; a narrower pane gets the short line and the name of the
// one it is on.
const STEP_ROOM = 76, HEAD_REST = 300, MOST_STEPS = 5;
const stepsRoom = (width) => Math.min(MOST_STEPS, Math.max(0, Math.floor(((width ?? 0) / (settings()?.zoom || 1) - HEAD_REST) / STEP_ROOM)));

export function headSized(view, width, cx) {
  const before = stepsRoom(view.headWidth);
  view.headWidth = width;
  if (stepsRoom(width) !== before) cx.notify();
}

export function headSteps(t, p, width) {
  if (!p?.terminal || !stillMarks() || !lookDraws(t, p)) return [];
  const steps = shared("astrolabe.steps")?.[p.terminal], room = stepsRoom(width);
  const drawn = { hue: p.status === "idle" ? null : paneHue(t, p), waiting: p.status === "blocked" };
  const named = room >= 2 ? namedSteps(t, steps, room, drawn) : null;
  if (named) return [named.id(`ph-steps-${p.pane}`).w(Math.min(room, steps.length) * 88).flex_shrink(1)];
  const line = stepLine(t, steps, { ...drawn, words: true });
  return line ? [line.id(`ph-steps-${p.pane}`).flex_grow(3).flex_basis(0).overflow_hidden()] : [];
}

// FORK(astrolabe-head): the pane header as the design draws it (CAM-2609), astrolabe layout only.
//
// An agent pane reads its session's name, not its program's: the name someone gave the pane,
// else the name its terminal was started with (`hc run --name`), else its tab's name when
// someone named the tab (a tab is named from its first task, CAM-2382), else its branch. Null
// when none is set, and on other layouts: the header then names it as upstream does. Shells,
// browsers and mod panes keep upstream's name.
// A mod pane's header otherwise shows the mod's id ("astrolabe-doc"). The words of the tab-row chips
// (astrolabe-tabs/toggles.js), except the queue, which reads as its mod.json title.
const MOD_TITLES = { "astrolabe-doc": "Doc", "astrolabe-diff": "Diff", "astrolabe-queue": "Work queue", "astrolabe-timeline": "Timeline", "astrolabe-studio": "Studio", files: "Files" };

export function sessionName(p, shown = layout(), all = terminals, list = spaces) {
  if (!stillMarks(shown)) return null;
  if (!p?.terminal && typeof p?.mod === "string" && Object.hasOwn(MOD_TITLES, p.mod) && !p.name) return MOD_TITLES[p.mod];
  if (!p?.terminal || p?.program?.agent !== true) return null;
  const clean = (v) => {
    // Fillers (Hangul, braille blank) draw as nothing but are neither control nor format characters.
    const s = typeof v === "string" ? v.replace(/[\p{Cc}\p{Cf}\u115F\u1160\u3164\uFFA0\u2800]/gu, " ").replace(/\s+/g, " ").trim() : "";
    return s || null;
  };
  // Look the terminal and tab up only when the pane has no name of its own.
  const tabName = () => {
    const tab = (list() ?? []).flatMap((sp) => sp?.tabs ?? []).find((x) => x?.id === p.tab);
    return tab?.named ? clean(tab.name) : null;
  };
  return clean(p.name)
    ?? clean((all() ?? []).find((x) => x?.address === p.terminal)?.name)
    ?? tabName()
    ?? clean(p.branch);
}

// No hover buttons on the astrolabe layout: split, zoom and close have keys, and move is in the
// pane's right-click menu (decision: a control with a key or a palette entry gets no button).
export function hoverButtons(shown = layout()) {
  return !stillMarks(shown);
}

// Take over: on the astrolabe layout, a browser pane an agent may drive gets one button that
// turns agent access off (browser.agent_access on: false), the same act as the agent bar's
// Stop agent. Nothing here turns access on: only the person, in the app's own dialog, can.
export function takeOver(t, p, shown = layout(), list = browsers) {
  if (!stillMarks(shown) || !p?.browser) return [];
  const b = (list() ?? []).find((x) => x?.browser === p.browser);
  if (b?.agent_access !== true) return [];
  return [div()
    .id(`ph-take-${p.pane}`)
    .flex_none()
    .h(22)
    .px(8)
    .flex()
    .items_center()
    .rounded(4)
    .border_1()
    .border_color(t.accent)
    .text_size(11)
    .font_medium()
    .text_color(t.accent)
    .cursor_pointer()
    .hover((s) => s.bg(t.hover))
    .tooltip("Stop the agent driving this page and use it yourself")
    .on_click((_e, cx) => {
      cx.stop_propagation();
      run("browser.agent_access", { browser: p.browser, on: false });
    })
    .child("Take over")];
}

// FORK(astrolabe-session): flip button between terminal and native Astrolabe session pane.
// Shown when the pane is an astrolabe-session mod pane or a terminal with an `astrolabe.session` label.
export function flipButton(t, p, all = terminals) {
  const isSession = p?.mod === "astrolabe-session";
  const hasRelaySession = Boolean(p?.terminal) && Boolean((all() ?? []).find((x) => x?.address === p.terminal)?.labels?.["astrolabe.session"]);
  if (!isSession && !hasRelaySession) return [];
  const words = lookDraws(t, p); // FORK(astrolabe-parts): the look says where it goes, in words
  return [div()
    .id(`ph-flip-${p.pane}`)
    .flex_none()
    .h(20)
    .px(6)
    .flex()
    .items_center()
    .rounded(4)
    .when(words, (el) => el.underline())
    .when(!words, (el) => el.border_1().border_color(t.border))
    .text_size(words ? 12 : 11)
    .text_color(t.dim)
    .cursor_pointer()
    .hover((s) => s.bg(t.hover).text_color(t.foreground))
    .tooltip(isSession ? "Flip to terminal" : "Flip to native session view")
    .on_click((_e, cx) => {
      cx.stop_propagation();
      run("session.flip", { pane: p.pane });
    })
    .child(words ? (isSession ? "Terminal view" : "Chat view") : "⇄")];
}
