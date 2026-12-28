// FORK(custom-look): Look's Background row and its colors. A color picked here goes into a copy of the
// theme that the person owns (`themes/<name>-custom.json`), which the app then uses; the shipped theme's
// file stays as it is, and light and dark each have their own copy.
import { div, PathBuilder, Background } from "gpui-kit";
import { v_flex, h_flex, Input, InputState, Popup } from "gpui-base";
import { appHome, readTextFile, run, settings, themes, writeTextFile } from "herdr";
import { fromHsv, isHex, isLight, recolor, shippedName, SWATCHES, themeText, toHsv } from "./fork-theme-file.js";

const WIDE = 208, TALL = 128, HUE = 14;

const BACKGROUND = { title: "Background", about: "On Home and Usage in dark mode. Light mode is plain paper.",
  path: ["look", "background"], def: "starry", kind: "choice", choices: [["starry", "Starry"], ["plain", "Plain"]] };

const RECT = () => PathBuilder.fill().move_to("0%", "0%").line_to("100%", "0%").line_to("100%", "100%").line_to("0%", "100%").close().build();
const fade = (angle, from, to) => globalThis.window.paint_path(RECT(), Background.linear_gradient(angle, from, to)).absolute().top(0).left(0).size_full();
const within = (at, size) => Math.max(0, Math.min(1, size > 0 ? at / size : 0));

// The app reads every theme's file for the list, so one drawing asks once.
let listed = null;
function colorsOf(name) {
  if (!listed) {
    listed = new Map(themes().map((x) => [x.name, x.colors]));
    Promise.resolve().then(() => { listed = null; });
  }
  return listed.get(name);
}
const fileOf = (name) => `${appHome()}/themes/${name}.json`;
/** The theme `name` is a copy of, or itself. */
const baseOf = (name) => (colorsOf(shippedName(name)) ? shippedName(name) : name);
const parsed = (text) => { try { return JSON.parse(text); } catch { return null; } };
// Never written over: a file with a mistake in it is for the person to see.
const mistake = (name) => `themes/${name}.json has a mistake in it. Fix it first, or delete it.`;
function readable(name, raw) {
  const file = parsed(raw);
  if (!file) throw new Error(mistake(name));
  return file;
}
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// The theme's file as an object. A built-in one has no file: it is written out from its colors.
async function readTheme(name) {
  const raw = await readTextFile(fileOf(name));
  return { raw, file: raw === null ? themeText(colorsOf(name)) : readable(name, raw) };
}

// Where a first color goes: the copy's name, or the next number when the person has colors in that one.
async function freeCopy(base, baseFile) {
  for (let n = 1; ; n++) {
    const name = `${base}-custom${n > 1 ? `-${n}` : ""}`;
    const raw = await readTextFile(fileOf(name));
    if (raw === null || same(parsed(raw), baseFile)) return { name, raw };
  }
}

