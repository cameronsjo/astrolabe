// Fork-only (cameronsjo/herdr-app): the settings font picker's rows and keys.
//
// Upstream lists the first 200 fonts and drops the rest, so on a Mac with
// more families than that, fonts late in the alphabet never show until you
// search for them. Each row is drawn in its own font, which is why upstream
// capped it: a plain scroll area shapes every row at once. A virtual list
// draws only the rows on screen, so every installed font can be listed.
//
// The terminal picker lists only monospace fonts: a terminal cell is as wide
// as the font's widest letter, so a proportional font spreads its letters
// apart. `monoFonts()` (src/fork/mono_fonts.rs) says which ones those are.
//
// Up and Down move through the list and apply each font as it is reached, so
// the terminal shows it at once. Enter keeps it; Escape puts back the font the
// picker opened with.
import { div } from "gpui-kit";
import { Scrollbar, v_virtual_list, VirtualListScrollHandle } from "gpui-base";
import { fonts, monoFonts } from "herdr";
import { at, put } from "./fork-rows.js"; // FORK(custom-look)

// The "Default" row's key: no font family is named with a NUL.
const DEFAULT_KEY = "\u0000default";
const ROW_H = 28;

// `which` names the setting: a field, or a path to one ("look.title_font").
const pathOf = (which) => which.split(".");

const keyOf = (name) => (name === null ? DEFAULT_KEY : name);

// The families a picker offers: monospace ones for the terminal once checked,
// every family before that and for the interface font.
export function pickerFonts(view, which) {
  return which === "font" && view.monoFonts ? view.monoFonts : fonts();
}

// Called as a picker opens: start at the font in use, remember it for Escape,
// and ask which fonts are monospace (kept by the app after the first time).
export function fontPickerOpened(view, which, cx) {
  const current = at(view.person, pathOf(which)) ?? null;
  view.fontWas = { which, name: current, moved: false };
  view.fontAt = keyOf(current);
  // Made here, not in render: a scroll handle can't be created while drawing.
  view.fontScroll?.release();
  view.fontScroll = VirtualListScrollHandle.new();
  reveal(view, which);
  // The search field takes Enter as its submit; the list's key handler may never see it.
  if (!view.fontSubmitHooked) {
    view.fontSubmitHooked = true;
    view.fontInput.on("submit", (_e, cx) => {
      if (view.picking) keep(view, view.picking, shownRows(view, view.picking), cx);
    });
  }
  if (which !== "font") return;
  cx.spawn(async (cx) => {
    try {
      view.monoFonts = await monoFonts();
    } catch {
      // Unchecked: every family stays listed.
      view.monoFonts = null;
    }
    // The list changed under the highlight: bring it back into view.
    if (view.picking === which) reveal(view, which);
    cx.notify();
  });
}

export function saveFont(view, which, name, cx) {
  view.change((p) => put(p, pathOf(which), name ?? undefined), cx, which);
}

// Scrolls the open list to the highlighted row.
function reveal(view, which) {
  const at = shownRows(view, which).findIndex((name) => keyOf(name) === view.fontAt);
  if (at > 0) view.fontScroll?.scroll_to_item(at, "center");
}

// What the open list shows, as `pages/look.js` builds it.
function shownRows(view, which) {
  const q = (view.filter ?? "").toLowerCase();
  const matches = pickerFonts(view, which).filter((f) => f.toLowerCase().includes(q));
  return q ? matches : [null, ...matches];
}

// Enter: keep the font reached; after a search with no row reached, the first match.
function keep(view, which, rows, cx) {
  // Enter reaches both the search field's submit and the list's key handler.
  if (!view.picking) return;
  const at = rows.findIndex((name) => keyOf(name) === view.fontAt);
  if (at < 0 && view.filter && rows.length) saveFont(view, which, rows[0], cx);
  close(view, cx);
}

function close(view, cx) {
  view.picking = null;
  view.fontWas = null;
  view.handle.focus();
  cx.notify();
}

// Keys while a picker is open. `rows` is what the list shows, `null` for "Default".
export function fontKeys(view, which, rows, e, cx) {
  if (!view.picking) return;
  const at = rows.findIndex((name) => keyOf(name) === view.fontAt);
  if (e.key === "down" || e.key === "up") {
    if (!rows.length) return;
    const next = at < 0 ? 0 : Math.max(0, Math.min(rows.length - 1, at + (e.key === "down" ? 1 : -1)));
    cx.stop_propagation();
    if (next === at) return;
    view.fontAt = keyOf(rows[next]);
    if (view.fontWas) view.fontWas.moved = true;
    view.fontScroll?.scroll_to_item(next, "center");
    saveFont(view, which, rows[next], cx);
    cx.notify();
  } else if (e.key === "enter") {
    cx.stop_propagation();
    keep(view, which, rows, cx);
  } else if (e.key === "escape") {
    cx.stop_propagation();
    // Saves run in order, so this lands after any the arrows queued (`person` lags behind them).
    const was = view.fontWas;
    if (was?.which === which && was.moved) saveFont(view, which, was.name, cx);
    close(view, cx);
  }
}

// `rows` holds family names, with `null` standing for the "Default" row.
export function fontRows(t, which, def, rows, choose, view) {
  const id = `st-fl-${which}`;
  const row = (name) =>
    div()
      .h(ROW_H)
      .flex()
      .items_center()
      .px(10)
      .rounded(6)
      .cursor_pointer()
      .when(keyOf(name) === view.fontAt, (el) => el.bg(t.rowHover))
      .hover((s) => s.bg(t.rowHover))
      .child(div().font_family(name ?? def).text_size(13.5).text_color(t.foreground).truncate().child(name ?? `Default (${def})`));
  let list = v_virtual_list(id, rows.length, ROW_H, (i) => keyOf(rows[i]), (range) => {
    const out = [];
    for (let i = range.start; i < range.end; i++) out.push(row(rows[i]));
    return out;
  })
    .h_full()
    .on_item_click((k, cx) => choose(k === DEFAULT_KEY ? null : k, cx));
  if (view.fontScroll) list = list.track_scroll(view.fontScroll);
  return div()
    .h(200)
    .p(4)
    .relative()
    .child(list)
    .child(Scrollbar.vertical(id).absolute().inset_0());
}
