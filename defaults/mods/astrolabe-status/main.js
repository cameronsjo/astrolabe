// FORK(astrolabe): Status bar with Space network posture pill and unified needs-you count.

import { View, div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { spaces, agents, theme, run, window, keys, shared } from "herdr";
import { TEXT, RADIUS } from "./tokens.js";

// FORK(astrolabe-net): the same table is sheet-pane/fork.js's netLabel: change both.
function formatNetworkPosture(posture, allowCount = 0) {
  switch (posture) {
    case "pkg_mgrs":
      return { label: "Net: Pkg Mgrs", tone: "accent" };
    case "allowlist":
      return { label: `Net: Allowlist (${allowCount})`, tone: "accent" };
    case "all":
      return { label: "Net: All", tone: "blocked" };
    case "off":
      return { label: "Net: Off", tone: "muted" };
    // FORK(astrolabe-net): no posture, or one this mod doesn't know, is unknown, never Off (CAM-2397).
    default:
      return { label: "Net: unknown", tone: "unknown" };
  }
}

// FORK(astrolabe-net): the relay writes no per-space posture (state.json has no `spaces` key;
// each session's posture is `unknown` for now), so the pill reads unknown. Reading a posture
// from shared state would let any process that writes state.json show "Off".
export default class AstrolabeStatus extends View {
  hint() {
    const mac = window()?.platform === "macos";
    const mod = {
      cmd: mac ? "⌘" : "Ctrl+",
      ctrl: mac ? "⌃" : "Ctrl+",
      shift: mac ? "⇧" : "Shift+",
      alt: mac ? "⌥" : "Alt+",
      option: mac ? "⌥" : "Alt+",
    };
    const b = keys().find((k) => k.section === "global" && k.action === "app.palette");
    const parts = b && b.keys.endsWith("--") ? [...b.keys.slice(0, -2).split("-"), "-"] : b?.keys.split("-");
    const key = parts && parts.map((p) => mod[p.toLowerCase()] ?? p.toUpperCase()).join("");
    return key ? `${key}  commands` : "commands";
  }

  render() {
    const t = theme();
    const space = spaces().find((s) => s.active);
    const list = agents();
    const snap = shared("astrolabe.state");
    const pendingCount = typeof snap?.pendingCount === "number" ? snap.pendingCount : list.filter((a) => a.status === "blocked").length;
    const net = formatNetworkPosture(undefined);
    const netColor = net.tone === "blocked" ? t.blocked : net.tone === "accent" ? t.accent : net.tone === "muted" ? t.muted : t.dim;

    const label = (icon, text) =>
      h_flex().gap(8).items_center().child(svg(`mods/workspace-chrome/${icon}.svg`).size(13)).child(text);

    return h_flex()
      .size_full()
      .px(16)
      .gap(16)
      .items_center()
      .bg(t.chrome)
      .border_t(1)
      .border_color(t.border)
      .text_size(TEXT.meta)
      .text_color(t.muted)
      .child(label(space?.machine ? "server" : "monitor", space?.machine ?? "This computer"))
      .when(Boolean(space?.branch), (el) => el.child(label("branch", space.branch)))
      .child(
        div()
          .id("astrolabe-net-pill")
          .px(8)
          .py(1)
          .rounded(RADIUS.control)
          // Unknown is outlined, never Off's fill (CAM-2397).
          .when(net.tone === "unknown", (el) => el.border_1().border_color(t.border))
          .when(net.tone !== "unknown", (el) => el.bg(t.surface))
          .text_color(netColor)
          .on_click(() => run("app.palette"))
          .child(net.label),
      )
      .child(
        h_flex()
          .gap(8)
          .items_center()
          .child(div().size(6).rounded(RADIUS.pill).bg(t.dim))
          .child(`${list.length} ${list.length === 1 ? "agent" : "agents"}`)
          .when(pendingCount > 0, (el) =>
            el.child(div().text_color(t.blocked).child(`· ${pendingCount} ${pendingCount === 1 ? "needs" : "need"} you`)),
          ),
      )
      .child(div().flex_1())
      .child(div().id("palette").text_color(t.dim).on_click(() => run("app.palette")).child(this.hint()));
  }
}
