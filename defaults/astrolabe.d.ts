// The `astrolabe` module: the parts Astrolabe's own panes are made of, for any mod:
//
//   import { action, commands, headRow, TEXT } from "astrolabe";
//
// How to put a pane together from them is in AGENTS.md ("The Astrolabe kit"). `astrolabe-starter` is a small
// working one: `astrolabe do mod.clone '{"name":"astrolabe-starter","as":"my-pane"}'`.
//
// `t` is always `theme()` from "herdr". `id` is the element's id. `cx` is the context the callback got.
// Sizes are the designed ones. The app scales text and corners, and swaps in the title font, by the person's settings as
// it draws, so pass `TEXT.body` on as it is and don't work out a width or height from it.
// The app sends Tab, ⌘., ⌘F, letters and the rows' keys to a mod that imports the part that reads them by
// name (`import { rows } from "astrolabe"`, not `import * as`), and draws no header over one that imports `headRow`.

import type { Element } from "gpui-kit";

type Theme = Record<string, string>;
type Cx = any;
type Styler = (s: Element) => Element;

// Sizes, spacing, corners and motion (tokens.js) ------------------------------------------------------

/** Text sizes, px. title: a pane's heading. body: rows and labels. meta: second lines, buttons, counts.
 *  mono: code and paths. display and wordmark: big numbers and brand art only. */
export const TEXT: Readonly<{ title: number; body: number; meta: number; mono: number; display: number; wordmark: number }>;
/** The steps padding, margins and gaps are on, px. Write the number itself: `.px(12)`. */
export const SPACE: readonly number[];
/** Corner radii, px. mark: a small colored square. control: a button or an input. card: a panel. pill: a dot or a chip. */
export const RADIUS: Readonly<{ mark: number; control: number; card: number; pill: number }>;
/** The height to draw a row at that was designed `height` px tall: Settings makes rows compact or roomy. `.h(tall(30))`. */
export function tall(height: number): number;
/** A radius for a shape drawn as a path. A box's `.rounded(RADIUS.card)` follows Settings by itself. */
export function corner(radius: number): number;
/** The widths where a pane stops being narrow, and where it is wide, px. */
export const WIDTH: Readonly<{ medium: number; wide: number }>;
/** Whether `width` reaches `cut`. `was`: the last answer (null at first), so a divider near the cut doesn't flicker. */
export function reaches(width: number | null, cut: number, was?: boolean | null): boolean;
/** `reaches` for several cuts by name. `was`: the last result. */
export function widthFits<K extends string>(width: number | null, cuts: Record<K, number>, was?: Record<K, boolean> | null): Record<K, boolean>;
export function widthClass(width: number | null, was?: "narrow" | "medium" | "wide" | null): "narrow" | "medium" | "wide";
/** ms. quick: a row or a count. base: a panel, a menu, a popup. slow: a fold or a pane. */
export const MOTION: Readonly<{ quick: number; base: number; slow: number }>;
export const RISE_PX: number;
/** Whether macOS Reduce Motion is on: nothing travels or loops then. */
export function calm(): boolean;
/** Call in init, then draw with `rise(el, this.risen)`: the view rises into place once. */
export function riseSoon(view: { risen?: boolean }, cx: Cx): void;
export function rise(el: Element, risen: boolean | undefined, ms?: number): Element;
/** Fades in place, for something big or with other things around it. */
export function fade(el: Element, shown: boolean, ms?: number): Element;
/** The fill a quiet control has while pressed. */
export const PRESS: string;
/** Opacities. */
export const STATE: Readonly<{ hover: number; press: number; disabled: number }>;
/** A quiet row or button: `.hover(lift(t)).active(sink)`. `liftText` brightens its words too. */
export const lift: (t: Theme) => Styler;
export const liftText: (t: Theme) => Styler;
export const sink: Styler;
/** A filled button: `.hover(dim).active(dimMore)`. A text link: `.hover(brighten(t)).active(dimMore)`. */
export const dim: Styler;
export const dimMore: Styler;
export const brighten: (t: Theme) => Styler;
/** A pane with nothing to show: one line, a hint under it, and at most one button. Pass gpui-kit's `div`. */
export function quiet(div: () => Element, t: Theme, about: { id: string; title: string; hint?: string; error?: boolean; action?: { label: string; onClick(cx: Cx): void } }): Element;

