// FORK(mod-kit): what `import { … } from "astrolabe"` gives a mod: the parts Astrolabe's own panes
// are made of. The files beside this one are the same byte-for-byte copies those panes carry. The guide is
// in the app home's AGENTS.md ("The Astrolabe kit"), the types in astrolabe.d.ts, and astrolabe-starter is
// a small pane made of these parts, to clone.
//
// Read a size when you draw it (`TEXT.body` inside render), not into a constant of your own: a person's
// a later build may let it be changed.

export * from "./tokens.js"; // sizes, spacing, corners, motion, hover and press, `quiet` for an empty pane
export * from "./parts.js"; // the look's colors, project hues, status marks, step lines
export * from "./actions.js"; // buttons that work, stop, fail and try again; a pane's loading; its commands
export * from "./toolbar.js"; // the two rows at a pane's top
export * from "./rowkeys.js"; // a list's right-click menu and keys
export * from "./rowfilter.js"; // type to filter a list
export * from "./find.js"; // ⌘F in text
export * from "./times.js"; // "4m", "2h ago", "Dec 3"
