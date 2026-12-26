// FORK(browser-tabs): the pages of a browser pane as a row of tabs, under the address and above
// the page. It has the shapes of the Doc pane's tabs. A pane with one page draws none.

import { div } from "gpui-kit";
import { h_flex, v_flex, Popover, ScrollHandle } from "gpui-base";
import { run, shared } from "herdr";
import { badge, profilesOf } from "./badge.js";
import { TEXT, RADIUS, lift, liftText, reaches, sink } from "./tokens.js";

/** Below this width (px) the row is one menu and the shown page's name. */
export const NARROW = 340;

/** FORK(browser-profiles): the name of the profile a page is in; null in Personal. */
export function profileName(page) {
  if (!page.profile_id) return null;
  return profilesOf(shared("browser.profiles")).list.find((p) => p.id === page.profile_id)?.name ?? "Removed profile";
}

/** What a tab says on hover: its name, where it is, its profile, and why it stands out. */
export function tip(page) {
  const profile = profileName(page);
  const where = page.title === page.url ? null : page.url;
  const state = page.failed ? page.failed : page.asleep ? "Loads when you open it" : page.loading ? "Loading" : null;
  return [page.title, where, profile && `Profile: ${profile}`, state].filter(Boolean).join("\n");
}

/** What a tab is called. */
export function label(page) {
  if (page.url === "about:blank" && (!page.title || page.title === "about:blank")) return "New page";
  return page.title.replace(/^https?:\/\//, "");
}

/** The rows of a tab's right-click menu for `page` among `pages`: [id, words, commands]. */
export function menuRows(page, pages) {
  const at = { browser: page.browser };
  return [
    page.asleep ? ["open", "Open", [["browser.page_show", at]]] : ["reload", "Reload", [["browser.reload", at]]],
    ["tab", "Move to its own Astrolabe tab", [["browser.page_to_tab", at]]],
    // This one shows first, so closing the shown one never wakes a page about to close.
    ["others", "Close the others", [["browser.page_show", at], ...pages.filter((o) => o !== page).map((o) => ["browser.page_close", { browser: o.browser }])]],
    ["close", "Close", [["browser.page_close", at]]],
  ];
}

export default class Strip {
  constructor() {
    this.scroll = ScrollHandle.new();
    this.inView = null; // the shown tab, its place and the count when it was last scrolled to
    this.menu = null; // the page whose menu is open
    this.list = false; // the narrow row's menu is open
    this.narrow = null; // not measured yet: drawn as if there were room
  }

  sized(width, cx) {
    this.narrow = !reaches(width, NARROW, this.narrow === null ? null : !this.narrow);
    this.inView = null;
    cx.notify();
  }

  // Keeps the shown tab in sight when it, its place or the row's width changed; the person's own
  // scroll stays put otherwise.
  reveal(pages) {
    const at = pages.findIndex((p) => p.shown);
    const now = `${pages[at]?.browser}:${at}:${pages.length}`;
    if (at < 0 || now === this.inView) return;
    this.inView = now;
    this.scroll.scroll_to_item(at);
  }

  // A still dot before the name: loading, or didn't load.
  dot(t, page) {
    if (!page.loading && !page.failed) return [];
    return [div().size(6).flex_none().mr(6).rounded(RADIUS.pill).bg(page.failed ? t.blocked : t.dim)];
  }

  // FORK(browser-profiles): the letter of the profile, on a page that isn't in Personal.
  letter(t, page) {
    const name = profileName(page);
    return name ? [badge(t, name, false).mr(6)] : [];
  }

  item(t, id, text, act, key) {
    return div().id(id).h(26).px(10).flex().items_center().rounded(RADIUS.control).cursor_pointer()
      .text_color(t.foreground).hover(lift(t)).active(sink).on_click((_e, cx) => { act(); cx.notify(); }).child(div().min_w(0).truncate().child(text))
      .when(!!key, (el) => el.child(div().flex_1()).child(div().flex_none().pl(12).text_color(t.dim).child(key)));
  }

  box(t, id, width) {
    return v_flex().id(id).w(width).mt(4).p(4).gap(1).text_size(TEXT.meta).bg(t.popover).border_1().border_color(t.border).rounded(RADIUS.card).shadow_md();
  }

  close(t, page) {
    return div().id(`page-close-${page.browser}`).flex_none().px(4).rounded(RADIUS.control).text_color(t.dim).cursor_pointer()
      .hover(liftText(t)).active(sink).on_click(() => run("browser.page_close", { browser: page.browser })).child("✕");
  }

  tab(t, page, pages) {
    const { browser, shown: on } = page;
    const name = div().id(`page-open-${browser}`).min_w(0).h(26).pl(10).pr(4).flex().items_center().tooltip(tip(page))
      .when(!on, (el) => el.cursor_pointer().on_click(() => run("browser.page_show", { browser })))
      .children([...this.letter(t, page), ...this.dot(t, page)])
      .child(div().min_w(0).truncate().when(page.asleep, (el) => el.italic().opacity(0.62)).child(label(page)));
    const menu = this.box(t, `page-menu-${browser}`, 220).children(menuRows(page, pages).map(([id, text, commands]) =>
      this.item(t, `page-menu-${browser}-${id}`, text, () => { this.menu = null; for (const [command, args] of commands) run(command, args); },
        id === "close" && on ? "⌘W" : null))); // the key closes the page on screen
    // The name and the close mark are siblings, so a click on the mark never also shows the page.
    return h_flex().id(`page-${browser}`).h(26).min_w(84).max_w(200).flex_shrink(1).pr(4).gap(2).items_center().rounded(RADIUS.control)
      .text_color(on ? t.foreground : t.dim).when(on, (el) => el.bg(t.selected)).when(!on, (el) => el.hover(lift(t)).active(sink))
      .child(div().id(`page-name-${browser}`).min_w(0).flex_1().child(Popover.new(`page-pop-${browser}`).anchor("top_left").mouse_button("right").open(this.menu === browser)
        .on_open_change((open, cx) => { if (open) this.menu = browser; else if (this.menu === browser) this.menu = null; cx.notify(); })
        .trigger(name).content(menu)))
      .child(this.close(t, page));
  }

  // Narrow: one button that lists the pages, and the shown one's name.
  switcher(t, pages) {
    const shown = pages.find((p) => p.shown) ?? pages[0];
    const row = (page) => h_flex().id(`page-${page.browser}`).h(26).pl(10).pr(4).gap(4).items_center().rounded(RADIUS.control)
      .text_color(page.shown ? t.foreground : t.muted).when(page.shown, (el) => el.bg(t.selected)).when(!page.shown, (el) => el.hover(lift(t)).active(sink))
      .children([...this.letter(t, page), ...this.dot(t, page)])
      .child(div().id(`page-open-${page.browser}`).flex_1().min_w(0).truncate().cursor_pointer().when(page.asleep, (el) => el.italic().opacity(0.62))
        .on_click((_e, cx) => { this.list = false; run("browser.page_show", { browser: page.browser }); cx.notify(); }).child(label(page)))
      .child(this.close(t, page));
    return [
      div().id("page-switch-slot").flex_none().child(Popover.new("page-switch-pop").anchor("top_left").open(this.list)
        .on_open_change((open, cx) => { this.list = open; cx.notify(); })
        .trigger(h_flex().id("page-switch").h(26).px(10).gap(6).items_center().rounded(RADIUS.control).cursor_pointer().bg(t.selected).text_color(t.foreground)
          .hover(lift(t)).active(sink).child(`${pages.length} pages`).child(div().text_color(t.dim).child("⌄")))
        // The rows scroll inside the box: a box that scrolls itself loses its bottom edge to its top margin.
        .content(this.box(t, "page-list", 260).p(0).child(v_flex().id("page-rows").max_h(320).p(4).gap(1).overflow_y_scrollbar().children(pages.map(row))))),
      ...this.letter(t, shown),
      ...this.dot(t, shown),
      div().min_w(0).truncate().text_color(t.foreground).child(label(shown)),
    ];
  }

  render(t, pages) {
    const row = h_flex().id("page-strip").h(36).w_full().flex_none().px(10).items_center().text_size(TEXT.meta).font_medium()
      .bg(t.background).border_b_1().border_color(t.border).on_size_change(({ width }, cx) => this.sized(width, cx));
    if (this.narrow) return row.gap(8).children(this.switcher(t, pages));
    this.reveal(pages);
    return row.child(h_flex().id("page-tabs").flex_shrink(1).min_w(0).gap(2).items_center().overflow_x_scroll().track_scroll(this.scroll)
      .on_size_change((_size, cx) => { this.inView = null; cx.notify(); })
      .children(pages.map((page) => this.tab(t, page, pages))));
  }
}
