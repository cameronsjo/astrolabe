// A browser pane's header (sheet-pane's, drawn through fork.js, for a pane with PaneInfo.browser):
// back, forward, reload, the profile (FORK(browser-profiles)), the address, zoom, the viewport, open in the default
// browser, copy as markdown, DevTools. Only commands any mod may run. The address is what
// browsers() gives: scheme and host only (CAM-2398). While nobody edits it, the
// field is not drawn and an `address` slot (nativeView) takes its place, where
// the window paints the page's whole address (CAM-2531). A click on the slot
// draws the field with that whole address in it, from browserAddress(), and
// gives it the keyboard; the text goes again when the field closes. So the address reads once (herdr-app#224, #228). With no page yet, or a
// held query, the field stays. Whichever shows keeps ADDRESS_MIN, so the held
// note, zoom and the rest clip first; `browser.copy_url` (cmd-shift-c, the palette)
// copies the whole address, and this bar never runs it. Enter opens a clear url, searches plain
// words, and holds anything else with a "Not searched" note and a Search
// button (decide()); Enter on the unchanged field only hands the keyboard
// back to the page; Esc puts the page's address back. One magnifier opens the zoom and page size menu
// (the browser-zoom mod) and says either once it isn't at its default; the profile is its letter alone.
// Nothing here waits for the pointer, so the address keeps its width.
// A narrow bar keeps the address's room: the magnifier leaves out the page size, and open in the
// default browser goes. A bar not measured yet counts as narrow.

import { div, svg } from "gpui-kit";
import { h_flex, InputState, Input } from "gpui-base";
import { browserAddress, browsers, layout, nextCommand, run, openOverlay, settings, shared } from "herdr";
import { nativeView } from "herdr-native";
import { badge, profilesOf } from "astrolabe/badge.js";
import Strip from "astrolabe/strip.js";
import { reaches } from "astrolabe/tokens.js";

/** Whether `text` is a hostname by the strict rule (the host's `strict_host`
 *  too, which has no IPv6 case): localhost, an IPv4 address, a bracketed IPv6 literal, or labels of
 *  ASCII letters, digits and - (1-63 each, none starting or ending with -,
 *  253 in all) whose last is letters only, at least 2. A pasted JWT, or a
 *  dotted secret whose last label holds a digit, `_` or one letter, fails, so
 *  it is never looked up as a host. A dotted string whose last label is
 *  letters only passes and is looked up (an accepted limit, plan Q3). */
export function strictHost(text) {
  const h = text.toLowerCase();
  if (h === "localhost" || /^\[[0-9a-f:.]+\]$/.test(h)) return true;
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(h)) return h.split(".").every((n) => Number(n) <= 255);
  const labels = h.split(".");
  return h.length <= 253
    && labels.length >= 2
    && labels.every((l) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(l))
    && /^[a-z]{2,}$/.test(labels[labels.length - 1]);
}

/** One word of a plain query: letters and digits, with ' ’ . + # - inside and
 *  ? ! , . at its end (what is rust?, node.js, c++, hello,). */
