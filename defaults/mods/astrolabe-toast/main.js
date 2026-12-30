// FORK(astrolabe): the astrolabe layout's notifications (its root's "toast").
// A clone of the shipped toast mod (scripts/fork-mods.test.ts pins the source it
// came from) plus the design's toast move (Linear CAM-2392): it fades in over
// 180 ms (MOTION.base) and an info or success toast is gone after 3.6 s. Errors and warnings,
// and a toast whose poster set its own timeout, keep the app's timing.
// An agent's toast (`kind` "needs" or "finished", Linear CAM-2800) is the quiet
// card: one line, 36 px tall, 300 wide, solid, with a soft shadow. The
// agent's name is bold, then what happened, then the program's notice or the
// project, dimmed. Only "needs you" has a button (`verb`); a
// finished card is dimmer and has none (the whole card goes there). Any other toast with an
// `action` may name it in `verb` ("Undo", "Try again"): it gets that button and a ✕. The window
// opens it frameless (src/window/fork_agent_toasts.rs), so the card is all drawn here.

import { View, div, image, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { props, closeOverlay, run, theme } from "herdr";
import { TEXT, RADIUS, MOTION, RISE_PX, calm, lift, liftText, sink, dim, dimMore } from "astrolabe/tokens.js";

const DOT = { error: "blocked", warning: "working", success: "done", info: "accent" };
// An agent's toast colors by what happened: needing you is the accent (as the
// Needs you row), finishing is done.
const KIND_DOT = { needs: "accent", finished: "done" };

// The dot's theme color for a toast's props.
function dotColor(p) {
  return KIND_DOT[p.kind] ?? DOT[p.level] ?? "accent";
}
const FADE_IN_MS = MOTION.base;
const GONE_MS = 3600;
// The quiet card (an agent's toast): its size. It rises in like every arriving view (tokens.js).
const QUIET = Object.freeze({ w: 300, h: 36 });
// How much faster the dim note gives way than the name when the line is too long.
const NOTE_SHRINK = 100;

// An agent's card in one line: who (bold), what happened, and a dim note (the
// program's notice, else the project). The window titles it "<who> needs you"
// or "<who> finished" and puts the place ("project / tab") in `place`.
function quietLine(p) {
  const title = p.title ?? "";
  const what = p.kind === "needs" ? "needs you" : p.kind === "finished" ? "finished" : "";
  const who = what && title.endsWith(` ${what}`) ? title.slice(0, -what.length - 1) : null;
  const project = typeof p.place === "string" ? p.place.split(" / ")[0] : "";
  const note = typeof p.harness === "string" && p.harness ? p.harness : project;
  return who ? { who, what, note } : { who: title, what: "", note };
}

// Whether this toast goes at GONE_MS: only a quiet one whose poster left the timing to us.
function closesEarly(p) {
  return (p.level ?? "info") !== "error" && p.level !== "warning" && p.timeout === undefined;
}

export default class Toast extends View {
  // The first render draws it clear; the timer's render sets full opacity, which `transition` eases in.
  init(_props, cx) {
    const p = props() ?? {};
    if (!cx.timer) return void (this.shown = true);
    cx.timer.after(16, (cx) => { this.shown = true; cx.notify(); });
    if (closesEarly(p)) cx.timer.after(GONE_MS, () => closeOverlay(p.overlay));
  }

  render(cx) {
    const t = theme();
    const p = props() ?? {};
    const login = /^([a-z0-9][a-z0-9_.-]{0,31}) needs login; run hc machine login \1$/.exec(p.body ?? "");
    const command = login ? `hc machine login ${login[1]}` : null;
    const go = () => {
      if (p.action?.name) run(p.action.name, p.action.args ?? {});
      closeOverlay(p.overlay);
    };
    if (p.kind) return this.quiet(t, p, go, p.kind === "needs");
    const text = (value) => p.fitHeight
      ? div().child(value)
      : div().truncate().child(typeof value === "string" ? value.split("\n", 1)[0] : value);
    return h_flex()
      .id("toast")
      .opacity(this.shown ? 1 : 0)
      .transition("opacity", FADE_IN_MS)
      .when(p.fitHeight, (el) => el.w_full().min_h(70).flex_none().py(12))
      .when(!p.fitHeight, (el) => el.size_full())
      .px(16)
      .gap(12)
      .items_center()
      .bg(t.popover)
      .cursor_pointer()
      .hover(lift(t)).active(sink)
      .relative()
      .on_click(go)
      .child(p.icon ? image(p.icon).w(18).h(18).flex_none() : div().size(8).rounded(RADIUS.pill).flex_none().bg(t[dotColor(p)]))
      .child(
        v_flex()
          .flex_1()
          .overflow_hidden()
          .child(h_flex().gap(8).items_center().min_w(0)
            .child(text(login ? `${login[1]} needs a login: run` : p.title ?? "").min_w(0).font_semibold().text_size(TEXT.body).text_color(t.foreground)))
          .when(!login && Boolean(p.body), (el) => el.child(text(p.body).text_size(TEXT.meta).text_color(t.muted)))
          .when(Boolean(login), (el) => el.child(h_flex().gap(8).items_center()
            .child(div().flex_1().min_w(0).truncate().tooltip(command).text_size(TEXT.meta).text_color(t.muted).child(command))
            .child(div().id("toast-login-copy").flex_none().px(8).py(4).rounded(RADIUS.control).bg(t.raised)
              .text_size(TEXT.meta).text_color(t.foreground).cursor_pointer().hover(lift(t)).active(sink)
              .on_click((_e, cx) => { cx.stop_propagation(); cx.write_to_clipboard(command); this.copied = true; cx.notify(); })
              .child(this.copied ? "Copied" : "Copy")))),
      )
      .when(Boolean(p.verb && p.action?.name), (el) => el
        .child(div().id("toast-act").flex_none().px(8).py(4).rounded(RADIUS.control).bg(t.raised)
          .text_size(TEXT.meta).font_medium().text_color(t.foreground).cursor_pointer().hover(lift(t)).active(sink)
          .on_click((_e, cx) => { cx.stop_propagation(); go(); })
          .child(p.verb))
        .child(div().id("toast-close").flex_none().size(24).flex().items_center().justify_center().rounded(RADIUS.control)
          .text_size(TEXT.meta).text_color(t.muted).cursor_pointer().tooltip("Dismiss").hover(liftText(t)).active(sink)
          .on_click((_e, cx) => { cx.stop_propagation(); closeOverlay(p.overlay); })
          .child(svg("mods/workspace-chrome/x.svg").size(12))));
  }

  // An agent's toast: the quiet one-line card, centered in its frameless slot.
  // The card is solid and the hover and press tints sit on a face inside it:
  // the slot has no background, so a see-through card (or a hover that swaps
  // its fill for the theme's see-through `hover`) shows the terminal's text
  // through it. A finished card dims its face, not its fill, for the same reason.
  quiet(t, p, go, needs) {
    const line = quietLine(p);
    return div().id("toast").size_full().flex().items_center().justify_center()
      .child(div().id("toast-card")
        .relative().top(this.shown || calm() ? 0 : RISE_PX).opacity(this.shown ? 1 : 0)
        .transition("top", MOTION.base).transition("opacity", MOTION.base)
        .w(QUIET.w).h(QUIET.h).flex_none()
        .rounded(RADIUS.card).bg(t.popover).border(1).border_color(t.border).shadow_sm()
        .child(h_flex().id("toast-face").size_full().pl(12).pr(needs ? 8 : 12).gap(12).items_center()
          .rounded(RADIUS.card).opacity(needs ? 1 : 0.85)
          .cursor_pointer().hover(lift(t)).active(sink)
          .on_click(go)
          .child(div().size(8).rounded(RADIUS.pill).flex_none().bg(t[dotColor(p)]))
          // The words never run under the button: "needs you" keeps its width, the note gives
          // way mostly first (NOTE_SHRINK), then the name, each cut with an ellipsis.
          .child(h_flex().flex_1().min_w(0).overflow_hidden().gap(4).items_center().text_size(TEXT.body)
            .child(div().min_w(0).flex_shrink(1).max_w(150).truncate().font_semibold().text_color(t.foreground).child(line.who))
            .when(Boolean(line.what), (el) => el.child(div().flex_none().text_color(t.foreground).child(line.what)))
            .when(Boolean(line.note), (el) => el.child(div().min_w(0).flex_shrink(NOTE_SHRINK).truncate().text_size(TEXT.meta).text_color(t.dim).child(line.note))))
          .when(needs && Boolean(p.verb), (el) => el.child(div().id("toast-verb").flex_none().px(8).py(4).rounded(RADIUS.control).text_size(TEXT.meta)
            .bg(t.accent).text_color(t.accent_foreground ?? t.background).font_weight(600)
            .cursor_pointer().hover(dim).active(dimMore)
            .on_click((_e, cx) => { cx.stop_propagation(); go(); })
            .child(p.verb)))));
  }
}
