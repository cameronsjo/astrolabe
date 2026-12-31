// FORK(browser): a browser block's page (cameronsjo/herdr-app#4). Herdr saves a
// browser pane as this mod's block, { "mod": "browser-prototype", "props":
// { "browser": "b1", "url": "…", "profile"?: "agent" } }, and the window runs
// it like any pane mod, with props { browser, profile? } (never the url). It draws what shows while the page isn't there (its
// title and address while it opens) and says where the page goes with
// nativeView. The page is a native view: Herdr shows it only while this block
// shows, menus and dialogs draw over it, and Herdr keeps the keyboard, agent
// access and the agent header (above this mod) to itself.
// The bar above the page is sheet-pane's (sheet-pane/browser.js, drawn through sheet-pane/fork.js).

import { View, div } from "gpui-kit";
import { nativeView } from "herdr-native";
import { browsers, layout, panes, props, run, theme } from "herdr";
import Strip from "astrolabe/strip.js";
import { quiet } from "astrolabe/tokens.js";

/** A saved address without its query, fragment or sign-in (codes and magic
 *  links stay in the layout): what a page that isn't open shows. */
function shownUrl(url) {
  if (typeof url !== "string") return "";
  const bare = url.split(/[?#]/)[0];
  const m = /^([a-z][a-z0-9+.-]*:\/\/)([^/]*)(.*)$/i.exec(bare);
  if (!m) return bare;
  // The sign-in ends at the authority's last @ (a password may hold one).
  const at = m[2].lastIndexOf("@");
  return m[1] + (at < 0 ? m[2] : m[2].slice(at + 1)) + m[3];
}

/** What the placeholder says for this block's browser (`info`, from
 *  browsers(), or undefined while it isn't open yet): { title, note }. */
function placeholder(info, savedUrl, floating) {
  if (floating) return { title: null, note: "A browser doesn't open in a floating block: put it in a pane or a layout block." };
  if (!info) {
    // panes() lists tab panes only: a layout block's page has no saved address here.
    const shown = shownUrl(savedUrl);
    return { title: null, note: shown ? `Opening ${shown}` : "Opening…" };
  }
  if (info.loading) return { title: null, note: `Opening ${info.url}` };
  return { title: info.title || null, note: info.url };
}

export default class BrowserPage extends View {
  init() {
    this.strip = new Strip();
  }

  // What shows instead of the page: why it didn't load, or an empty new page.
  // Neither has a page to draw, and an engine's own blank one is bare white.
  empty(t, pane, info) {
    if (info.failed) {
      return quiet(div, t, { id: "page-failed", title: info.failed, hint: info.url, error: true,
        action: { label: "Try again", onClick: () => run("browser.reload", { browser: info.browser }) } });
    }
    const [last] = pane?.closed_pages ?? [];
    return quiet(div, t, { id: "page-new", title: "Type an address or a search above",
      hint: last ? "Closed in this pane:" : "Links from this pane open here too",
      action: last ? { label: Array.from(last).length > 40 ? `${Array.from(last).slice(0, 39).join("")}…` : last, onClick: () => run("browser.page_reopen", { pane: pane.pane }) } : undefined });
  }

  render() {
    const t = theme();
    // The props name the browser only: the page's url isn't in them (it
    // follows every navigation). A page not open yet shows its pane's saved
    // address, which panes() gives as scheme and host.
    // A pane may hold several pages (cameronsjo/astrolabe: browser.page_new): the
    // props' id is the pane's lasting handle, and panes() says which page shows.
    const { browser: handle, float } = props() ?? {};
    const pane = panes().find((p) => p.handle === handle);
    const browser = pane?.browser ?? handle;
    const saved = pane?.url;
    const info = browsers().find((b) => b.browser === browser);
    const { title, note } = placeholder(info, saved, Boolean(float));
    // A float never holds the page (its report would move it). It is sized
    // to its content, where size_full() collapses to nothing
    // (cameronsjo/herdr-app#43), so its note gets a width of its own.
    if (float) return div().w(320).p(16).bg(t.surface).text_color(t.dim).child(note);
    const card = div()
      .size_full()
      .flex()
      .flex_col()
      .items_center()
      .justify_center()
      .gap(4)
      .p(16)
      .overflow_hidden()
      .bg(t.surface)
      .when(Boolean(title), (d) => d.child(div().text_color(t.foreground).child(title)))
      .child(div().text_color(t.dim).child(note));
    // Herdr hides the page's own view then; leaving out nativeView alone would not.
    // A link's page that is still loading has none yet either: the card says so.
    const page = info?.bare && info.loading && !info.failed ? card : info?.bare
      ? div().size_full().flex().flex_col().bg(t.surface).child(this.empty(t, pane, info))
      : div()
        .size_full()
        .relative()
        .child(card)
        .when(Boolean(browser), (d) => d.child(nativeView("browser", browser).absolute().inset_0()));
    const pages = pane?.pages ?? [];
    // On the astrolabe layout the pane's header has the tabs (sheet-pane/fork.js).
    if (pages.length < 2 || layout()?.terminal_menu === "astrolabe-menu") {
      this.strip.list = false;
      this.strip.menu = null;
      return page;
    }
    return div().size_full().flex().flex_col().child(this.strip.render(t, pages)).child(div().flex_1().min_h(0).w_full().child(page));
  }
}