// Marks (parts.js) --------------------------------------------------------------------------------------

/** The display face, for a screen's one headline or a number that stands alone. */
export const HEADLINE: { face: string; size: number; line: number };
/** The Astrolabe look's own colors, or null under a theme that doesn't name them. */
export function look(t: Theme): { needs: string; fill: string; ink: string; hues: string[] } | null;
/** The color of a project's name and marks, or null: no look, or a color picked by hand. */
export function projectHue(t: Theme, token: string): string | null;
/** The same by a space's id. `colors`: `shared("space.colors")`. */
export const spaceHue: (t: Theme, id: string, colors?: Record<string, string> | null) => string | null;
/** A short dash in a project's color. */
export const dash: (color: string) => Element;
/** The four-point star: something needs the person. Nothing else may use it. */
export const star: (color: string, size?: number) => Element;
/** "Needs you" on the look's filled color, or null without the look. */
export function needsPill(t: Theme): Element | null;
/** An agent's status as one mark. `a`: an entry of `agents()`. */
export function statusMark(t: Theme, a: { status: string | null; stalled?: boolean; address?: string; pane?: string }, how?: { compact?: boolean; rail?: boolean; hue?: string | null; breathe?: object | null; onNeeds?: ((cx: Cx) => void) | null }): Element;
type Step = { name: string; state: "done" | "now" | "todo" };
/** Steps as a line of dots; null without the look, or for fewer than two. `words`: with the step's name. */
export function stepLine(t: Theme, steps: Step[], how?: { hue?: string | null; waiting?: boolean; words?: boolean; wide?: number; says?: string | null }): Element | null;
/** At most `room` steps with each one's name under it; null as for `stepLine`. */
export function namedSteps(t: Theme, steps: Step[], room: number, how?: { hue?: string | null; waiting?: boolean }): Element | null;

// Work that takes time (actions.js) ---------------------------------------------------------------------

/** What `run` does its work through. */
export interface Go {
  /** The run's context, for `sleep` and `notify`. */
  cx: Cx;
  /** `exec`, ended by Stop, by the limit and by the pane closing. */
  exec(command: string, args?: string[], opts?: { cwd?: string; on?: string | null; stdin?: string; timeout?: number }): Promise<{ code: number; stdout: string; stderr: string }>;
  /** The same, and a failed command fails the action with the sentence `says`. */
  must(command: string, args: string[], opts: object, says: string): Promise<{ code: number; stdout: string; stderr: string }>;
  /** From here on it saves: no Stop, and closing the pane lets the command in hand finish. */
  commit(): void;
  /** Call after other slow work: a stopped run goes no further. */
  check(): void;
}
export interface ActionSpec {
  id: string;
  /** The verb on the button: "Fetch". */
  label: string;
  /** The "-ing" word, no dots: "Fetching". */
  doing: string;
  /** The past word, shown for a moment. Leave it out when the pane shows the result. */
  done?: string;
  /** ms before it is stopped, 10 minutes at most. */
  limit: number;
  /** What a stop leaves behind: "Nothing was saved." */
  stopped: string;
  /** The sentence for an error that brings none of its own. */
  failed?: string;
  run(go: Go, ...args: any[]): Promise<any>;
  /** What Try again does when it must start afresh. */
  again?(cx: Cx, ...args: any[]): void;
}
export interface ButtonOptions {
  /** The pane's one filled button. */
  primary?: boolean;
  /** Handed to `run`. */
  args?: any[];
  label?: string;
  /** Why it can't be pressed now, written beside it. */
  why?: string | null;
  off?: boolean;
  /** For a row of small controls, such as a toolbar's. */
  small?: boolean;
  press?(cx: Cx): void;
}
export interface Action<T = any> {
  /** What the last good run returned, and when (ms since the epoch); undefined and null before one. */
  value: T | undefined;
  at: number | null;
  start(cx: Cx, ...args: any[]): boolean;
  /** `start` for a pane's own clock: what the last run said stays until this one ends. */
  tick(cx: Cx, ...args: any[]): boolean;
  stop(cx: Cx): void;
  busy(): boolean;
  /** Forgets a run nobody waits for any more. */
  drop(): void;
  /** Shows a failure as this action's own. */
  report(error: unknown): void;
  /** The button, with Stop beside it while it runs. */
  button(t: Theme, options?: ButtonOptions): Element;
  /** What it says when it was stopped or failed, with Try again; null when there is nothing to say. */
  line(t: Theme, options?: { why?: string | null }): Element | null;
  /** The button with its line under it. */
  view(t: Theme, options?: ButtonOptions): Element;
  /** For `load`: what fills the pane until the first answer, then null. */
  pane(t: Theme): Element | null;
  /** For `load`: the line over old rows when a refresh failed or is slow, or null. */
  stale(t: Theme): Element | null;
}
/** One button's work: busy, Stop, the limit, the error and Try again come with it. A missing word throws in init. */
export function action(spec: ActionSpec): Action;
/** What a pane reads to fill itself. */
export function load(spec: { id: string; doing: string; limit: number; failed: string; run(go: Go, ...args: any[]): Promise<any>; label?: string; stopped?: string }): Action;
/** One action for many things, each with its own lock: `.of(key)`. `alone`: only one is on screen at a time. */
export function actions(spec: ActionSpec & { alone?: boolean }): { of(key: string): Action };
/** Throw it from `run`: one plain sentence, and the raw output for Details. */
export function failure(says: string, details?: string): Error;
/** Call it in init: Tab goes over the pane's buttons and ⌘. presses Stop. `other` gets every other command;
 *  a pane never calls `nextCommand()` itself. */
