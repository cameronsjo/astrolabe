// FORK(astrolabe-phone): Add your phone. It shows a code, the Astrolabe app on the phone scans it, and the
// phone is in: no command to copy, no address to type, no fingerprint to compare.
//
// `astrolabe-ctl phone code` makes the code and `phone wait` says how it went; how that works, and why it is
// safe, is at the top of astrolabe/crates/astrolabe-ctl/src/phone.rs. The code is a key while it is open, so
// it is drawn here and nowhere else: never logged, copied or shown in an error.

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { checking, closeOverlay, props, theme } from "herdr";
import { HEADLINE, RADIUS, TEXT, action, commands, failure, lift, load, plain, sink } from "astrolabe";
import { qr } from "./qr.js";

const X = "mods/workspace-chrome/x.svg";
const CHECK = "mods/workspace-chrome/circle-check.svg";
const SETTING = "x-apple.systempreferences:com.apple.Sharing-Settings.extension?Services_RemoteLogin";
// The code's own colors, in every theme: a camera wants dark on light.
const INK = "#20203e", PAPER = "#fffaf0";
const CODE = 268; // px, the code with its margin
const LOOK_AGAIN = 3_000; // ms between looks while a setting is off

// What stands in the way, by the name astrolabe-ctl gives it.
export const BLOCKED = {
  remote_login_off: { title: "Turn on Remote Login", says: "It lets your phone sign in to this Mac. Turn it on in the window that opens, and the code shows up here by itself.", button: "Open the setting" },
  tailscale_off: { title: "Turn on Tailscale", says: "Your phone reaches this Mac through it. The code shows up here once it's on.", button: "Open Tailscale" },
  no_tailscale: { title: "This Mac needs Tailscale", says: "Your phone reaches this Mac through it, from anywhere. Install it and sign in, and the code shows up here.", button: null },
};

// The last line of JSON a command printed, or null.
export function answer(out) {
  try {
    return JSON.parse(String(out?.stdout ?? "").trim().split("\n").at(-1));
  } catch {
    return null;
  }
}

// 287 → "4:47".
export const left = (seconds) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;

// A row's dark squares as runs, [start, length], so a code is hundreds of boxes and not thousands.
export function runs(row) {
  const out = [];
  row.forEach((on, i) => {
    if (on && row[i - 1]) out.at(-1)[1] += 1;
    else if (on) out.push([i, 1]);
  });
  return out;
}

export default class AddPhone extends View {
  init(_props, cx) {
    this.rows = null;
    this.ends = 0;
    this.added = null; // the phone that came in: { name, key }
    this.gone = false; // it was taken out again
    this.handle = cx.focus_handle();
    this.handle.focus();
    commands(cx);
    this.makes = load({
      id: "phone-code", doing: "Making a code", limit: 40_000, failed: "The code couldn't be made.",
      run: async (go) => {
        const out = await go.exec("astrolabe-ctl", ["phone", "code"]);
        const said = answer(out);
        // A helper from before this window prints how to use it, and no JSON.
        if (!said || (!said.ok && !BLOCKED[said.why])) {
          // Out of the way of what went wrong: the setting it last waited for is on by now.
          this.makes.value = undefined;
          this.makes.at = null;
          if (said) throw failure("The code couldn't be made.", said.details);
          throw failure("Astrolabe's helper on this Mac is older than this window. Quit Astrolabe and open it again.", out.stderr);
        }
        if (said.ok) {
          this.rows = qr(said.code);
          this.ends = Date.now() + said.seconds * 1000;
          this.waits.drop();
          this.waits.start(go.cx, said.id);
        }
        return { ok: said.ok, why: said.why ?? null, mac: said.mac ?? "" };
      },
    });
    this.waits = load({
      id: "phone-wait", doing: "Waiting for your phone", limit: 330_000, failed: "This window lost track of the code. Show a new one.",
      run: async (go, id) => {
        // The code is good while this runs, so closing the window ends it. A dead one never stays on screen.
        const mine = this.rows;
        let said = null;
        try {
          said = answer(await go.exec("astrolabe-ctl", ["phone", "wait", id]));
        } finally {
          if (this.rows === mine) this.rows = null;
        }
        if (!said) throw failure("This window lost track of the code. Show a new one.");
        if (said.ok) this.added = { name: said.added.replace(/^astrolabe-/, ""), key: said.key };
        return said;
      },
    });
    this.forgets = action({
      id: "phone-forget", label: "Not yours? Take it out", doing: "Taking it out", limit: 10_000, stopped: "Nothing was changed.", failed: "It couldn't be taken out.",
      run: async (go, key) => {
        if (!answer(await go.exec("astrolabe-ctl", ["phone", "forget", key]))?.ok) throw failure("It couldn't be taken out.");
        this.gone = true;
      },
    });
    this.opens = action({
      id: "phone-open", label: "Open the setting", doing: "Opening", limit: 10_000, stopped: "Nothing was changed.", failed: "It couldn't be opened.",
      run: (go, target) => go.must("open", target, {}, "It couldn't be opened."),
    });
    if (checking()) return;
    this.makes.start(cx);
    // A setting turned on shows the code by itself. A code on screen counts down.
    cx.timer.every(LOOK_AGAIN, (cx) => { if (this.blocked()) this.makes.tick(cx); });
    cx.timer.every(1_000, (cx) => { if (this.rows) cx.notify(); });
  }

