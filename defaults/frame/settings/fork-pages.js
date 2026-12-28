// FORK(custom-look): the settings pages the fork adds, as data for fork-rows.js. What a row's value
// does is explained in the guide (`defaults/AGENTS.md`, "The person").
import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { addFont, home, layout, pickFiles, pickFolder, playSound, run, settings, window } from "herdr";
import { colorRows } from "./fork-colors.js";
import { at, forkRows, optionRows } from "./fork-rows.js";

const mac = () => window()?.platform === "macos";
const used = (key) => () => settings()?.[key];

const fonts = () => [
  { title: "Titles", rows: [
    { title: "Title font", about: "Home, Usage and document titles.", path: ["look", "title_font"], def: "Marcellus", kind: "font" },
    { title: "Title size", path: ["look", "title_size"], def: 42, kind: "step", min: 28, max: 60, by: 2 },
  ] },
  { title: "Interface", rows: [
    { title: "Interface font", about: "Sidebar, tabs and panels.", path: ["ui_font"], def: "Geist", kind: "font", now: used("ui_font_family") },
    { title: "Text size", about: "Panels only. Zoom still changes everything.", path: ["look", "text_size"], def: 100, kind: "step", min: 85, max: 130, by: 5, unit: "%" },
    { title: "Chat text size", about: "A text style from the Doc pane's Aa menu brings its own size.",
      path: ["look", "chat_text_size"], def: 15, kind: "step", min: 12, max: 22, by: 1 },
  ] },
  { title: "Code and terminal", rows: [
    { title: "Font", path: ["font"], def: "JetBrains Mono", kind: "font", now: used("font_family") },
    { title: "Size", path: ["font_size"], def: 14, kind: "step", min: 8, max: 32, by: 1, now: used("font_size") },
    { title: "Weight", path: ["font_weight"], def: 500, kind: "step", min: 100, max: 900, by: 100, now: used("font_weight") },
    { title: "Bold weight", path: ["font_weight_bold"], def: 700, kind: "step", min: 100, max: 900, by: 100, now: used("font_weight_bold") },
    { title: "Line height", path: ["terminal_line_height"], def: 1, kind: "step", min: 0.8, max: 2, by: 0.1, percent: true, now: used("terminal_line_height") },
    { title: "Ligatures", about: "Draws => and != as one mark, in fonts that have them.", path: ["font_ligatures"], def: false, kind: "switch" },
  ] },
  { title: "Your fonts", rows: [
    { title: "Add a font file", key: "add-font", about: "Shows up in every list here right away.",
      control: (t, view) => view.button(t, "st-add-font", "Choose file…", (_e, cx) => view.pickFont(cx)) },
  ] },
];

const spacing = () => [
  { title: "Rows and panels", rows: [
    { title: "Row height", about: "Sidebar and lists.", path: ["look", "rows"], def: "normal", kind: "choice", choices: [["compact", "Compact"], ["normal", "Normal"], ["roomy", "Roomy"]] },
    { title: "Corners", about: "Panels, cards and buttons.", path: ["look", "corners"], def: "normal", kind: "choice", choices: [["square", "Square"], ["normal", "Normal"], ["round", "Round"]] },
    ...optionRows(["pane_gaps"]),
  ] },
  { title: "Terminal", rows: [
    { title: "Margin around text", path: ["look", "terminal_margin"], def: layout()?.terminal_padding?.[0] ?? 10, kind: "step", min: 0, max: 32, by: 2 },
  ] },
  { title: "Motion", rows: [
    { title: "Animations", about: "Reduced: things appear in place.", path: ["look", "motion"], def: "system", kind: "choice",
      choices: [["system", mac() ? "Follow macOS" : "Follow system"], ["full", "Full"], ["reduced", "Reduced"]] },
  ] },
];

