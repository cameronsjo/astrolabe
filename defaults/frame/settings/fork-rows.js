// FORK(custom-look): settings pages written as data (fork-pages.js). A row names where its value
// lives in settings.json, its default and its control; this draws it, saves it, and puts it back.
// A value equal to its default is left out of the file, so the file says only what a person changed.
import { div, svg } from "gpui-kit";
import { v_flex, h_flex, Popup } from "gpui-base";
import { layout, layoutOptions, shared } from "herdr";

const near = (a, b) => (typeof a === "number" && typeof b === "number" ? Math.abs(a - b) < 1e-4 : a === b);
const isMap = (v) => Boolean(v) && typeof v === "object" && !Array.isArray(v);

/** The value at `path` in the settings, or undefined. */
export function at(person, path) {
  return path.reduce((v, key) => (isMap(v) && Object.hasOwn(v, key) ? v[key] : undefined), person);
}

/** Sets the value at `path`; undefined takes it out, with any map that leaves empty. */
export function put(person, path, value) {
  const [key, ...rest] = path;
  if (!rest.length) {
    if (value === undefined) delete person[key];
    else person[key] = value;
    return;
  }
  const had = Object.hasOwn(person, key) ? person[key] : undefined;
  // Never written over: whatever is there instead of a map is a mistake for the person to see.
  if (had !== undefined && had !== null && !isMap(had)) throw new Error(`${key} must be an object`);
  if (value === undefined && !had) return;
  const map = { ...(had ?? {}) };
  put(map, rest, value);
  if (Object.keys(map).length) person[key] = map;
  else delete person[key];
}

/** The rows of the shown layout's own options, by key: those it has, in the order asked. */
export function optionRows(keys, words = {}) {
  const options = layout()?.options ?? {};
  return keys.filter((key) => Object.hasOwn(options, key)).map((key) => {
    const { kind, label, description, default: def, choices } = options[key];
    return {
      title: label, about: description, path: ["layouts", shared("layout") ?? "main", key], def,
      now: () => layoutOptions()?.[key],
      ...(kind === "switch" ? { kind: "switch" } : { kind: "choice", choices: choices.map((c) => [c.value, c.label]) }),
      ...words[key],
    };
  });
}

const keyOf = (row) => row.path.join(".");
// What the row shows: the file's value, else what the app says is in use, else the default.
const valueOf = (view, row) => at(view.person, row.path) ?? row.now?.() ?? row.def;
// A row over several settings (`parts`) is changed when one of them is.
const changed = (view, row) => {
  if (row.parts) return row.parts.some((part) => changed(view, part));
  const value = row.path && at(view.person, row.path);
  return value !== undefined && value !== null && !near(value, row.def);
};

/** Settings' colors. A theme that names a color for "needs you" keeps its accent for that, so here
 *  what is on or picked takes the text's own color. */
export const colorsFor = (t) => (t.needs ? { ...t, accent: t.foreground, accent_foreground: t.canvas } : t);