export function commands(cx: Cx, other?: ((text: string, cx: Cx) => unknown) | null): void;
/** A quiet button. ghost: no fill until the pointer is on it. */
export const plain: (t: Theme, id: string, label: string, onClick: (e: unknown, cx: Cx) => void, ghost?: boolean, small?: boolean) => Element;
/** Puts `label` in your own clickable `el` and lets Tab reach it. */
export function reach(el: Element, t: Theme, id: string, label: string | Element, small?: boolean, primary?: boolean): Element;
/** The middle of a pane that waits for something `load` doesn't read. */
export function waiting(t: Theme, id: string, doing: string | null, at: number): Element;
/** When the spinner, the time and the tick show, ms. */
export const CLOCK: Readonly<{ spin: number; time: number; done: number; ending: number; stopped: number }>;
/** 42000 → "0:42". */
export function elapsed(ms: number): string;
/** 600000 → "10 minutes". */
export function span(ms: number): string;
/** Redraws while `going()` is true: when a spinner is due, then every second. */
export function pulse(cx: Cx, going: () => boolean): void;

// The two rows at a pane's top (toolbar.js) -----------------------------------------------------------------

/** The first row: what is open. Nothing goes at its right end, which is the window's own. */
export const headRow: (t: Theme, id: string) => Element;
/** The second row: how you see it on the left, `div().flex_1()`, then what you can do. */
export const toolRow: (t: Theme, id: string) => Element;
/** For a pane with no tabs, as headRow's children: its name, which one, and where that is. */
export const paneName: (t: Theme, name: string, which: string, where?: string | null, tip?: string | null) => Element[];
/** One open thing's tab in the first row. */
export const topTab: (t: Theme, id: string, on: boolean) => Element;
/** One choice of a few, side by side. `off`: why it can't be picked now. */
export function segments(t: Theme, id: string, items: { id: string; label: string; on: boolean; press(cx: Cx): void; tip?: string; off?: string }[]): Element;
/** The one thing the pane is for. One a pane. For work that takes time, use an action's `button` with `primary` and `small`. */
export const mainButton: (t: Theme, id: string, label: string, press: (cx: Cx) => void) => Element;
/** A quiet button that is on or off, or opens a menu. Add its label or icon, and `on_click`. */
export const toolButton: (t: Theme, id: string, on?: boolean) => Element;

// A list's menu and keys (rowkeys.js) -------------------------------------------------------------------------