const terminal = () => [
  { title: "Reading", rows: [
    { title: "Minimum contrast", about: "Lifts text that is too faint to read.", path: ["minimum_contrast"], def: 1, kind: "choice", choices: [[1, "Off"], [1.6, "Some"], [3, "High"]] },
    { title: "Scrollbar", path: ["pane_scrollbars"], def: true, kind: "switch" },
    { title: "Column width", path: ["terminal_cell_width"], def: 1, kind: "step", min: 0.8, max: 2, by: 0.05, percent: true, now: used("terminal_cell_width") },
    { title: "Scroll speed", path: ["terminal_scroll_speed"], def: 1, kind: "step", min: 0.1, max: 5, by: 0.1, percent: true, now: used("terminal_scroll_speed") },
    { title: "Right-to-left text", about: "Reorders Arabic and Hebrew. Leave it off for programs that do it themselves.", path: ["terminal_rtl"], def: false, kind: "switch" },
  ] },
  { title: "Copying", rows: [
    { title: "Copy when I select", path: ["copy_on_select"], def: true, kind: "switch" },
    { title: "Programs may copy", about: "Lets a program in a terminal, even on another machine, set your clipboard.", path: ["clipboard_write"], def: true, kind: "switch" },
  ] },
  { title: "Option key", rows: mac() ? [
    { title: "Option acts as Alt", about: "Alt is for shortcuts in terminal programs. Off, Option types accents and special characters.",
      path: ["option_as_alt"], def: "auto", kind: "menu",
      choices: [["auto", "Automatic (on for US keyboards)"], ["on", "Both keys"], ["left", "Left key only"], ["right", "Right key only"], ["off", "Off"]] },
  ] : [] },
];

const CHIPS = ["web", "doc", "diff", "files", "queue", "timeline", "studio", "folio", "cost"].map((name) => `chip_${name}`);

const tabs = () => [
  { title: "Tab row", rows: optionRows(CHIPS).length ? [
    { title: "Pane chips", about: "The buttons at the right of the tab row that open a pane.", key: "chips", parts: optionRows(CHIPS), control: chipsMenu },
  ] : [] },
  { title: "Sidebar", rows: optionRows(["space_marks", "update_line"], { update_line: { title: "Update note" } }) },
  { title: "Closing", rows: [
    { title: "Undo a closed tab for", about: "Its programs keep running until then.", path: ["hold_close_s"], def: 600, kind: "choice",
      choices: [[0, "Off"], [300, "5 min"], [600, "10 min"], [1800, "30 min"]] },
    ...optionRows(["parked_auto_end", "parked_agent_end"]),
  ] },
];

const sound = (title, which) => ({ title, about: (file) => (typeof file === "string" && file.split(/[\\/]/).pop()) || "Default sound", path: ["sounds", which], kind: "own",
  control: (t, view, id) => h_flex().gap(8)
    .child(view.button(t, `${id}-play`, "Play", () => playSound(which)))
    .child(view.button(t, `${id}-choose`, "Choose…", (_e, cx) => view.pickInto(["sounds", which], async () => {
      const [file] = (await pickFiles({ prompt: "Use" })) ?? [];
      if (file && !(mac() || window()?.platform === "windows" ? SOUND : LINUX_SOUND).test(file)) throw new Error("That is not a sound file. MP3 works everywhere.");
      return file;
    }, cx))) });
const SOUND = /\.(mp3|m4a|aac|wav|aiff?|caf)$/i, LINUX_SOUND = /\.(mp3|m4a|aac|wav|aiff?|ogg|oga|opus|flac)$/i;

const alerts = () => [
  { title: "Sounds", rows: [
    { title: "Play sounds", about: "When an agent needs you, and when one finishes while you're not looking.", path: ["sounds", "enabled"], def: true, kind: "switch" },
    sound("An agent needs you", "blocked"),
    sound("An agent finished", "done"),
  ] },
  { title: "Notices", rows: [
    { title: "Show notices", about: "In the app, or in the system's notifications.", path: ["notifications"], def: "in_app", kind: "choice", choices: [["in_app", "In-app"], ["system", "System"]] },
    ...optionRows(["toast_position", "toast_max", "toast_on_finish", "desktop_notices"], {
      toast_position: { title: "Position", about: undefined },
      toast_max: { about: "Older ones close. Agents still waiting are counted under the stack." },
      toast_on_finish: { title: "When an agent finishes", about: "A short card, for an agent you aren't looking at." },
      desktop_notices: { title: mac() ? "Also in macOS notifications" : "Also in the system's notifications", about: "For an agent that needs you." },
    }),
    { title: "Send a test notification", key: "test-notification", about: mac() ? "macOS may ask for permission the first time." : "See how a notification shows outside the app.",
      control: (t, view) => view.button(t, "st-test-notification", "Send", () => run("app.test_notification")) },
  ] },
];

