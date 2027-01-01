// FORK(astrolabe-tabs): the astrolabe layout's tab row (CAM-2381). A whole clone of upstream's
// sheet-tabs/main.js (CLONED_FROM in scripts/fork-mods.test.ts), cut to tabs (the group's agent
// squares and its name) and extended with pane toggles at
// the right, then the cost chip (CAM-2386). Home stands first, as a tab with a ✕ (screens.js). On the space's tabs: a ✕ that asks first when something is running. No +, done dot, spinner, panel buttons or Needs you button: those stay in upstream's sheet-tabs for the main layout.
import { View, div, svg, Background, PathBuilder } from "gpui-kit";
import { Button, h_flex, Scrollbar, ScrollHandle } from "gpui-base";
import { spaces, panes, browsers, run, notify, openOverlay, theme, window, shared, setShared, layout, layoutOptions, settings, terminals, exec, hc, hasChildProcesses, home, appHome, readTextFile } from "herdr"; // the last three: FORK(astrolabe-studio)
import { SIDEBAR, DEFAULT_SIDEBAR_WIDTH, expanded, findNode, railWidth, sidebarMode, sidebarWidthKey, resizeSidebar, rememberWidth, toggleSidebar, hideSidebar, showSidebar } from "astrolabe/sidebar.js";
import { ICON_WIDTH, chipShown, costAction, costPane, lastTerminals, litToggles, lonePane, opened, openPanes, shownToggles, toggleAction } from "./toggles.js";
import { agentMarks, modName } from "./marks.js";
import { LEDGER_KEY, PACE_WARN, chipText, pace, spentToday } from "astrolabe/cost.js";
import { TEXT, RADIUS, lift, liftText, sink } from "astrolabe/tokens.js";
import { dash, look, spaceHue } from "astrolabe/parts.js"; // FORK(astrolabe-parts)
import { hostIo, opens, studio } from "astrolabe/studio.js"; // FORK(astrolabe-studio)
import { running } from "./idle.js";
import { idleTerminal, unused } from "astrolabe/blank.js"; // FORK(blank-shell)
import { SCREEN_ICON_WIDTH, SCREEN_WIDTH, screenTabs } from "./screens.js";


// The cost chip's room (CAM-2386): the 8 px gap, 16 px padding, the 44 px bar, an 8 px gap and
// "100% · $188" at 12.5 px (about 80 px).
const CHIP_WIDTH = 160;

// Less than the all-tabs button's narrowest width (4 px gap, 8 px padding each side, "2 tabs",
// 4 px gap, 12 px chevron: about 75 px). Counting this much of it back in when the button shows
// leaves a band where either state is stable, so the button can't blink at the edge.
const LIST_MARGIN = 32;

// Same as the agents mod: drops a status glyph, keeps a leading bracket or quote.
const clean = (s) => (s ?? "").replace(/^[^\p{L}\p{N}\p{Ps}\p{Pi}]+/u, "").replace(/^\[ [!.] \] /, "").trim();
const TAB_HEIGHT = 35;

