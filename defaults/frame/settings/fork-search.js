// FORK(custom-look): the search field over Settings' pages. A row of a page written as data
// (fork-pages.js) is found and changed right here; anything else is listed below with a button to its page.
import { svg } from "gpui-kit";
import { v_flex, h_flex, Input, InputState, ScrollHandle } from "gpui-base";
import { layout, shared, unavailableLayoutOptions, updates } from "herdr";
import { PAGES, PLACED } from "./fork-pages.js";
import { optionRows } from "./fork-rows.js";

const go = (page, rows, from = page) => rows.map(([title, about], i) => ({ title, about, key: `open-${from}-${i}`,
  control: (t, view) => view.button(t, `st-open-${from}-${i}`, "Open", (_e, cx) => view.selectSection(page, cx)) }));

// The layout's options that Look lists itself. One with a choice that needs a missing mod says so there.
const layoutRows = () => {
  const blocked = unavailableLayoutOptions() ?? {};
  const options = Object.entries(layout()?.options ?? {}).filter(([key, option]) => !PLACED.has(key) && (option.kind === "switch" || option.kind === "choice"));
  return [...optionRows(options.map(([key]) => key).filter((key) => !blocked[key])),
    ...go("look", options.filter(([key]) => blocked[key]).map(([, option]) => [option.label, option.description]), "option")];
};
const checksUpdates = () => { const u = updates(); return !u.off_because && u.checks !== false; };

// The settings on pages that draw themselves.
const OTHERS = {
  look: (view) => [
    { title: "Color mode", about: "Light, dark or as the system. Applies across layouts.", key: "appearance", control: (t) => view.appearancePicker(t) },
    ...view.backgroundData(),
    ...layoutRows(),
    ...go("look", [["Theme", "The light and the dark theme."], ["Colors", "Your own colors for panes, sidebar, text and projects."],
      ["Layout", "How the window is laid out."], ["Zoom", "Scales everything."]]),
  ],
  browser: () => go("browser", [...(shared("browser.profiles")?.on ? [["Profiles", "Separate sign-ins for the browser pane."]] : []),
    ["Open terminal links here", "Which links from a terminal open in Astrolabe."], ["Catch links programs open", "Programs that use $BROWSER, such as gh and Vite."],
    ["Other links", "Hosts on neither list."], ["Where they open", "The space's browser, right of the terminal or a new tab."], ["Test a link", "See where a link opens."]]),
  machines: () => go("machines", [["Your machines", "Computers and phones, and what each may do."]]),
  updates: () => (checksUpdates() ? go("updates", [["App updates", "Automatic, notify only or off."], ["Check for updates"]]) : []),
  privacy: () => go("privacy", [["Usage data", "What Astrolabe sends: nothing."]]),
};

/** What `query` finds: `[{ id, title, rows }]`, in the pages' own order. Every word must be in a row's
 *  title, note or choices, or in the name of its group or page. */
export function find(view, sections, query) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  return sections.map(({ id, title }) => {
    const groups = [...(Object.hasOwn(PAGES, id) ? PAGES[id]() : []), { rows: OTHERS[id]?.(view) ?? [] }];
    const rows = groups.flatMap((group) => group.rows.filter((row) => {
      const text = [title, group.title, row.title, typeof row.about === "string" ? row.about : "",
        ...(row.choices ?? []).map(([, label]) => label), ...(row.parts ?? []).map((part) => part.title)].join(" ").toLowerCase();
      return words.every((word) => text.includes(word));
    }).map((row) => (row.about || !group.title ? row : { ...row, about: group.title }))); // "Size" alone says too little
    return { id, title, rows };
  }).filter((page) => page.rows.length);
}

export const searchPage = {
  initSearch() {
    this.searchInput = InputState.new({ placeholder: "Search settings" });
    this.searchScroll = ScrollHandle.new();
    this.searchInput.on("change", (_e, cx) => {
      this.picking = null;
      this.draft = null;
      this.searchScroll.release();
      this.searchScroll = ScrollHandle.new(); // the next results start at the top
      cx.notify();
    });
  },

  query() { const typed = this.searchInput?.value(); return typeof typed === "string" ? typed.trim() : ""; },

  clearSearch() { if (this.query()) this.searchInput.set_value(""); },

  searchField(t) {
    return h_flex().id("st-search").h(30).flex_none().mb(6).px(9).gap(8).items_center().rounded(6).border_1().border_color(t.border).bg(t.canvas)
      .on_mouse_down("left", (_e, cx) => { this.searchInput.focus(); cx.stop_propagation(); })
      .child(svg("mods/workspace-chrome/search.svg").size(13).flex_none().text_color(t.dim))
      .child(Input.new(this.searchInput).flex_1().min_w(0).text_size(13).text_color(t.foreground).accessibility_label("Search settings"));
  },

  results(t, sections) {
    const pages = find(this, sections, this.query());
    if (!pages.length) return this.caption(t, "Nothing by that name.");
    return v_flex().w_full().gap(26)
      .children(pages.map((page) => this.group(t, page.title, page.rows.map((row) => this.forkRow(t, row)))));
  },
};