const CLIPS = "~/Documents/Clips";
const clips = (person) => { const path = at(person, ["browser", "clips_folder"]); return typeof path === "string" ? short(path) : CLIPS; };
const short = (path) => (path.startsWith(`${home()}/`) ? `~${path.slice(home().length)}` : path);

const browser = () => (mac() ? [
  { title: "Privacy", rows: [
    { title: "Keep me signed in", about: "Brings back sign-ins that would end with a restart.", path: ["browser", "keep_sign_ins"], def: true, kind: "switch" },
    { title: "Block trackers", about: "For browser panes opened from now on.", path: ["browser", "block_trackers"], def: true, kind: "switch" },
  ] },
  { title: "Agents", rows: [
    { title: "Agent access", about: "For browser panes an agent opens from now on. Open ones keep what they have.", path: ["browser", "agent_access"], def: "auto", kind: "choice", choices: [["auto", "Automatic"], ["click", "One click"], ["confirm", "Ask me"]] },
  ] },
  { title: "Saved pages", rows: [
    { title: "Folder", about: "Where pages saved as Markdown go.", path: ["browser", "clips_folder"], def: CLIPS, kind: "own",
      control: (t, view, id) => h_flex().min_w(0).gap(10).items_center()
        .child(div().min_w(0).max_w(220).truncate().text_size(12.5).text_color(t.muted).child(clips(view.person)))
        .child(view.button(t, `${id}-choose`, "Choose…", (_e, cx) => view.pickInto(["browser", "clips_folder"], () => pickFolder({ prompt: "Use" }), cx))) },
  ] },
] : []);

// One switch per chip, behind one button.
function chipsMenu(t, view) {
  const rows = optionRows(CHIPS);
  const on = (row) => (at(view.person, row.path) ?? row.now() ?? row.def) !== false;
  return view.menu(t, "chips", `${rows.filter(on).length} shown`, rows.map((row) => ({
    label: row.title.replace(/ chip$/, ""), on: on(row), stay: true, choose: (cx) => view.setRow(row, !on(row), cx),
  })));
}

/** The layout options these pages show, so Look lists only the rest. */
export const PLACED = new Set([...CHIPS, "pane_gaps", "toast_position", "toast_max", "toast_on_finish", "desktop_notices", "space_marks", "update_line", "parked_auto_end", "parked_agent_end"]);

export const PAGES = { fonts, spacing, terminal, tabs, alerts, browser };

export const forkPages = {
  ...forkRows,
  ...colorRows,

  fonts(t) { return this.forkGroups(t, fonts()); },
  spacing(t) { return this.forkGroups(t, spacing()); },
  terminal(t) { return this.forkGroups(t, terminal()); },
  alerts(t) { return this.forkGroups(t, alerts()); },
  /** The groups fork-links.js draws under its own, on the Browser page. */
  browserGroups(t) { return this.forkGroups(t, browser()); },
  tabs(t) { return this.forkGroups(t, tabs()); },

  // "Reset this page", for a page made of rows. Browser also has the person's lists of sites, so each
  // row there has its own Reset only.
  pageAction(t) {
    if (this.section === "look") return this.lookReset(t);
    return this.section !== "browser" && Object.hasOwn(PAGES, this.section) ? this.resetPage(t, PAGES[this.section]()) : null;
  },

  // Asks for a file or folder, and saves it at `path`; closing the picker changes nothing.
  pickInto(path, ask, cx) {
    const key = path.join(".");
    delete (this.settingsErrors ??= {})[key];
    cx.spawn(async (cx) => {
      try {
        const picked = await ask();
        if (picked) this.setRow({ path }, picked, cx);
      } catch (e) {
        this.settingsErrors[key] = String(e?.message ?? e);
      }
      cx.notify();
    });
  },

  pickFont(cx) {
    delete (this.settingsErrors ??= {})["add-font"];
    cx.spawn(async (cx) => {
      try {
        for (const path of (await pickFiles({ prompt: "Add", multiple: true })) ?? []) addFont(path);
        this.monoFonts = null;
      } catch (e) {
        this.settingsErrors["add-font"] = String(e?.message ?? e);
      }
      cx.notify();
    });
  },
};
