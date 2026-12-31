// Astrolabe's context menus: cloned from menu at 1397d95; re-port upstream menu changes on merge
// (scripts/fork-mods.test.ts records the hash it came from and fails when it moves).
// Adds "Move to…" (the move-pane dialog), an agent's Pin or Unpin, and Dismiss (FORK(attention):
// the sidebar's target says `dismissable` for an error or attention note) to the pane menu, and offers "Send
// right-clicks to pane" only where a program would use them. Opened as a popup with
// props { tab: "pane" | "tab" | "space" | "global", target }.
// ↑/↓ move, Enter runs, Esc closes. An item is [label, command, args, off?]; `off` is dim and can't
// be picked. A line goes between groups (`group`), and what closes something is last, in red
// (docs/fork/interactions.md § Right-click menus).
// Upstream's checkout entries (New, Open and Remove worktree) are left out on purpose:
// docs/fork/CHANGES.md § Astrolabe layout (Linear CAM-2383).

import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { run, props, closeOverlay, openOverlay, theme, keys, window, terminals, panes } from "herdr";
import { TEXT, RADIUS, lift, sink } from "astrolabe/tokens.js";

function items(p) {
  p = p ?? {};
  const tg = p.target ?? {};
  switch (p.tab) {
    case "pane": {
      // A kept sub-agent can go back under its parent, still running.
      const all = terminals();
      const term = all.find((t) => t.address === tg.terminal);
      const parent = term?.parent && all.find((t) => t.address === term.parent);
      // Once they go to the program, Shift+right-click still opens this menu.
      const toProgram = term?.labels?.["herdr.right-click"] === "program";
      // A terminal shown outside a tab (a layout terminal block, a window) has
      // no pane to split, zoom or close: its pane is the block's id.
      const here = panes().find((pane) => pane.pane === tg.pane);
      const inTab = Boolean(here);
      const beside = panes().filter((pane) => inTab && pane.tab === here.tab && !pane.hidden).length > 1;
      const relaySession = typeof term?.labels?.["astrolabe.session"] === "string" && /^[A-Za-z0-9_-]{1,64}$/.test(term.labels["astrolabe.session"].trim())
        ? term.labels["astrolabe.session"].trim()
        : null;
      return [
        // FORK(attention): put away an error the person can't answer in the agent (agent.dismiss refuses the rest).
        ...(term && tg.dismissable === true ? [["Dismiss", "agent.dismiss", { terminal: term.address }]] : []),
        // FORK(text-menu): `text` is the app saying the press was on the terminal itself, not on its row.
        ...(term && tg.text === true
          ? [
              ["Copy", "terminal.copy", { terminal: term.address }, !term.selection],
              ["Paste", "terminal.paste", { terminal: term.address }],
              ["Select all", "terminal.select_all", { terminal: term.address }],
              ["Find…", "terminal.search", { terminal: term.address }],
            ]
          : []),
        ...(inTab
          ? [
              ["Split right", "pane.split", { direction: "right", pane: tg.pane }],
              ["Split down", "pane.split", { direction: "down", pane: tg.pane }],
              // FORK(arrange): the tab's panes the same size; nothing to even out in a tab of one.
              ...(beside ? [["Equalize splits", "tab.arrange", { how: "equal", id: here.tab }]] : []),
              ["Zoom", "pane.zoom", { pane: tg.pane }],
            ]
          : []),
        ...(inTab && relaySession ? [["Flip to Chat", "session.flip", { pane: tg.pane, session: relaySession }]] : []),
        ...(inTab ? [["Rename", "pane.rename", { pane: tg.pane }]] : []),
        ...(term ? [["Move to…", "move-pane", { target: { pane: tg.pane, terminal: term.address } }]] : []),
        // The sidebar rows have no pin button (CAM-2610): an agent pins from its pane's menu.
        ...(term?.program?.agent === true
          ? [term.labels?.["herdr.pinned"] ? ["Unpin", "terminal.pin", { terminal: term.address, pinned: false }] : ["Pin to the top of its tab", "terminal.pin", { terminal: term.address, pinned: true }]]
          : []),
        // FORK(text-menu): only where it does something. `mouse` is the app saying that the program pressed takes the
        // mouse. An agent takes it for clicks and scrolling, not for a menu, so it isn't offered there. While it is on,
        // the way back shows in every case.
        ...(term && (toProgram || (tg.mouse === true && term.program?.agent !== true))
          ? [
              toProgram
                ? ["Use Herdr right-click menu", "terminal.right_click", { terminal: term.address, to: "menu" }]
                : ["Send right-clicks to pane", "terminal.right_click", { terminal: term.address, to: "program" }],
            ]
          : []),
        ...(parent ? [[`Send back to ${parent.name || parent.address}`, "terminal.park", { terminal: term.address }]] : []),
        ...(inTab ? [["Close pane", "pane.close", { pane: tg.pane }]] : []),
      ];
    }
    case "tab":
      return [
        ["Rename", "tab.rename", { id: tg.id }],
        ["New tab", "tab.new", { space: tg.space }],
        ["Close", "tab.close", { id: tg.id }],
      ];
    case "space":
      return [
        ["Rename", "space.rename", { id: tg.id }],
        ["Close", "space.close", { id: tg.id }],
      ];
    default:
      return [
        ["New space", "space.new", {}],
        ["Keybinds", "app.help", {}],
        ["Theme: graphite", "app.theme", { name: "graphite" }],
        ["Theme: ink", "app.theme", { name: "ink" }],
        ["Theme: moss", "app.theme", { name: "moss" }],
        ["Theme: atom one dark", "app.theme", { name: "atom-one-dark" }],
        ["Theme: artificer dark", "app.theme", { name: "artificer-dark" }], // FORK(artificer)
        ["Theme: artificer light", "app.theme", { name: "artificer-light" }], // FORK(artificer)
      ];
  }
}