export interface RowItem { label: string; run(cx: Cx): void; key?: string; off?: boolean; ends?: boolean }
/** A line between groups of items. */
export const LINE: null;
/** Any item. off: it can't work now. ends: it takes something away. */
export const item: (label: string, run: (cx: Cx) => void, how?: { off?: boolean; ends?: boolean }) => RowItem;
/** What Return does. */
export const open: (run: (cx: Cx) => void, label?: string) => RowItem;
/** What ⌘C does; `long`: ⌥⌘C. `exact`: a path, not copied when it holds a control character. */
export const copy: (label: string, text: string, how?: { long?: boolean; lines?: boolean; exact?: boolean }) => RowItem;
export const copyPaths: (label: string, paths: string[], how?: { long?: boolean }) => RowItem;
/** Items without what was left out, and no line first, last or twice in a row. */
export function tidy(items: (RowItem | null | undefined | false)[]): (RowItem | null)[];
export interface RowList {
  /** The row the keys are on, or null. */
  at: string | null;
  handle: any;
  /** Pass it every command: true when it was for the rows. */
  hear(text: string, cx: Cx): boolean;
  /** First in every render. `source`: what the rows belong to. */
  start(source?: string): void;
  /** Around each row, in the order the keys go. */
  row(t: Theme, id: string, el: Element, how?: { keys?: boolean; out?: number }): Element;
  /** Around what holds the rows. */
  area(el: Element): Element;
  /** A row's on_click, for a list where several can be picked. */
  click(id: string, go?: ((e: unknown, cx: Cx) => void) | null): (e: unknown, cx: Cx) => void;
  picks(): string[];
  letGo(cx: Cx): boolean;
  [more: string]: any;
}
/** Make it in init. `items(id)`: a row's menu. `more.group(ids)`: the menu for several rows, which turns picking on. */
export const rows: (cx: Cx, items: (id: string) => (RowItem | null | undefined | false)[], more?: { moved?(id: string, place: number, cx: Cx): void; group?(ids: string[]): (RowItem | null)[]; kin?(id: string): string | null; refuse?(id: string, cx: Cx): void; focus?(): void }) => RowList;

// Type to filter (rowfilter.js) ----------------------------------------------------------------------------------

export class Filter {
  /** mod: the mod's own name. can: whether the list is on screen. top: scrolls it to its first row. back: gives
   *  the pane the keyboard. finds: whether ⌘F is the filter's now. */
  constructor(on: { mod: string; list: RowList; can(): boolean; top(): void; back(cx: Cx): void; finds?(): boolean; typed?(cx: Cx): void });
  /** The words, in small letters; "" shows every row. */
  words: string;
  shown: boolean;
  /** Before the list's own `hear`. */
  hear(text: string, cx: Cx): boolean;
  /** First in every render. */
  keep(source: string): void;
  has(text: string): boolean;
  /** With the ids as they will be drawn, before the rows. */
  settle(ids: string[], words?: string): void;
  /** The box, over the rows, while `shown`. */
  bar(t: Theme, shown: number, all: number, said?: string | null): Element;
  /** In place of the rows when none match: `what` was looked in, "name". */
  none(t: Theme, what: string): Element;
  /** A row's text with the words marked. */
  text(t: Theme, text: string): Element;
  /** Around the pane. */
  area(el: Element): Element;
  close(cx: Cx): void;
  [more: string]: any;
}

// Find (find.js) ---------------------------------------------------------------------------------------------------

/** A line's place in a pane that draws its own lines: line * WIDE + column. */
export const WIDE: number;
export class Find {
  /** can: whether there is text now. back: gives the pane the keyboard. The rest is for text in an editor or drawn by the pane. */
  constructor(on: { can(): boolean; back?(cx: Cx): void; code?(): any; go?(offset: number, cx: Cx): void; top?(): number; lines?(): { of: unknown; lines: string[] }; parts?: number });
  shown: boolean;
  hear(text: string, cx: Cx): boolean;
  /** Marks the words on a `TextView`. `key`: which text it is. */
  mark(view: any, t: Theme, key?: string): any;
  /** Around the text, last, so the bar lies over it. */
  area(el: Element, t: Theme, cx: Cx): Element;
  close(cx: Cx): void;
  [more: string]: any;
}

// Times (times.js) -----------------------------------------------------------------------------------------------------

/** How long something took: "4m", "2h", "3d"; "" under a minute. */
export function age(ms: number): string;
/** When something was: "just now", "4m ago", then its day. Both in ms since the epoch. */
export function ago(at: number, now: number): string;