// The fade over a clipped end of the tab row (CAM-2811), in the row's own color.
const FADE_WIDTH = 56;
// The all-tabs button's words.
const tabCount = (n) => (n === 1 ? "1 tab" : `${n} tabs`);
// Which ends of a scroll area hide content and get a fade: a tab cut at the left or the right
// edge. An end whose fade band would lie over the active tab (`active`: its start and end in
// content px, when known) gets none, so the fade never dims the tab you are on; scroll_to_item
// scrolls the least it can, which leaves the active tab flush against an edge.
function clippedEdges(offset, viewport, content, active = null) {
  if (!(viewport > 0) || !(content > viewport + 1)) return { left: false, right: false };
  const under = (from, to) => Boolean(active) && active.start < to && active.end > from;
  return {
    left: offset > 1 && !under(offset, offset + FADE_WIDTH),
    right: offset + viewport < content - 1 && !under(offset + viewport - FADE_WIDTH, offset + viewport),
  };
}
// Closes a tab where nothing runs. The tab is held; a shell nobody used goes without the notice.
async function closeIdle(tab) {
  const only = () => { const own = panes().filter((p) => p.tab === tab); return own.length === 1 ? own[0].terminal : null; };
  const id = only(), t = idleTerminal(terminals(), id);
  if (!t) return void run("tab.close", { id: tab });
  const fastKids = typeof hasChildProcesses === "function" ? hasChildProcesses(t.pid) : null;
  const [read, ps] = await Promise.all([
    hc(["read", id, "--lines", "2000"]).catch(() => null),
    typeof fastKids === "boolean" ? { code: 0, stdout: fastKids ? ` ${t.pid}\n` : "" } : exec("ps", ["-axo", "ppid="]).catch(() => null), // raw-exec: fallback when native child-pid probe is unavailable
  ]);
  // The read took a moment: something may have started there, or the tab may have gone.
  if (!panes().some((p) => p.tab === tab)) return;
  if (running(panes(), terminals(), tab)) return void run("tab.close", { id: tab });
  const blank = only() === id && idleTerminal(terminals(), id) !== null && unused(read, ps, t.pid);
  run("tab.close", blank ? { id: tab, quiet: true } : { id: tab });
}
// A color with its alpha set to zero: where the fade starts. Takes #rgb, #rrggbb or #rrggbbaa.
const clear = (hex) => (/^#[0-9a-f]{3}$/i.test(hex) ? `#${[...hex.slice(1)].map((c) => c + c).join("")}` : hex.slice(0, 7)) + "00";

// A tab Herdr named (unnamed, or after its program) follows its agent's live
// title, as the agents list does; a name the person gave stays. One with only mod panes takes `mod`, their name.
function label(tab, lead, mod) {
  const prog = lead?.program?.name;
  const base = tab.named ? tab.name : mod ?? prog ?? "Terminal";
  if (!lead?.program?.agent) return base;
  const live = clean(lead.title);
  // clean() would strip a path's leading ~ or /: test the title with only its status glyph gone.
  const path = /^[~/]|^[A-Za-z]:\\/.test((lead.title ?? "").replace(/^[^\p{L}\p{N}~/]+/u, ""));
  const telling = live && live !== lead.terminal && live !== prog && !path && !live.includes("@") && live.toLowerCase() !== lead.program.key;
  return (tab.name === prog || !tab.named) && telling ? live : base;
}

// Closing a tab ends what runs in it. With an agent, or any program but a shell at its prompt, the ✕
// asks first (the sidebar's End dialog); else it closes, and the app itself asks about a space's last tab.
const END_DIALOG = { width: 400, height: 260, modal: true }; // as astrolabe-tab-batch's

// Black or white text, whichever reads better on a program's background.
function inkOn(hex) {
  const lin = v => (v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  const [r, g, b] = [1, 3, 5].map(i => lin(parseInt(hex.slice(i, i + 2), 16)));
  const light = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return (light + 0.05) / 0.05 >= 1.05 / (light + 0.05) ? "#000000" : "#ffffff";
}

export default class Tabs extends View {
  init(_props, cx) {
    this.pressed = null;
    // Each tab's terminal pane focused last: a toggle pins its folder while a mod pane has focus.
    this.lastTerminal = new Map();
    this.studioPages = new Set(); this.studioOpening = null; this.studioAsking = false; // FORK(astrolabe-studio)
    this.scroll = ScrollHandle.new();
    this.swipe = { acc: 0, steps: 0, at: 0, last: 0 };
    this.overflow = false;
    // Which ends of the tab row hide a tab, from the last layout read (checkOverflow).
    this.edges = { left: false, right: false };
    // Each tab slot's width by tab id, from its size handler, in the scroll handle's px: where
    // the active tab sits in the row, so the fades can stay off it.
    this.slotWidths = new Map();
    this.order = [];
    // Whether the last render drew the all-tabs button: what the measured layout holds.
    this.drawn = false;
    // A closed trailing tab can shrink the tabs with no element changing size, so no size handler
    // fires; a scroll moves the tabs under the edges the same way. A task waits for render to see
    // the tab count change (or for a scroll), lets that frame lay out, and rechecks. It sleeps on a
    // promise in between: no timer runs while nothing changes.
    this.count = 0;
    this.wake = null;
    cx.spawn(async (cx) => {
      for (;;) {
        await new Promise((resolve) => { this.wake = resolve; });
        // Recheck until the count holds still across a frame's wait.
        for (let seen = -1; seen !== this.count; ) {
          seen = this.count;
          await cx.sleep(50);
          this.checkOverflow(this.count, cx);
        }
      }
    });
  }

  // Whether the tabs are wider than their scroll area, read after layout (a size change). While the
  // all-tabs button shows, the area is that much narrower: the tabs fit again only once they fit
  // without it, so the button doesn't flicker on and off at the edge. The allowance follows what
  // was laid out, not this.overflow, so several handlers reading one layout agree.
  // The same read says which ends hide a tab, for the fades.
  checkOverflow(count, cx) {
    const view = this.scroll.viewport_size().width, content = this.scroll.content_size().width;
    const room = view + (this.drawn ? LIST_MARGIN : 0);
    const overflow = count > 1 && content > room + 1;
    const edges = clippedEdges(this.scroll.offset().x, view, content, this.activeSpan());
    if (overflow !== this.overflow || edges.left !== this.edges.left || edges.right !== this.edges.right) {
      this.overflow = overflow;
      this.edges = edges;
      cx.notify();
    }
  }

  // The active tab's start and end in the row's content px: the slots before it laid end to end
  // (the row has no gap or padding), or null before every one of them has been measured.
  activeSpan() {
    const i = this.order.indexOf(this.selected);
    if (i < 0) return null;
    let start = 0;
    for (const id of this.order.slice(0, i)) {
      const width = this.slotWidths.get(id);
      if (width === undefined) return null;
      start += width;
    }
    const width = this.slotWidths.get(this.selected);
    return width === undefined ? null : { start, end: start + width };
  }

  syncSidebar(sidebar) {
    const previous = this.sidebarMode;
    const mode = this.sidebarMode = sidebarMode();
    if (!sidebar) return;

    const width = sidebar.size?.px ?? DEFAULT_SIDEBAR_WIDTH;
    // Only on a switch from rail, or while hidden: a visible sidebar being dragged narrow is the user's.
    if (mode === "hide" && !expanded(width) && (previous === "rail" || sidebar.hidden)) {
      if (previous === "rail" && !sidebar.hidden) hideSidebar();
      const remembered = shared(sidebarWidthKey());
      resizeSidebar(expanded(remembered) ? remembered : DEFAULT_SIDEBAR_WIDTH);
    } else if (mode === "rail" && previous === "hide" && sidebar.hidden) {
      if (expanded(width)) setShared(sidebarWidthKey(), width);
      resizeSidebar(railWidth());
      showSidebar();
    }
  }

  // One tab per wheel notch. A touchpad or smooth-scrolling mouse sends many
  // small events per gesture: a short swipe or one smoothed notch (about
  // 25 px) switches one tab, a longer swipe keeps going a tab per 60 px, at
  // most one every 100 ms so each shows.
  wheel(e) {
    if (e.delta_lines) {
      if (e.delta_lines.y) run(e.delta_lines.y > 0 ? "tab.prev" : "tab.next");
      return;
    }
    const s = this.swipe, now = Date.now();
    // Phases often arrive only as moves (a macOS touchpad included): a pause
    // or a turn starts a new gesture.
    if (e.touch_phase === "started" || now - s.at > 250 || e.delta.y * s.acc < 0) Object.assign(s, { acc: 0, steps: 0 });
    s.at = now;
    s.acc += e.delta.y;
    const need = s.steps ? 60 : 20;
    if (Math.abs(s.acc) < need || now - s.last < 100) return;
    s.acc -= Math.sign(s.acc) * need;
    s.steps++;
    s.last = now;
    run(e.delta.y > 0 ? "tab.prev" : "tab.next");
  }

  // The toggle's or the cost chip's one command; the only run() whose command is not a literal in this file. run()
  // throws only when the host refuses the arguments' shape: say so. A command that fails later shows nothing here.
  toggle(toggle, space, tab, cx) {
    const all = panes();
    this.lastTerminal = lastTerminals(this.lastTerminal, all).last;
    if (toggle.kind === "studio") return cx.spawn(() => this.toggleStudio(toggle, space, tab));
    this.act(toggleAction(toggle.key, all, browsers(), space, tab, this.lastTerminal.get(tab) ?? null), toggle.label);
  }

  // FORK(astrolabe-studio): Studio is a web page. The chip opens it in a browser pane, or, while there is no page yet
  // or old boards are still to bring over, the small pane that settles that.
  async toggleStudio(toggle, space, tab) {
    const known = this.studioPages, all = panes(), last = this.lastTerminal.get(tab) ?? null;
    const go = (page) => this.act(toggleAction(toggle.key, panes(), browsers(), space, tab, last, { known, page }), toggle.label);
    if ([false, true].some((off) => openPanes(toggle, all, browsers(), tab, off, known).length)) return go(null);
    if (this.studioAsking || Date.now() - (this.studioOpening?.at ?? 0) < 3_000) return; // a second press while the first one opens it
    this.studioAsking = true;
    try {
      const is = await studio(hostIo({ home, appHome, readTextFile, exec, window }));
      if (!is.url || is.old.length) return go(null);
      this.studioOpening = { tab, before: new Set(browsers().map((b) => b.browser)), at: Date.now() };
      go((pane) => opens(is.url, window()?.platform, pane));
    } finally { this.studioAsking = false; }
  }

  // The page the chip just opened, once it is there.
  noteStudio(all) {
    if (!this.studioOpening) return;
    const ids = opened(all, browsers(), this.studioOpening);
    for (const id of ids) this.studioPages.add(id);
    if (ids.length || Date.now() - this.studioOpening.at > 20_000) this.studioOpening = null;
  }

  act(action, label) {
    if (!action) return;
    try {
      run(action.command, action.args);
    } catch (error) {
      notify({ title: `${label}: the pane did not change`, body: String(error?.message ?? error), level: "error" });
    }
  }

  // A full screen's tab (Home): its icon, name and ✕, drawn as the space's tabs are. A narrow window
  // shows the icon alone. With no tab to go back to there is no ✕.
  screenTab(s, t, narrow, stop) {
    const skin = look(t);
    const tab = h_flex().id(`screen-${s.key}`).h(skin ? 28 : TAB_HEIGHT).pl(12).pr(s.closable && !narrow ? 4 : 12).gap(8).items_center().flex_none().text_size(TEXT.meta)
      .when(!skin, el => el.rounded_t(9)).when(Boolean(skin), el => el.rounded(RADIUS.card))
      .when(s.front, el => el.bg(skin ? t.raised : t.background).font_medium()).when(!s.front, el => el.hover(lift(t)).active(sink))
      .text_color(s.front ? t.foreground : t.muted).accessibility_label(s.front ? `${s.label}, in front` : s.label)
      .on_mouse_down("left", stop).when(!s.front, el => el.on_click(() => run(s.open, {})))
      .when(narrow, el => el.tooltip(s.label))
      .child(svg(s.icon).size(14).flex_none()).when(!narrow, el => el.child(s.label))
      .when(s.closable && !narrow, el => el.child(div().id(`screen-close-${s.key}`).size(20).flex_none().flex().items_center().justify_center().rounded(RADIUS.control)
        .text_color(t.muted).hover(liftText(t)).active(sink).accessibility_label(`Close ${s.label}`).tooltip(`Close ${s.label}`)
        .on_mouse_down("left", stop).on_click((_e, cx) => { cx.stop_propagation(); run(s.close, {}); }).child(svg("mods/workspace-chrome/x.svg").size(12))));
    return h_flex().id(`screen-slot-${s.key}`).h(TAB_HEIGHT).self_end().flex_none().items_center().when(Boolean(skin), el => el.pr(4)).child(tab);
  }

  // The tab row's cost chip: the rate-limit pace as a bar and a percent, then spend today, a dash
  // for what no harness reports. It opens the Cost pane, lit while one is open in the shown tab.
  // It only reads: limits warn and never block work.
  costChip(t, allPanes, selected, stop) {
    const limit = pace(terminals(), Date.now());
    const spend = spentToday(shared(LEDGER_KEY), Date.now());
    const text = chipText(limit, spend);
    const open = costPane(allPanes, selected);
    const hot = limit !== null && limit.pct >= PACE_WARN;
    const click = () => this.act(costAction(panes(), selected), "Usage");
    return h_flex().id("cost-chip").h(28).px(8).gap(8).flex_none().items_center().rounded(RADIUS.control).text_size(TEXT.meta).font_medium()
      .when(open || !look(t), el => el.bg(open ? t.selected : t.hover)).text_color(open ? t.foreground : t.muted).hover(s => s.bg(t.selected)).active(sink)
      .tooltip("Usage").accessibility_label(`Usage: pace ${text.replace(" · ", ", spend today ")}`)
      .on_mouse_down("left", stop).on_click(click)
      .when(Boolean(look(t)), el => el.child(div().child("Usage")))
      .when(!look(t), el => el.child(div().id("cost-pace").w(44).h(4).rounded(RADIUS.control).flex_none().bg(t.border)
        .when(limit !== null, el => el.child(div().h(4).rounded(RADIUS.control).bg(hot ? t.blocked : t.accent).w(`${limit.pct}%`)))))
      .child(div().id("cost-text").when(Boolean(look(t)) && hot, el => el.text_color(t.blocked)).child(text));
  }

  render(cx) {
    const t = theme();
    const space = spaces().find(p => p.active);
    const shown = space?.tabs ?? [];
    const active = shown.findIndex(tab => tab.active);
    const selected = shown[active]?.id;
    const allPanes = panes();
    this.lastTerminal = lastTerminals(this.lastTerminal, allPanes).last;
    // FORK(astrolabe-parts): with the look's own colors a tab is a rounded chip with one dash in its
    // project's hue, off the sheet; toggles and the cost chip read as words.
    const skin = look(t);
    const hue = skin && (spaceHue(t, space?.id, shared("space.colors")) ?? t.dim); // a color picked by hand has no hue
    const root = layout(), sidebar = findNode(root, SIDEBAR.id), w = window();
    rememberWidth(root, sidebar);
    this.syncSidebar(sidebar);
    // With the sidebar gone the sheet would touch the window's edge: give it the same margin as on the right.
    const leftMargin = findNode(root, "sheet-left-margin");
    if (leftMargin && Boolean(leftMargin.hidden) === Boolean(sidebar?.hidden))
      run(sidebar?.hidden ? "layout.show" : "layout.hide", { id: "sheet-left-margin" });
    // Old saved rails and a dragged-narrow sidebar can be smaller than the window buttons.
    const lightsPadding = w?.platform === "macos" && w.titlebar === "none" && !w.fullscreen && root?.traffic_lights
      ? Math.max(0, (root.traffic_lights[0] + 64) / settings().zoom - (sidebar?.hidden ? 0 : sidebar?.size?.px ?? 0))
      : 0;
    if (selected !== this.selected || active !== this.selectedIndex) {
      this.selected = selected;
      this.selectedIndex = active;
      if (active >= 0) this.scroll.scroll_to_item(active);
      // The scroll lands after layout and may change no size: recheck the edges then.
      this.wake?.();
    }
    const windows = w?.platform === "windows";
    const rowWidth = (this.rowWidth ?? Infinity) / settings().zoom;
    const captions = w?.buttons ? 3 * (windows ? 28 : 22) + 2 * 8 + 16 : 0;
    const restore = sidebar?.hidden ? 28 : 0;
    const compact = rowWidth - Math.max(11, lightsPadding) - 12 - captions - restore < 90;
    const left = Math.max(compact ? 4 : 11, lightsPadding);
    const right = compact ? 4 : 12;
    const captionWidth = w?.buttons && compact ? 3 * 20 + 2 * 4 : captions;
    // More tabs than fit: the row scrolls, and a button lists them all (the tab picker). Set by
    // checkOverflow after layout.
    const overflow = this.overflow && shown.length > 1;
    this.drawn = overflow;
    this.order = shown.map(tab => tab.id);
    for (const id of this.slotWidths.keys()) if (!this.order.includes(id)) this.slotWidths.delete(id);
    if (shown.length !== this.count) {
      this.count = shown.length;
      this.wake?.();
    }
    // Chips the person switched off in the layout's options take no room. The all-tabs button isn't
    // taken from tabRoom: the active tab's width would then depend on the button, and the button on
    // the tabs' width. The tab box shrinks around it instead.
    const options = layoutOptions() ?? {};
    const cost = chipShown("cost", options);
    const baseRoom = rowWidth - left - right - restore - captionWidth - (cost ? CHIP_WIDTH : 0);
    // Home and any other full screen, before the space's tabs. While one is in front it covers the shown
    // tab: that tab reads as unselected, and the pane toggles go, since they would change a hidden tab.
    const screens = screenTabs(root, shared, spaces().some(s => (s.tabs ?? []).length > 0));
    const covered = screens.some(s => s.front);
    const narrowScreens = baseRoom < 300 + screens.length * SCREEN_WIDTH;
    const tabRoom = baseRoom - screens.length * (narrowScreens ? SCREEN_ICON_WIDTH : SCREEN_WIDTH);
    // Keep room for the active tab before giving any of it to the toggles: labels, then icons only.
    const toggles = selected && !covered ? shownToggles(w?.platform, options) : [];
    this.noteStudio(allPanes); // FORK(astrolabe-studio)
    const lit = litToggles(toggles, allPanes, browsers(), selected, this.studioPages);
    const labelWidths = toggles.reduce((sum, toggle) => sum + toggle.width, 0);
    const toggleLabels = tabRoom >= 110 + labelWidths;
    const toggleIcons = toggleLabels || tabRoom >= 110 + toggles.length * ICON_WIDTH;
    const tabWidth = tabRoom - (toggleLabels ? labelWidths : toggleIcons ? toggles.length * ICON_WIDTH : 0);
    const narrowTab = tabWidth < 145;

    const stop = (_e, cx) => cx.stop_propagation();
    const button = (id, icon, label, action, round = false, size = round ? 22 : 28) => div().id(id).size(size).flex_none().flex().items_center().justify_center()
      .rounded(round ? size / 2 : RADIUS.control).when(round, el => el.bg(t.raised)).text_color(t.muted).hover(liftText(t)).active(sink)
      .accessibility_label(label).tooltip(label).on_mouse_down("left", stop).on_click(action).child(icon);
    // A full-screen program that paints its own background (black, say) fills the sheet under the
    // active tab: the tab takes that color too, so it still reads as part of the sheet.
    const onSheet = allPanes.filter(p => p.tab === selected);
    const sheetColor = (onSheet.find(p => p.zoomed) ?? (onSheet.length === 1 ? onSheet[0] : null))?.program_background ?? null;
    const sheetInk = sheetColor && inkOn(sheetColor);
    // A clipped end of the row fades into the row's own color, so a cut glyph reads as "more this
    // way". Drawn only while the tabs overflow, only on an end that hides a tab, and never over
    // the active tab (clippedEdges).
    const rowColor = t.chrome ?? t.background;
    const rect = PathBuilder.fill().move_to("0%", "0%").line_to("100%", "0%").line_to("100%", "100%").line_to("0%", "100%").close().build();
    const fade = side => div().id(`tab-fade-${side}`).absolute().top(0).h_full().w(FADE_WIDTH).when(side === "left", el => el.left(0)).when(side === "right", el => el.right(0))
      .child(globalThis.window.paint_path(rect, Background.linear_gradient(side === "left" ? 270 : 90, clear(rowColor), rowColor)).absolute().top(0).left(0).size_full());
    const foot = side => svg(`mods/sheet-tabs/foot-${side}.svg`).size(9).absolute().bottom(0).text_color(sheetColor ?? t.background);
    const item = (c, i) => {
      const on = c.active && !covered;
      const lead = allPanes.find(p => p.tab === c.id && p.program?.agent) ?? allPanes.find(p => p.tab === c.id);
      const name = label(c, lead, modName(allPanes, c.id));
      const programSheet = on && sheetColor && !skin;
      const ink = on ? (skin ? null : sheetInk) ?? t.foreground : t.muted;
      const squeeze = on && narrowTab;
      const marks = skin ? [] : agentMarks(allPanes, c.id, t);
      // Click, drag and menu. Under a look they sit on the slot, so the edges around a chip work too.
      const press = el => el
        .on_mouse_down("left", (e, cx) => { cx.stop_propagation(); this.pressed = c.id; if (e.click_count === 2) run("tab.rename", { id: c.id }); })
        .on_mouse_up("left", () => {
          const from = this.pressed; this.pressed = null;
          if (from && from !== c.id && shown.some(tab => tab.id === from)) run("tab.move", { id: from, index: i + 1 });
          else if (from) { run("astrolabe-projects.main", {}); run("tab.select", { id: c.id }); } // not after a press on the ✕; a tab click leaves the home view (CAM-2799)
        })
        .on_mouse_down("right", (_e, cx) => { cx.stop_propagation(); openOverlay({ mod: "menu", kind: "popup", width: 200, props: { tab: "tab", target: { id: c.id, space: space.id } } }); });
      const tab = h_flex().id(`tab-${c.id}`).h(skin ? 28 : TAB_HEIGHT).px(squeeze ? 4 : 12).gap(squeeze ? 4 : 8).when(!skin, el => el.rounded_t(9)).when(Boolean(skin), el => el.rounded(RADIUS.card)).items_center().flex_none().text_size(TEXT.meta)
        .when(on, el => el.bg(skin ? t.raised : sheetColor ?? t.background).font_medium()
          .when(Number.isFinite(tabWidth), tab => tab.max_w(Math.max(0, tabWidth - (compact ? 0 : 16))).tooltip(name)))
        .when(!programSheet, el => el.hover(lift(t)).active(sink))
        .text_color(ink)
        .when(!skin, press)
        .when(marks.length > 0, el => el.child(h_flex().id(`tab-marks-${c.id}`).flex_none().gap(4).opacity(on ? 1 : 0.7)
          .children(marks.map((mark, n) => div().id(`tab-sq-${c.id}-${n}`).size(7).rounded(RADIUS.mark).bg(mark.color)))))
        .when(Boolean(skin), el => el.child(dash(hue)))
        // No status mark on a tab (CAM-2613, as the design draws the row): the sidebar and the pane
        // headers say which agent needs you.
        .child(div().min_w(0).max_w(170).truncate().child(name))
        .when(!squeeze, el => el.pr(4).child(div().id(`tab-close-${c.id}`).size(20).flex_none().flex().items_center().justify_center().rounded(RADIUS.control)
          .hover(liftText(t)).active(sink).accessibility_label(`Close ${name}`).tooltip("Close tab")
          .on_mouse_down("left", stop).on_click((e, cx) => {
            cx.stop_propagation();
            if (e?.click_count > 1) return; // the first click may have slid the next tab under the pointer
            if (running(panes(), terminals(), c.id)) openOverlay({ mod: "astrolabe-tab-batch", kind: "dialog", ...END_DIALOG, props: { part: "end", tabs: [c.id], name, names: [name] } });
            else cx.spawn(() => closeIdle(c.id)); // FORK(blank-shell)
          }).child(svg("mods/workspace-chrome/x.svg").size(12))));
      return h_flex().id(`tab-slot-${c.id}`).relative().h(TAB_HEIGHT).items_start().flex_none()
        .when(Boolean(skin), el => press(el.items_center().pr(4)))
        .when(on && !compact && !skin, el => el.px(8))
        // A rename on this or an earlier tab can push the active one out.
        // Any tab that appears or changes width can tip the row into overflow or out of it.
        .on_size_change(({ width }, cx) => {
          this.slotWidths.set(c.id, width / settings().zoom);
          if (i <= active) { this.scroll.scroll_to_item(active); cx.notify(); }
          this.checkOverflow(shown.length, cx);
          // The scroll lands at the next prepaint, after this read: read the edges again then.
          this.wake?.();
        })
        .child(tab)
        .when(on && !compact && !skin, el => el.child(foot("left").left(0)))
        .when(on && !compact && !skin, el => el.child(foot("right").right(0)));
    };
    // A lit toggle is a filled chip, never an underline or a border. One whose pane is the tab's only
    // pane can't close it (that would close the tab): it stays lit, dimmed, with no click, and says why.
    const toggleChip = toggle => {
      const on = lit.includes(toggle.key);
      const last = on && lonePane(onSheet, selected);
      const tip = last ? `${toggle.label}: the last pane in this tab; right-click the tab to close it` : toggle.label;
      return h_flex().id(`toggle-${toggle.key}`).h(28).px(8).gap(8).flex_none().items_center().rounded(RADIUS.control)
        .accessibility_label(last ? tip : on ? `${toggle.label}, open` : toggle.label).when(!toggleLabels || last, el => el.tooltip(tip))
        .text_size(TEXT.meta).when(on, el => el.bg(t.selected)).text_color(on ? t.foreground : t.muted)
        .when(last, el => el.opacity(0.55))
        .when(!on, el => el.hover(lift(t)).active(sink)).on_mouse_down("left", stop)
        .when(!last, el => el.on_click((_e, cx) => this.toggle(toggle, space, selected, cx)))
        .when(!skin || !toggleLabels, el => el.child(svg(toggle.icon).size(14))).when(toggleLabels, el => el.child(toggle.label));
    };
    const windowIcon = name => svg(`mods/tabs/win-${name}.svg`).size(windows && !compact ? 16 : 14);
    const captionSize = compact ? 20 : windows ? 28 : 22;
    return h_flex().id("sheet-tab-row").relative().size_full().min_w(0).pl(left).pr(right)
      .on_size_change(({ width }, cx) => {
        if (width === this.rowWidth) return;
        this.rowWidth = width;
        cx.notify();
      })
      // A drag on the scrollbar or a sideways swipe scrolls the tabs with no size change: the task
      // rereads the edges after it.
      .on_window_mouse_move(e => { if (e.pressed_button !== "left") this.pressed = null; else if (overflow) this.wake?.(); })
      .on_mouse_up("left", () => { this.pressed = null; this.wake?.(); })
      .on_scroll_wheel(e => { this.wheel(e); this.wake?.(); })
      .when(Boolean(sidebar?.hidden), el => el.child(h_flex().h(TAB_HEIGHT).self_end().flex_none().items_center()
        .child(Button.new("restore-sidebar").size(28).flex_none().flex().items_center().justify_center().rounded(RADIUS.control).border(1).border_color("#00000000")
          .text_color(t.muted).hover(liftText(t)).active(sink).focus(s => s.bg(t.selected).border_color(t.ring)) /* CAM-2392: the keyboard ring is gold */
          .accessibility_label("Show sidebar").tooltip("Show sidebar").on_mouse_down("left", stop)
          .on_click(toggleSidebar).child(svg("mods/workspace-chrome/sidebar.svg").size(15)))))
      .children(screens.map(s => this.screenTab(s, t, narrowScreens, stop)))
      .child(div().relative().flex_initial().min_w(0).h_full()
        .child(h_flex().id("tab-scroll").h_full().items_end().overflow_x_scroll().track_scroll(this.scroll)
          .on_size_change((_size, cx) => { if (active >= 0) { this.scroll.scroll_to_item(active); cx.notify(); } this.checkOverflow(shown.length, cx); this.wake?.(); })
          .children(shown.map(item)))
        .when(overflow && this.edges.left, el => el.child(fade("left")))
        .when(overflow && this.edges.right, el => el.child(fade("right")))
        .when(shown.length > 0, el => el.child(Scrollbar.horizontal("tab-scroll").viewport_from_layout().absolute().top(6).left(0).right(0).h(9))))
      .when(overflow, el => el.child(h_flex().id("all-tabs-slot").h(TAB_HEIGHT).self_end().flex_none().items_center().pl(4)
        // "13 tabs" on a quiet fill, as the cost chip, so it reads as a control (CAM-2811); under a
        // theme with the look's colors the chips go unfilled, so it does too. The label is the
        // tabs' size and color and sits on the same center line as theirs.
        .child(h_flex().id("all-tabs").h(28).px(8).gap(4).flex_none().items_center().rounded(RADIUS.control).text_size(TEXT.meta).text_color(t.muted)
          .when(!look(t), el => el.bg(t.hover)).hover(s => s.bg(t.selected).text_color(t.foreground)).active(sink)
          .tooltip("Go to a tab").accessibility_label(`Go to a tab: ${tabCount(shown.length)}`).on_mouse_down("left", stop)
          .on_click(() => openOverlay({ mod: "picker", kind: "popup", at: "top", offset: 40, width: 640, height: 0.8 }))
          .child(div().id("all-tabs-label").child(tabCount(shown.length))).child(svg("mods/workspace-chrome/chevron-down.svg").size(12)))))
      .child(div().flex_1())
      .child(h_flex().id("tab-toggles").h(TAB_HEIGHT).self_end().flex_none().items_center()
        .when(toggleIcons, el => el.children(toggles.map(toggleChip))))
      // The cost chip (CAM-2386): on screen unless switched off, a readout that opens the Cost pane.
      .when(cost, el => el.child(h_flex().id("cost-slot").h(TAB_HEIGHT).self_end().flex_none().items_center().pl(8).child(this.costChip(t, allPanes, selected, stop))))
      .when(w?.buttons, el => el.child(h_flex().h(TAB_HEIGHT).self_end().flex_none().items_center()
        .child(h_flex().ml(compact ? 0 : 16).gap(compact ? 4 : 8).flex_none()
          .child(button("minimize", windowIcon("min"), "Minimize", () => run("window.minimize"), !windows, captionSize))
          .child(button("maximize", windowIcon(w.maximized ? "restore" : "max"), w.maximized ? "Restore" : "Maximize", () => run("window.maximize"), !windows, captionSize))
          .child(button("close-window", windowIcon("close"), "Close window", () => run("window.close"), !windows, captionSize)))));
  }
}