export const forkRows = {
  setRow(row, value, cx) {
    this.change((p) => put(p, row.path, value === null || near(value, row.def) ? undefined : value), cx, keyOf(row));
  },

  // One step from the value in the file as the save finds it, so quick clicks add up.
  stepRow(row, by, cx) {
    const { min, max, path, def } = row;
    this.change((p) => {
      const from = at(p, path);
      const next = Math.round(Math.max(min, Math.min(max, (typeof from === "number" ? from : def) + by)) * 100) / 100;
      put(p, path, near(next, def) ? undefined : next);
    }, cx, keyOf(row));
  },

  isChanged(rows) { return rows.some((row) => changed(this, row)); },

  resetLink(t, id, label, onClick, title) {
    return div().id(id).flex_none().px(6).h(24).flex().items_center().rounded(6).cursor_pointer()
      .text_size(12).text_color(t.muted).role("button").accessibility_label(title)
      .hover((s) => s.bg(t.controlHover).text_color(t.foreground))
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
      .on_click(onClick).child(label);
  },

  // A button that opens a short list under it.
  menu(t, id, label, items) {
    const open = this.picking === id;
    const close = (cx) => { this.picking = null; this.handle.focus(); cx.notify(); };
    const trigger = h_flex().id(`st-m-${id}`).h(28).px(10).gap(8).items_center().rounded(7).border_1()
      .border_color(t.border).bg(open ? t.controlHover : t.control).cursor_pointer().hover((s) => s.bg(t.controlHover))
      .on_click((_e, cx) => { this.picking = open ? null : id; this.handle.focus(); cx.notify(); })
      .child(div().text_size(12.5).text_color(t.foreground).whitespace_nowrap().child(label))
      .child(svg("mods/workspace-chrome/chevron-down.svg").size(12).text_color(t.dim));
    const list = () => v_flex().id(`st-ml-${id}`).min_w(220).p(4).gap(1).rounded(8).border_1().border_color(t.border).bg(t.card)
      .on_mouse_down_out((_e, cx) => close(cx))
      .children(items.map(({ label, on, choose, stay }, i) => h_flex().id(`st-mi-${id}-${i}`).h(28).px(8).gap(8).items_center().rounded(6)
        .cursor_pointer().role("button").hover((s) => s.bg(t.rowHover))
        .on_click((_e, cx) => { choose(cx); if (!stay) close(cx); })
        .child(div().flex_1().min_w(0).truncate().text_size(12.5).text_color(t.foreground).child(label))
        .child(div().size(13).flex_none().when(on, (el) => el.child(svg("mods/workspace-chrome/check.svg").size(13).text_color(t.foreground))))));
    return Popup.new(`st-mp-${id}`, trigger).when(open, (el) => el.content(list()));
  },

  rowControl(t, row, value) {
    const id = `st-c-${keyOf(row).replaceAll(".", "-")}`;
    const set = (v, cx) => this.setRow(row, v, cx);
    if (row.kind === "switch") return this.toggle(t, id, Boolean(value), (_e, cx) => set(!value, cx));
    // The app keeps some numbers as 32-bit floats and writes 1.6 back as 1.600000023841858.
    const picked = row.choices?.find(([v]) => near(v, value));
    if (row.kind === "choice") return this.segmented(t, id, row.choices, picked?.[0], set);
    if (row.kind === "menu") return this.menu(t, keyOf(row), picked?.[1] ?? String(value),
      row.choices.map(([v, label]) => ({ label, on: v === picked?.[0], choose: (cx) => set(v, cx) })));
    if (row.kind === "font") return this.fontButton(t, keyOf(row), value, row.def);
    if (row.kind === "step") {
      const shown = `${Math.round(value * (row.percent ? 100 : 1) * 100) / 100}${row.unit ?? (row.percent ? "%" : "")}`;
      return this.stepper(t, id, shown, (_e, cx) => this.stepRow(row, -row.by, cx), (_e, cx) => this.stepRow(row, row.by, cx));
    }
    return row.control(t, this, id);
  },

  forkRow(t, row) {
    if (!row.path) return this.row(t, row.title, row.about, this.withReset(t, row, row.key, row.control(t, this)), row.key);
    const key = keyOf(row), value = valueOf(this, row);
    // `now` is what's in use: a layout can set its own, which wins over the file.
    const used = row.now?.();
    const about = used !== undefined && !near(used, value) ? "This layout overrides your saved value."
      : typeof row.about === "function" ? row.about(value) : row.about;
    return this.row(t, row.title, about, this.withReset(t, row, key, this.rowControl(t, row, value)), key);
  },

  withReset(t, row, key, control) {
    return h_flex().max_w_full().gap(8).items_center().justify_end().flex_wrap()
      .when(changed(this, row), (el) => el.child(this.resetLink(t, `st-reset-${key}`, "Reset",
        (_e, cx) => this.resetRows([row], cx, key), `Reset ${row.title}`)))
      .child(control);
  },

  // In one save.
  resetRows(rows, cx, key) {
    this.change((p) => {
      for (const { path } of rows.flatMap((row) => row.parts ?? [row])) put(p, path, undefined);
    }, cx, key);
  },

  // A page's groups: `[{ title, rows, caption }]`, leaving out a group with nothing to show.
  forkGroups(t, groups) {
    return v_flex().w_full().gap(26).children(groups.filter((g) => g.rows.length)
      .map((g) => this.group(t, g.title, g.rows.map((row) => this.forkRow(t, row)), g.caption)));
  },

  // In the header, once something on the page is changed.
  resetPage(t, groups) {
    const rows = groups.flatMap((g) => g.rows).filter((row) => (row.path || row.parts) && changed(this, row));
    if (!rows.length) return null;
    return this.resetLink(t, "st-reset-page", "Reset this page", (_e, cx) => this.resetRows(rows, cx), "Reset this page");
  },
};