export const colorRows = {
  initColors() {
    this.hexInput = InputState.new({ placeholder: "#rrggbb" });
    const typed = () => (isHex(this.hexInput.value()) ? this.hexInput.value().trim().toLowerCase() : null);
    this.hexInput.on("change", (_e, cx) => {
      if (this.draft && typed() && typed() !== this.draft.hex) { this.draft = { ...this.draft, hex: typed(), hsv: toHsv(typed()) }; cx.notify(); }
    });
    this.hexInput.on("submit", (_e, cx) => { if (this.draft && typed()) this.saveColor(this.draft.swatch, typed(), cx); });
  },

  hasSky() {
    const s = settings();
    return [s.theme_dark, s.theme_light].some((name) => colorsOf(name)?.sky1);
  },

  backgroundData() { return this.hasSky() ? [BACKGROUND] : []; },
  backgroundRows(t) { return this.backgroundData().map((row) => this.forkRow(t, row)); },

  /** Look's rows that "Reset this page" puts back, and whether a mode uses a copy of its theme. */
  lookReset(t) {
    const s = settings();
    const copies = [s.theme_dark, s.theme_light].filter((name) => baseOf(name) !== name);
    const rows = [BACKGROUND, { path: ["appearance"], def: "system" }];
    if (!copies.length && !this.isChanged(rows)) return null;
    return this.resetLink(t, "st-reset-page", "Reset this page", (_e, cx) => {
      this.resetRows(rows, cx, "page");
      for (const name of copies) this.resetColors(name, cx);
    }, "Reset this page");
  },

  // The app leaves a theme file that is gone or has a mistake in it out of its list, and shows its default colors.
  brokenCopy(t, name) {
    return v_flex().w_full()
      .child(h_flex().justify_between().child(this.heading(t, "Colors"))
        .child(this.resetLink(t, "st-reset-colors", "Reset", (_e, cx) => this.resetColors(name, cx), "Reset colors")))
      .child(this.card(t, [div().px(16).py(8).child(this.notice(t, `themes/${name}.json is missing or has a mistake in it. Reset goes back to the theme.`))]));
  },

  // Null where a color picked here wouldn't show. A layout can set colors over its theme's, and one with
  // a single theme for light and dark can't switch the mode that theme isn't made for.
  colorGroup(t) {
    const { theme: name, dark, colors: over = {} } = settings();
    const colors = colorsOf(name), base = colorsOf(baseOf(name));
    if (!colors && base) return this.brokenCopy(t, name);
    if (!colors || !base || isLight(colors.background) === Boolean(dark)) return null;
    if (this.copyInUse?.to === name) this.copyInUse = null;
    const shown = SWATCHES.filter((swatch) => swatch.shows(colors) && !Object.hasOwn(over, swatch.key));
    if (!shown.length) return null;
    const row = h_flex().w_full().px(8).py(12).flex_wrap().gap_y(8)
      .children(shown.map((swatch) => this.swatch(t, swatch, colors, base)));
    const error = this.settingsErrors?.colors;
    return v_flex().w_full()
      .child(h_flex().justify_between().child(this.heading(t, "Colors"))
        .when(baseOf(name) !== name, (el) => el.child(this.resetLink(t, "st-reset-colors", "Reset", (_e, cx) => this.resetColors(name, cx), "Reset colors"))))
      .child(this.card(t, error ? [row, div().px(16).py(8).child(this.notice(t, error))] : [row]))
      .child(this.caption(t, "Saves your own copy of the theme. Dark and light keep their own colors."));
  },

  swatch(t, swatch, colors, base) {
    const open = this.draft?.swatch === swatch;
    const hex = open ? this.draft.hex : colors[swatch.key];
    const trigger = v_flex().id(`st-color-${swatch.key}`).w(84).px(4).py(4).gap(8).items_center().rounded(8).cursor_pointer()
      .role("button").accessibility_label(`${swatch.title}, ${hex}`)
      .hover((s) => s.bg(t.rowHover))
      .on_click((_e, cx) => (open ? this.closeColor(cx) : this.openColor(swatch, hex, cx)))
      .child(div().w(40).h(26).rounded(6).border_1().border_color(open ? t.foreground : t.border).p(2)
        .child(div().size_full().rounded(4).border_1().border_color(t.border).bg(hex)))
      .child(div().text_size(12).text_color(t.muted).whitespace_nowrap().child(swatch.title));
    const changed = base[swatch.key] !== colors[swatch.key];
    return Popup.new(`st-color-pop-${swatch.key}`, trigger).when(open, (el) => el.content(this.colorPicker(t, changed)));
  },

  openColor(swatch, hex, cx) {
    this.draft = { swatch, hex, hsv: toHsv(hex) };
    this.hexInput.set_value(hex);
    this.hexInput.focus();
    cx.notify();
  },

  closeColor(cx) {
    this.draft = null;
    this.handle.focus();
    cx.notify();
  },

  colorPicker(t, changed) {
    const { swatch, hex, hsv: [h, s, v] } = this.draft;
    const pick = (hsv, cx) => {
      const hex = fromHsv(hsv);
      this.draft = { ...this.draft, hsv, hex };
      this.hexInput.set_value(hex);
      cx.notify();
    };
    // A press or a drag shows the color here; letting go saves it.
    const area = (id, w, tall, at) => div().id(id).relative().w(w).h(tall).flex_none().cursor_pointer()
      .on_mouse_down("left", (e, cx) => { this.dragging = id; at(e, cx); })
      .on_window_mouse_move((e, cx) => { if (this.dragging === id && e.pressed_button === "left") at(e, cx); })
      .on_window_mouse_up("left", (_e, cx) => {
        if (this.dragging !== id) return;
        this.dragging = null;
        if (this.draft) this.saveColor(this.draft.swatch, this.draft.hex, cx);
      });
    const part = (e, side) => within(e.local_position?.[side === "width" ? "x" : "y"] ?? 0, e.bounds?.[side] ?? 0);
    const knob = (x, y) => div().absolute().left(x - 6).top(y - 6).size(12).rounded_full().border_2().border_color("#ffffff").shadow_sm();
    return v_flex().id("st-color-picker").p(10).gap(10).rounded(8).border_1().border_color(t.border).bg(t.card)
      .on_mouse_down_out((_e, cx) => this.closeColor(cx))
      .child(area("st-color-shade", WIDE, TALL, (e, cx) => pick([h, part(e, "width"), 1 - part(e, "height")], cx))
        .child(div().absolute().inset_0().bg(fromHsv([h, 1, 1])))
        .child(fade(90, "#ffffff", "#ffffff00"))
        .child(fade(180, "#00000000", "#000000"))
        .child(knob(s * WIDE, (1 - v) * TALL)))
      .child(area("st-color-hue", WIDE, HUE, (e, cx) => pick([part(e, "width") * 360, s, v], cx))
        .children(Array.from({ length: 6 }, (_, i) => div().absolute().top(0).left((i * WIDE) / 6).w(WIDE / 6 + 0.5).h(HUE)
          .child(fade(90, fromHsv([i * 60, 1, 1]), fromHsv([(i + 1) * 60, 1, 1])))))
        .child(knob((h / 360) * WIDE, HUE / 2)))
      .child(h_flex().w(WIDE).gap(8).items_center()
        .child(div().size(24).flex_none().rounded(6).border_1().border_color(t.border).bg(hex))
        .child(Input.new(this.hexInput).flex_1().min_w(0).h(28).px(8).rounded(6).border_1().border_color(t.border)
          .text_size(12.5).text_color(t.foreground).accessibility_label(`${swatch.title} color`))
        .when(Boolean(changed), (el) => el.child(this.resetLink(t, "st-color-reset", "Reset", (_e, cx) => {
          this.saveColor(swatch, null, cx);
          this.closeColor(cx);
        }, `Reset ${swatch.title}`))));
  },

  // One save after another: each starts from the theme the last one left.
  colorWork(cx, work) {
    delete (this.settingsErrors ??= {}).colors;
    const next = (this.colorQueue ?? Promise.resolve()).then(work);
    this.colorQueue = next.catch(() => {});
    cx.spawn(async (cx) => {
      try {
        await next;
      } catch (e) {
        this.settingsErrors.colors = String(e?.message ?? e);
      }
      cx.notify();
    });
  },

  // hex: the color, or null for the theme's own.
  saveColor(swatch, hex, cx) {
    this.colorWork(cx, async () => {
      const name = this.copyInUse?.from === settings().theme ? this.copyInUse.to : settings().theme;
      const base = baseOf(name), colors = colorsOf(base);
      if (hex && swatch.key === "background" && isLight(hex) !== isLight(colors.background))
        throw new Error(isLight(hex) ? "That is a light color, and this is the dark theme. Switch Color mode to change the light one." : "That is a dark color, and this is the light theme. Switch Color mode to change the dark one.");
      const { file: baseFile } = await readTheme(base);
      const own = name !== base;
      const target = own ? { name, raw: await readTextFile(fileOf(name)) } : await freeCopy(base, baseFile);
      const next = recolor(own ? readable(name, target.raw) : baseFile, baseFile, colors, swatch, hex);
      await writeTextFile(fileOf(target.name), `${JSON.stringify(next, null, 2)}\n`, target.raw);
      // The app takes up the copy a moment after it is asked to; a color saved before that goes there too.
      this.copyInUse = own ? this.copyInUse : { from: base, to: target.name };
      if (!own) run("app.theme", { name: target.name });
    });
  },

  // The copy gets its theme's colors back, so it is free for the next change. Anything else changed in it stays.
  resetColors(name, cx) {
    this.draft = null;
    this.colorWork(cx, async () => {
      const base = baseOf(name), { file } = await readTheme(base);
      this.copyInUse = null;
      run("app.theme", { name: base });
      const raw = await readTextFile(fileOf(name));
      if (!parsed(raw)) return; // gone, or left as it is for the person to see
      const next = SWATCHES.reduce((theme, swatch) => recolor(theme, file, colorsOf(base), swatch, null), parsed(raw));
      await writeTextFile(fileOf(name), `${JSON.stringify(next, null, 2)}\n`, raw);
    });
  },
};