  blocked() {
    return this.makes.value?.ok === false ? BLOCKED[this.makes.value.why] : null;
  }

  close() {
    closeOverlay(props().overlay);
  }

  // The code. One box for the paper and one for each run of dark squares.
  code(t) {
    const n = this.rows.length, square = Math.floor(CODE / (n + 8)), edge = Math.floor((CODE - n * square) / 2);
    return div().id("phone-code").relative().size(CODE).flex_none().rounded(RADIUS.card).bg(PAPER).border_1().border_color(t.border)
      .role("image").accessibility_label("The code to scan with Astrolabe on your phone")
      .children(this.rows.flatMap((row, r) => runs(row).map(([c, length]) =>
        div().absolute().left(edge + c * square).top(edge + r * square).w(length * square).h(square).bg(INK))));
  }

  step(t, number, words) {
    return h_flex().gap(12).items_start()
      .child(div().w(12).flex_none().text_color(t.dim).child(String(number)))
      .child(div().flex_1().min_w(0).line_height("20px").child(words));
  }

  // What the window holds now: { title, body }.
  now(t) {
    if (this.gone) {
      return { title: "That phone is out", body: v_flex().gap(16).items_start()
        .child(div().max_w(460).line_height("20px").text_color(t.muted).child(`${this.added.name} can't sign in to this Mac again. If it wasn't yours, restart this Mac to end anything it left open.`))
        .child(plain(t, "phone-done", "Close", () => this.close())) };
    }
    if (this.added) {
      return { title: "Your phone is in", body: v_flex().gap(16).items_start()
        .child(h_flex().gap(12).items_center().child(svg(CHECK).size(24).flex_none().text_color(t.ansi2))
          .child(div().min_w(0).line_height("20px").child(`${this.added.name} can reach the agents on ${this.makes.value?.mac || "this Mac"} from anywhere, with Face ID each time.`)))
        .child(h_flex().gap(12)
          .child(plain(t, "phone-done", "Close", () => this.close()))
          .child(this.forgets.view(t, { args: [this.added.key] }))) };
    }
    const off = this.blocked();
    if (off) {
      const target = this.makes.value.why === "tailscale_off" ? ["-a", "Tailscale"] : [SETTING];
      return { title: off.title, body: v_flex().gap(16).items_start()
        .child(div().max_w(460).line_height("20px").text_color(t.muted).child(off.says))
        .when(Boolean(off.button), (el) => el.child(this.opens.view(t, { primary: true, label: off.button, args: [target] }))) };
    }
    if (this.rows) {
      const seconds = Math.max(0, Math.round((this.ends - Date.now()) / 1000));
      return { title: "Add your phone", body: h_flex().gap(32).items_start().flex_wrap()
        .child(this.code(t))
        .child(v_flex().flex_1().min_w(220).gap(16)
          .child(this.step(t, 1, "Open Astrolabe on your iPhone."))
          .child(this.step(t, 2, "Tap Scan the code, and point it here."))
          .child(div().text_size(TEXT.meta).line_height("18px").text_color(t.dim)
            .child(`Your phone can then run anything you can on this Mac. The code works once, for ${left(seconds)} more.`))) };
    }
    // Between codes: it ran out, a newer window has one, or something went wrong.
    const over = this.waits.value?.ok === false && !this.makes.busy();
    if (over || this.waits.error) {
      return { title: "That code is over", body: v_flex().gap(16).items_start()
        .child(div().text_color(t.muted).child(this.waits.error?.says ?? "Nobody scanned it in five minutes, or a newer one took its place."))
        .child(plain(t, "phone-again", "Show a new code", (_e, cx) => { this.waits.drop(); this.waits.value = undefined; this.waits.error = null; this.makes.value = undefined; this.makes.at = null; this.makes.start(cx); })) };
    }
    return { title: "Add your phone", body: v_flex().w_full().h(CODE).child(this.makes.pane(t) ?? div()) };
  }

  render() {
    const t = theme();
    const { title, body } = this.now(t);
    return v_flex().id("astrolabe-phone").track_focus(this.handle)
      .on_key_down((e, cx) => { if (e.key === "escape") { this.close(); cx.stop_propagation(); } })
      .w_full().p(24).gap(24).bg(t.background).text_color(t.foreground).text_size(TEXT.body)
      .child(h_flex().gap(12).items_center()
        .child(div().flex_1().min_w(0).font_family(HEADLINE.face).text_size(TEXT.display).child(title))
        .child(div().id("phone-close").size(28).flex_none().rounded(RADIUS.control).flex().items_center().justify_center().text_color(t.dim)
          .cursor_pointer().role("button").accessibility_label("Close").hover(lift(t)).active(sink)
          .on_click(() => this.close()).child(svg(X).size(16))))
      .child(body);
  }
}
