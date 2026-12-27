import { View, div, svg, image } from "gpui-kit";
import { h_flex } from "gpui-base";
import { panes, props, run, theme, home } from "herdr";
// FORK(browser, move, astrolabe-net, astrolabe-steps, astrolabe-still, astrolabe-head, astrolabe-session, fill-tab): the browser bar, the move button, the network pill, the step line, the working mark, the session name, no hover buttons on the astrolabe layout, the session flip button, and room for the window's fill button (next line; fork.js); above, not on the line, so upstream tests that strip import lines still match.
import { browserBar, browserHead, moveButton, netPill, workingMark, sessionName, hoverButtons, endRoom, flipButton, lookDraws, headMark, headSteps, headSized } from "./fork.js";
// FORK(astrolabe-cost): the context chip past 80% (next line; context.js).
import { contextBadge } from "./context.js";
// FORK(astrolabe-trouble): a crashed or stalled agent's header (next line; trouble.js).
import { troubleOf, troubleHead } from "./trouble.js";

function icon(p, size, color) {
  if (!p?.icon) return null;
  return p.tint ? svg(p.icon).size(size).flex_none().text_color(color) : image(p.icon).w(size).h(size).flex_none();
}

function folder(cwd) {
  if (!cwd) return "";
  const h = home();
  return cwd === h ? "~" : cwd.startsWith(h + "/") ? "~" + cwd.slice(h.length) : cwd;
}

function programInk(theme, background) {
  const rgb = [1, 3, 5].map(i => parseInt(background.slice(i, i + 2), 16));
  const linear = channel => {
    const srgb = channel / 255;
    return srgb <= 0.04045 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
  };
  const light = 0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2]);
  const black = (light + 0.05) / 0.05;
  const white = 1.05 / (light + 0.05);
  const ink = black >= white ? 0 : 255;
  const mix = weight => "#" + rgb.map(channel =>
    Math.round(channel + (ink - channel) * weight).toString(16).padStart(2, "0")
  ).join("");
  const foreground = mix(1);
  return {
    ...theme, foreground, muted: foreground, dim: mix(0.78), hover: mix(0.12),
    accent: foreground, working: foreground, blocked: foreground, done: foreground,
  };
}

export default class Pane extends View {
  init(p, cx) { this.hovered = false; this.bar = browserBar(p, cx); } // FORK(browser): the bar is state, made here, never in render

  button(t, id, icon, command, args) {
    return div()
      .id(id)
      .p(3)
      .rounded(4)
      .text_color(t.dim)
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .on_click((_e, cx) => {
        cx.stop_propagation();
        run(command, args);
      })
      .child(svg(`mods/pane/${icon}.svg`).size(14));
  }

  render(cx) { // FORK(browser): cx, for the browser bar
    const pane = props()?.pane;
    const all = panes();
    const p = all.find(p => p.pane === pane);
    if (!p) return div();
    const base = theme();
    if (p.browser && this.bar) return browserHead(this, base, p, cx); // FORK(browser)
    const background = p.program_background;
    const t = background ? programInk(base, background) : base;
    // A program that sets no title leaves the terminal's address ("t16"): that isn't a name.
    const title = p.title && p.title !== p.terminal && !/^t\d+$/.test(p.title) ? p.title : null;
    const name = sessionName(p) || p.name || ((p.program?.agent || p.program?.shell) && p.program.name) || title || p.program?.name || "terminal"; // FORK(astrolabe-head): sessionName
    const pic = lookDraws(base, p) ? null : icon(p.program, 14, p.focused ? t.foreground : t.dim); // FORK(astrolabe-parts)
    const st = lookDraws(base, p) ? null : p.status; // FORK(astrolabe-parts): headMark draws it
    const trouble = troubleOf(p); if (trouble) return troubleHead(this, t, p, name, pic, trouble); // FORK(astrolabe-trouble)
    return h_flex()
      .id(`pane-head-${pane}`)
      .size_full()
      .px(14)
      .gap(8)
      .items_center()
      .when(!background, el => el.bg(t.background))
      .text_size(12.5)
      .on_hover((hovered, cx) => { this.hovered = hovered; cx.notify(); })
      .when(lookDraws(base, p), el => el.on_size_change(({ width }, cx) => headSized(this, width, cx))) // FORK(astrolabe-steps)
      .pr(endRoom(p, 14)) // FORK(fill-tab): the window's button; it says "zoomed" in the chip's place
      .on_click(() => run("pane.focus", { pane }))
      .when(Boolean(pic), (el) => el.child(div().flex_none().opacity(p.focused || background ? 1 : 0.6).child(pic)))
      .child(div().flex_none().truncate().max_w(260).font_medium().text_color(p.focused ? t.foreground : t.muted).child(name))
      .when(p.zoomed && hoverButtons(), el => el.child(h_flex().id(`ph-zoomed-${pane}`).flex_none().h(20).px(7).gap(5).items_center().rounded(6)
        .bg(t.accent + "24").text_size(11).font_medium().text_color(t.accent).cursor_pointer()
        .hover(s => s.bg(t.accent + "38")).tooltip("Show all panes")
        .on_click((_e, cx) => { cx.stop_propagation(); run("pane.zoom", { pane }); })
        .child(svg("mods/pane/unzoom.svg").size(12))
        .child(`Zoomed · ${all.filter(o => o.tab === p.tab).length} panes`)))
      .child(div().flex_1().truncate().text_color(t.dim).child(p.branch ? `${folder(p.cwd)} · ${p.branch}` : folder(p.cwd)))
      .children(headSteps(base, p, this.headWidth)) // FORK(astrolabe-steps): the agent's planned steps, when the theme names the look
      .children(netPill(t, p)) // FORK(astrolabe-net): an agent pane's network pill, after the folder
      .children(flipButton(t, p)) // FORK(astrolabe-session): flip between terminal and native session view
      .children([contextBadge(t, p)].filter(Boolean)) // FORK(astrolabe-cost)
      .children(headMark(base, p)) // FORK(astrolabe-parts): the status, when the theme names the look
      .when(st === "working", el => el.child(workingMark(t))) // FORK(astrolabe-still): still on the astrolabe layout
      .when(st === "blocked", el => el.child(div().flex_none().px(6).h(18).flex().items_center().rounded(5).bg(t.blocked + "26").text_size(10.5).font_semibold().text_color(t.blocked).child("Needs you")))
      .when(st === "done", el => el.child(div().size(7).flex_none().rounded(4).bg(t.done)))
      .when(this.hovered && hoverButtons(), el => el // FORK(astrolabe-head): hoverButtons
        .when(Boolean(p.terminal), el => el.child(moveButton(t, pane, p.terminal))) // FORK(move)
        .child(this.button(t, `ph-r-${pane}`, "split-right", "pane.split", { direction: "right", pane }))
        .child(this.button(t, `ph-d-${pane}`, "split-down", "pane.split", { direction: "down", pane }))
        .child(this.button(t, `ph-z-${pane}`, p.zoomed ? "unzoom" : "zoom", "pane.zoom", { pane }))
        .child(this.button(t, `ph-x-${pane}`, "close", "pane.close", { pane })));
  }
}