const WORD = /^[\p{L}\p{N}][\p{L}\p{N}'’.+#-]*[?!,]?$/u;

/** A number word: decimal digits (any script), groups joined by any joiner
 *  WORD allows inside a word, and WORD's end mark. Keep the joiners equal to
 *  WORD's, or a code joined by the missing one searches unheld (CAM-2538). */
const NUMBER_WORD = /^\p{Nd}+(?:['’.+#-]\p{Nd}+)*[?!,.]?$/u;

/** Whether `text` reads as a plain-words query, safe to send to a search
 *  engine unasked: every word is a WORD; no word of 20 or more characters
 *  but all-lowercase letters; no run of 6 or more digits in a word, and no
 *  6 or more digits across adjacent number words (digits joined by any
 *  joiner WORD allows, - . ' ’ + #, inside a word, or by spaces between
 *  them: a code or card number typed in groups, "482 913", "482-913",
 *  "482+913", "1234 5678 9012 3456"). A digit is any Unicode decimal digit
 *  (\p{Nd}: full-width "４８２９１３", Arabic-Indic "٤٨٢٩١٣"), as WORD
 *  accepts them (CAM-2538); and a one-word
 *  query of 8 or more characters doesn't mix letters and digits.
 *  An allowlist of what a query looks like, not a list of key formats.
 *  Accepted limits (CAM-2398 plan, Q3): a short mixed word inside a longer
 *  query ("rust 1a2b3c"), a run-together lowercase passphrase, and one
 *  letters-only word under 20 characters ("Kubernetes", or a password
 *  like it) still pass. */
export function plainWords(text) {
  const words = text.trim().split(/\s+/);
  if (!words.every((w) => WORD.test(w))) return false;
  if (words.some((w) => w.length >= 20 && !/^[\p{Ll}'’-]+[?!,.]?$/u.test(w))) return false;
  let digits = 0; // in the current run of adjacent number words
  for (const w of words) {
    if (/\p{Nd}{6}/u.test(w)) return false;
    digits = NUMBER_WORD.test(w) ? digits + w.replace(/\P{Nd}/gu, "").length : 0;
    if (digits >= 6) return false;
  }
  const w = words[0];
  if (words.length === 1 && w.length >= 8 && /\p{L}/u.test(w) && /\p{N}/u.test(w)) return false;
  return true;
}

/** What Enter does with the field's text, given the address it shows:
 *  { leave } (empty or unchanged), { open: url } (an http, https or
 *  about:blank url as typed, the only ones a page opens; another scheme is
 *  held, so pasted "name:value" text never reaches the navigate error; a
 *  strict host, then a port or path, with https://, or http:// for
 *  localhost and IP literals; a dotless name:port with http://),
 *  { search: url } (plain words), or { held: url } (anything else, with the
 *  search url the person may still choose). */
export function decide(text, shown) {
  const s = text.trim();
  if (!s || s === shown) return { leave: true };
  const search = "https://duckduckgo.com/?q=" + encodeURIComponent(s);
  // A space typed into the shown address's path or query is part of it. Pasted text with another
  // site's address and more after it stays held.
  const site = (u) => /^https?:\/\/[^\s/?#]+(?=[/?#])/i.exec(u ?? "")?.[0];
  if (site(s) && site(s) === site(shown) && s.indexOf("://", 8) < 0) return { open: s.replace(/\s/g, encodeURIComponent) };
  const words = () => (plainWords(s) ? { search } : { held: search });
  if (/\s/.test(s)) return words();
  if (/^[a-z][a-z0-9+.-]*:(?!\d)/i.test(s)) return /^(https?:\/\/|about:blank$)/i.test(s) ? { open: s } : { held: search };
  // A port past 65535 marks no address.
  if (Number(/^[^/?#]*:(\d+)(?:[/?#]|$)/.exec(s)?.[1] ?? 0) > 65535) return words();
  const m = /^([^/?#]+?)(?::\d{1,5})?(?:[/?#].*)?$/.exec(s);
  if (m && strictHost(m[1])) {
    const local = m[1].toLowerCase() === "localhost" || m[1].startsWith("[") || /^[\d.]+$/.test(m[1]);
    return { open: (local ? "http://" : "https://") + s };
  }
  if (/^[a-z0-9-]+:\d{1,5}(?:[/?#].*)?$/i.test(s)) return { open: "http://" + s };
  return words();
}

/** Whether a held query's note stays: until the page moves off the address
 *  it was held on. */
export function stillHeld(held, url) {
  return Boolean(held) && held.at === url;
}

/** Below this bar width (px, at zoom 1) the bar is narrow: no page size by the magnifier, no open in the default browser. */
export const NARROW = 340;

/** The least width (px) the address field keeps. */
const ADDRESS_MIN = 64;

/** What the magnifier says of the page's size: nothing at fit, the preset, or the size. */
export function viewportLabel(viewport) {
  if (!viewport) return null;
  if (viewport.preset) return viewport.preset[0].toUpperCase() + viewport.preset.slice(1);
  return `${viewport.width}×${viewport.height}`;
}

export default class BrowserBar {
  // Created from sheet-pane's init (fork.js browserBar): state can't be made during render.
  constructor(cx) {
    this.input = InputState.new({ placeholder: "Search or enter an address" });
    this.editing = false;
    this.opening = false; // the slot was clicked: the field is drawn and about to take the keyboard
    this.focused = false;
    this.shown = null; // the url the field holds while nobody edits it
    this.whole = null; // the page's whole address, from when the field opened until it closes
    this.narrow = true; // narrower than NARROW when last measured; unmeasured counts as narrow
    this.measured = false;
    this.input.on("focus", (_e, cx) => {
      this.editing = true;
      this.opening = false;
      this.input.set_selected_range({ start: 0, end: this.input.value().length });
      cx.notify();
    });
    this.input.on("blur", (_e, cx) => { this.editing = false; this.opening = false; this.shown = null; if (!this.held) this.whole = null; cx.notify(); });
    this.input.on("submit", (_e, cx) => { this.go(); cx.notify(); });
    // The person's typing ends a hold; a value set back to the held text doesn't.
    this.input.on("change", (_e, cx) => {
      if (this.held && this.input.value() !== this.held.text) { this.held = null; cx.notify(); }
    });
    this.strip = new Strip(); // FORK(browser-tabs): the pane's pages, for the astrolabe layout's first row
    this.held = null; // { search, text, at }: a query held back, its search url, and the address it was held on
    if (cx && typeof cx.spawn === "function" && typeof nextCommand === "function") {
      cx.spawn(async (cx) => {
        for (;;) {
          let cmd;
          try {
            cmd = await nextCommand();
          } catch {
            break;
          }
          if (String(cmd ?? "").split(":")[0] === "focus-address" && this.focused && this.browser) {
            this.open(cx);
          }
        }
      });
    }
  }

  go() {
    const d = decide(this.input.value(), this.whole ?? this.url);
    if (d.held) {
      // Not sent anywhere: the field keeps the text and the keyboard; the note says so.
      this.held = { search: d.held, text: this.input.value(), at: this.url };
      return;
    }
    this.held = null;
    const url = d.open ?? d.search;
    if (url) run("browser.navigate", { browser: this.browser, url });
    this.leave();
  }

  // The Search button: the person chose to send the held text to the search engine.
  searchHeld() {
    const url = this.held?.search;
    this.held = null;
    if (url) run("browser.navigate", { browser: this.browser, url });
    this.leave();
  }

  // The keyboard goes back to the page; the field shows the page's address again.
  leave() {
    this.shown = null;
    // Still in the box until it closes (blur), so another Enter there still only leaves.
    if (!this.editing) this.whole = null;
    run("pane.focus", { pane: this.pane });
  }

  // A click on the painted address (or cmd-l / palette focus-address): draw the field, then focus
  // it once it is in the tree. When clicking an unfocused pane's address, select the pane first and
  // wait briefly so pane.focus finishes before the input takes the keyboard (herdr-app#244).
  open(cx, selectPane = false) {
    // Already being typed in, or holding a query: that text stays.
    if (!this.editing && !this.held && this.url) {
      this.whole = browserAddress(this.browser);
      if (this.whole) this.input.set_value(this.whole);
    }
    this.opening = true;
    if (selectPane && this.pane) run("pane.focus", { pane: this.pane });
    cx.notify();
    cx.timer.after(selectPane ? 30 : 0, () => { if (this.opening) this.input.focus(); });
  }

  key(e, cx) {
    if (e.key !== "escape" || !this.editing) return;
    cx.stop_propagation();
    this.held = null;
    this.input.set_value(this.whole ?? this.url);
    this.leave();
  }

  // The field follows the page while nobody edits it (set after render: state can't change during it).
  // A held query keeps the field until the page moves off the address it was held on.
  follow(url, cx) {
    if (this.held && !stillHeld(this.held, url)) { this.held = null; if (!this.editing) this.whole = null; }
    if (this.held || this.editing || this.whole || this.shown === url) return;
    this.shown = url;
    cx.timer.after(0, () => { if (!this.editing && !this.whole && this.shown === url) this.input.set_value(url); });
  }

  button(t, id, icon, command, on, args = {}) {
    const b = div().id(id).p(3).rounded(4).flex_none();
    if (!on) return b.text_color(t.dim).opacity(0.4).child(svg(`mods/pane/${icon}.svg`).size(14));
    return b
      .text_color(t.dim)
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .on_click((_e, cx) => {
        cx.stop_propagation();
        run(command, { browser: this.browser, ...args });
      })
      .child(svg(`mods/pane/${icon}.svg`).size(14));
  }

  // Opens the markdown menu (browser-markdown) for this page: copy, Doc pane or clips folder.
  markdownButton(t, pane, on) {
    const b = div().id(`pb-md-${pane}`).p(3).rounded(4).flex_none();
    if (!on) return b.text_color(t.dim).opacity(0.4).child(svg("mods/pane/markdown.svg").size(14));
    return b
      .text_color(t.dim)
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .tooltip("Markdown (⌘⇧M copies)")
      .on_click((_e, cx) => {
        cx.stop_propagation();
        openOverlay({ mod: "browser-markdown", kind: "popup", width: 280, height: 258, props: { browser: this.browser } });
      })
      .child(svg("mods/pane/markdown.svg").size(14));
  }

  // FORK(browser-profiles): which account the page is in, and the menu that changes it: the
  // profile's letter, or a person icon while Personal is the only one. Its name is on hover.
  profileButton(t, pane, b) {
    const { on, list } = profilesOf(shared("browser.profiles"));
    if (!b || b.profile !== "person" || !on) return null;
    const open = (_e, cx) => {
      cx.stop_propagation();
      openOverlay({ mod: "browser-profiles", kind: "popup", width: 276, props: { browser: this.browser } });
    };
    const id = b.profile_id;
    const name = id ? list.find((p) => p.id === id)?.name ?? "Removed profile" : "Personal";
    const lone = !id && !list.length;
    return div().id(`pb-prof-${pane}`).p(lone ? 3 : 2).rounded(4).flex_none().text_color(t.dim).tooltip(lone ? "Profiles" : `Profile: ${name}`)
      .hover((s) => s.bg(t.hover).text_color(t.foreground)).on_click(open)
      .child(lone ? svg("mods/pane/profile.svg").size(14) : badge(t, name, !id));
  }

  // FORK(browser-tabs): another page in this pane. A test browser holds one.
  newPage(t, pane, b) {
    return b?.profile === "agent" ? null : this.button(t, `pb-new-${pane}`, "zoom-in", "browser.page_new", true).tooltip("New page");
  }

  // The puzzle piece: opens the web extensions' own window (1Password's, say). The extension
  // answers for the pane with the keyboard, so that is this one first.
  extensions(t, p) {
    return div().id(`pb-exts-${p.pane}`).p(3).rounded(4).flex_none().text_color(t.dim).tooltip("Extensions")
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .on_click((_e, cx) => {
        cx.stop_propagation();
        if (!p.focused) run("pane.focus", { pane: p.pane });
        run("browser.extension_action", { browser: this.browser });
      })
      .child(svg("mods/pane/puzzle.svg").size(14));
  }

  // What a held query shows: "Not searched" ("Held" in a narrow bar) and a Search
  // button, the only way the held text goes to the search engine (no key does).
  // The button keeps the press from the header, as the field does, so the field
  // isn't blurred first.
  heldNote(t, pane) {
    return h_flex()
      .id(`pb-held-${pane}`)
      .flex_none()
      .gap(4)
      .items_center()
      .child(div().text_size(11).text_color(t.dim).child(this.narrow ? "Held" : "Not searched"))
      .child(div()
        .id(`pb-held-search-${pane}`)
        .px(6)
        .rounded(4)
        .text_size(11)
        .text_color(t.foreground)
        .border_1()
        .border_color(t.border)
        .hover((s) => s.bg(t.hover))
        .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
        .on_click((_e, cx) => {
          cx.stop_propagation();
          this.searchHeld();
          cx.notify();
        })
        .child("Search"));
  }

  // The magnifier: zoom and page size in one menu. It says what isn't at its default.
  zoomButton(t, pane, zoom, viewport) {
    const says = [zoom !== 100 && `${zoom}%`, !this.narrow && viewportLabel(viewport)].filter(Boolean).join(" · ");
    return h_flex()
      .id(`pb-zoom-${pane}`)
      .flex_none()
      .gap(4)
      .items_center()
      .p(3)
      .rounded(4)
      .text_color(says || viewport ? t.foreground : t.dim)
      .tooltip("Zoom and page size")
      .hover((s) => s.bg(t.hover).text_color(t.foreground))
      .on_click((_e, cx) => {
        cx.stop_propagation();
        openOverlay({ mod: "browser-zoom", kind: "popup", width: 272, props: { browser: this.browser } });
      })
      .child(svg("mods/pane/magnifier.svg").size(14))
      .when(Boolean(says), (el) => el.child(div().text_size(11).child(says)));
  }

  // FORK(browser-tabs): another page of the pane came on screen. What was typed for the last one
  // goes. A blank one takes the keyboard to the address, as a new page is for typing one.
  turned(cx) {
    this.opening = false;
    this.held = this.shown = this.whole = null;
    if (this.url || !this.focused) {
      this.editing = false;
    } else if (this.editing) {
      cx.timer.after(0, () => this.input.set_value("")); // it has the keyboard already
    } else {
      this.opening = true;
      cx.timer.after(30, (cx) => {
        if (!this.opening) return;
        if (this.focused) return this.input.focus();
        this.opening = false;
        cx.notify();
      });
    }
  }

  // `rows`: the bar is the header's second row; the tabs and + are in the first (fork.js).
  // `beside`: the px that buttons next to the bar will take once the pointer is over it. They count
  // against its width before that, or the bar would drop a button as the pointer reaches for it.
  render(t, p, cx, rows = false, beside = 0) {
    const b = browsers().find((x) => x.browser === p.browser);
    const turned = this.browser && this.browser !== p.browser;
    this.browser = p.browser;
    this.pane = p.pane;
    this.focused = Boolean(p.focused);
    this.url = b?.url ?? p.url ?? "";
    // A person's empty page has no address to show: the field asks for one.
    if (this.url === "about:blank" && b?.profile !== "agent") this.url = "";
    if (turned) this.turned(cx);
    this.follow(this.url, cx);
    const pane = p.pane;
    const zoom = b?.zoom ?? 100;
    const viewport = b?.viewport ?? null;
    // The field shows while it is edited or holds a query, or when there is no address to paint.
    const profile = this.profileButton(t, pane, b);
    const field = this.editing || this.opening || Boolean(this.held) || !b || !this.url;
    return h_flex()
      .id(`pb-${pane}`)
      .flex_1()
      .min_w(0)
      .gap(2)
      .items_center()
      .on_size_change(({ width }, cx) => {
        const narrow = !reaches(width / (settings().zoom || 1) - beside, NARROW, this.measured ? !this.narrow : null);
        this.measured = true;
        if (narrow !== this.narrow) { this.narrow = narrow; cx.notify(); }
      })
      .child(this.button(t, `pb-back-${pane}`, "back", "browser.back", b?.can_go_back))
      .child(this.button(t, `pb-fwd-${pane}`, "forward", "browser.forward", b?.can_go_forward))
      .child(this.button(t, `pb-reload-${pane}`, "reload", "browser.reload", Boolean(b)))
      .when(Boolean(profile), (el) => el.child(profile))
      .when(field, (el) => el.child(div()
        .id(`pb-url-${pane}`)
        .flex_1()
        // A floor for the address: in a very narrow pane what's right of it clips first.
        .min_w(ADDRESS_MIN)
        .h(rows ? 26 : 22)
        .mx(4)
        .px(8)
        .flex()
        .items_center()
        .rounded(6)
        .bg(rows ? t.chrome ?? t.raised : t.raised)
        .border_1()
        .border_color(this.editing ? t.accent : t.border)
        .cursor_text()
        // The header's click focuses the pane, which would take the keyboard from the field.
        .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
        .on_key_down((e, cx) => this.key(e, cx))
        .child(Input.new(this.input).w_full().h_full().text_size(12).text_color(t.foreground))))
      // The window paints the page's whole address here (nativeView "address"). While the field
      // shows, the slot stays at zero width: an empty report tells the window to paint nothing
      // (a missing one would leave it painting the last spot over the field).
      .child(div().id(`pb-addr-${pane}`).h(rows ? 26 : 22).relative()
        .when(field, (el) => el.w(0).min_w(0).flex_none())
        // In the field's place: its floor, and a click that opens the field.
        .when(!field, (el) => el.flex_1().min_w(ADDRESS_MIN).mx(4).cursor_text()
          .when(rows, (s) => s.rounded(6).bg(t.chrome ?? t.raised))
          .on_mouse_down("left", (_e, cx) => { cx.stop_propagation(); this.open(cx, !p.focused); }))
        .child(nativeView("address", p.browser).absolute().inset_0().when(rows && !field, (el) => el.left(8).right(8))))
      .when(Boolean(this.held), (el) => el.child(this.heldNote(t, pane)))
      // On the astrolabe layout nothing turns (CAM-2542): loading is a still dot there.
      .when(Boolean(b?.loading), (el) => el.child(layout()?.terminal_menu === "astrolabe-menu"
        ? div().id(`pb-loading-${pane}`).size(7).flex_none().rounded(4).bg(t.dim).tooltip("Loading")
        : svg("mods/workspace-chrome/spinner.svg").size(12).flex_none().text_color(t.dim).spin(900)))
      .when(Boolean(b), (el) => el.child(this.zoomButton(t, pane, zoom, viewport)))
      // Pages Herdr's browser can't sign into (passkeys) open in the default browser.
      .when(Boolean(b) && !this.narrow, (el) => el.child(this.button(t, `pb-ext-${pane}`, "external", "browser.open_external", /^https?:\/\//i.test(b.url)).tooltip("Open in your default browser")))
      .when(!rows && b?.profile !== "agent", (el) => el.child(this.newPage(t, pane, b)))
      .when(Boolean(rows && p.extensions) && b?.profile === "person", (el) => el.child(this.extensions(t, p)))
      // The page as markdown (CAM-2836): the menu picks the part and where it goes.
      .child(this.markdownButton(t, pane, Boolean(b)))
      .child(this.button(t, `pb-dev-${pane}`, "devtools", "browser.devtools", Boolean(b)));
  }
}