// Items of one group stand together; a line goes where the group changes.
function group(command) {
  if (command === "agent.dismiss" || command.startsWith("app.")) return command;
  if (["terminal.copy", "terminal.paste", "terminal.select_all", "terminal.search"].includes(command)) return "text";
  if (["pane.split", "tab.arrange", "pane.zoom", "session.flip"].includes(command)) return "view";
  return command.endsWith(".close") ? "close" : "rest";
}

// The next item that can run, round and round.
function next(list, at, by) {
  for (let n = 1; n <= list.length; n++) {
    const i = (at + by * n + list.length * n) % list.length;
    if (!list[i][3]) return i;
  }
  return at;
}

function formatShortcut(keys, mac) {
  const labels = mac
    ? { control: "⌃", alt: "⌥", shift: "⇧", platform: "⌘", function: "Fn" }
    : { control: "Ctrl", alt: "Alt", shift: "⇧", platform: "Super", function: "Fn" };
  const modifier = new Map([
    ["ctrl", "control"], ["alt", "alt"], ["shift", "shift"], ["fn", "function"],
    ["cmd", "platform"], ["super", "platform"], ["win", "platform"],
    ["secondary", mac ? "platform" : "control"],
  ]);
  const keyLabels = new Map([...Object.entries(labels), ["escape", "Esc"], ["pageup", "Page Up"], ["pagedown", "Page Down"]]);
  const lowerAscii = text => text.replace(/[A-Z]/g, letter => letter.toLowerCase());

  return (keys ?? "").split(/\p{White_Space}+/u).filter(Boolean).map(stroke => {
    const parts = stroke.split("-");
    const held = new Set();
    let key;
    for (let i = 0; i < parts.length; i++) {
      const part = parts[i];
      const lower = lowerAscii(part);
      const mod = modifier.get(lower);
      if (mod) {
        held.add(mod);
      } else if (i === parts.length - 1) {
        if (/^[A-Z]$/.test(part)) held.add("shift");
        key = lower;
      } else if (parts[i + 1] === "" && stroke.endsWith("-")) {
        key = "-";
        break;
      } else if (parts[i + 1].length > 1 && parts[i + 1].startsWith(">")) {
        key = part;
        i++;
      } else {
        return stroke;
      }
    }
    // A modifier-only stroke presses the first held key in GPUI's priority order.
    if (key === undefined) {
      key = ["shift", "control", "alt", "platform", "function"].find(mod => held.has(mod));
      if (key === undefined) return stroke;
      held.delete(key);
    }
    const first = [...key][0] ?? "";
    const label = keyLabels.get(key) ?? first.toUpperCase() + key.slice(first.length);
    return [...Object.keys(labels).filter(mod => held.has(mod)).map(mod => labels[mod]), label].join(mac ? "" : " ");
  }).join(", ");
}

// The key bound to a command, for the hint on the right.
function shortcut(name, args) {
  if (name === "move-pane") name = "mod.open:move-pane";
  // `pane.split:right` binds pane.split with { direction: "right" }.
  const value = args && Object.values(args)[0];
  // A terminal's own keys (copy, paste, find) are in its section.
  const sections = name.startsWith("terminal.") ? ["terminal", "global"] : ["global"];
  const k = keys().find((b) => sections.includes(b.section) && (b.action === name || b.action === `${name}:${value}`));
  return formatShortcut(k?.keys, window()?.platform === "macos");
}

export default class Menu extends View {
  init(_props, cx) {
    // The first item that can run: Copy is off with nothing selected.
    this.at = Math.max(0, items(props()).findIndex((it) => !it[3]));
    this.handle = cx.focus_handle();
    this.handle.focus();
  }

  choose(i, cx) {
    const it = items(props())[i];
    if (!it || it[3]) return;
    closeOverlay(props()?.overlay);
    if (it[1] === "move-pane") openOverlay({ mod: "move-pane", kind: "dialog", width: 520, height: 420, props: it[2] });
    else run(it[1], it[2]);
  }

  render(cx) {
    const t = theme();
    const list = items(props());
    return v_flex()
      .id("menu")
      .track_focus(this.handle)
      .w_full()
      .min_h(0)
      .p(4)
      .bg(t.popover)
      .text_size(TEXT.meta)
      .on_key_down((e, cx) => {
        if (e.key === "down") this.at = next(list, this.at, 1);
        else if (e.key === "up") this.at = next(list, this.at, -1);
        else if (e.key === "enter") this.choose(this.at, cx);
        else if (e.key === "escape") closeOverlay(props().overlay);
        else return;
        cx.notify();
      })
      .children(
        list.map((it, i) =>
          v_flex()
            .when(i > 0 && group(it[1]) !== group(list[i - 1][1]), el => el.child(div().mx(8).my(4).h(1).bg(t.border)))
            .child(h_flex()
            .id(`mi-${i}`)
            .h(31)
            .px(8)
            .gap(8)
            .rounded(RADIUS.card)
            .items_center()
            .justify_between()
            .text_color(it[3] ? t.dim : it[1].endsWith(".close") ? t.blocked : t.foreground)
            .when(!it[3], (el) => el
              .when(i === this.at, (el) => el.bg(t.selected))
              .hover(lift(t)).active(sink)
              .on_click((_e, cx) => this.choose(i, cx)))
            .child(div().flex_1().child(it[0]))
            .child(div().text_size(TEXT.meta).text_color(t.dim).child(shortcut(it[1], it[2])))),
        ),
      );
  }
}
