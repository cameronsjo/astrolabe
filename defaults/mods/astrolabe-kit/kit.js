// FORK(mod-kit): what `import { … } from "astrolabe"` gives a mod: the parts Astrolabe's own panes
// are made of. The files beside this one are the same byte-for-byte copies those panes carry. The guide is
// in the app home's AGENTS.md ("The Astrolabe kit"), the types in astrolabe.d.ts, and astrolabe-starter is
// a small pane made of these parts, to clone.
//
// Sizes are the designed ones. The app scales text and corners, and swaps in the title font, by the person's settings as
// it draws, so pass `TEXT.body` on as it is and don't work out a width or height from it.

export * from "astrolabe/tokens.js"; // sizes, spacing, corners, motion, hover and press, `quiet` for an empty pane
export * from "astrolabe/parts.js"; // the look's colors, project hues, status marks, step lines
export * from "astrolabe/actions.js"; // buttons that work, stop, fail and try again; a pane's loading; its commands
export * from "astrolabe/toolbar.js"; // the two rows at a pane's top
export * from "astrolabe/rowkeys.js"; // a list's right-click menu and keys
export * from "astrolabe/rowfilter.js"; // type to filter a list
export * from "astrolabe/find.js"; // ⌘F in text
export * from "astrolabe/times.js"; // "4m", "2h ago", "Dec 3"
