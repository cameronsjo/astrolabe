# Herdr app

<!-- Written by the Herdr app on every start. Edits here are overwritten. -->

If `AGENTS.local.md` is in this folder, read it too: the person's own notes
on their setup (what they changed and how they like it). Herdr never writes
or replaces it; put lasting notes about this machine's setup there.

This folder is **the Herdr app's whole interface, as files**. The Herdr app
is a desktop app for terminals and coding agents, and it redraws itself from
these files while it runs: change a layout, a key or a panel here and the
window follows within a second. Shipped layouts and mods are Herdr's:
change settings for look, or clone before editing structure/code (see Layouts).
When someone asks for something ("a sidebar
of my PRs", "give ctrl+1 back to the shell", "make it warmer", "move the
agents list to the right"), you do it by editing these files or writing a
mod. Nothing in the default interface is special: the spaces sidebar, the
agents list, the tab bar, menus, dialogs and notifications are built
from the same parts you have.

## Two programs

- **`herdr-app`**, the window: spaces, tabs, layouts, panels.
- **herdr-core (`hc`)**, which runs every terminal and agent. They keep
  running when the window closes or updates. You can use `hc` yourself:
  start a terminal, read its screen, send it text, wait for an agent
  (`hc --help`). The Herdr app is one client of it.

`herdr-app` controls this app; `hc` controls herdr-core.

## What you can and can't do

You can: rearrange and restyle the whole window (layouts), rebind any key,
write panels (mods) that list, filter and act on spaces, tabs, agents
and terminals, open dialogs, popups and floating blocks, show a live
terminal inside a block, run any app command, run programs (`exec`) and
fetch URLs, keep state per mod or shared between mods, animate natively.

You can't: use HTML, CSS, a web view (a browser pane is a layout block,
not a mod <!-- FORK(browser) -->), Node APIs or `setTimeout`; draw
outside your block except through overlays; change how a terminal itself
draws text; read or change other mods' code at run time.

## What mods are written in

Mods use **gpui-kit** (its gpui-shell): JavaScript that describes **GPUI**
elements, a native GPU UI (`div()`, flex, children,
`.on_click`). There's no DOM: the script describes, Rust draws. Background:
https://gpui-kit.com. The Herdr app carries its own copy with additions
(`frames`, `loop`), so **the type files here are the truth**:
`gpui-kit.d.ts` for elements and `herdr.d.ts` for the app's data and
commands. They're rewritten on every start to match this version.

## Changing things safely

- Edits apply at once. If a file is invalid, the app keeps the last good
  version and writes why to `<name>.error` (`layout.error`, `keys.error`,
  `settings.error`, `programs.error`). Check after every edit.
- `herdr-app check <mod folder>` loads a mod once and checks its initial
  description and eager native elements, including virtual lists and motion.
  It does not lay out the mod or run deferred rows, nested renders, or later
  async states. Never call a mod done without a passing check; also try it
  in the app.
- **Escape hatch:** `ctrl-alt-shift-escape` always works: it sets the shown
  layout and `keys.json` aside (`*.reset-<time>`) and goes back to the
  default `main` layout. Nothing can rebind it.

## Seeing the window

`herdr-app shot [file.png]` saves the current window frame as a PNG
and prints its absolute path (default: `herdr-shot.png` in your current
folder). Use it when debugging mod UIs: inspect spacing, colors, terminal
images, overlays, popups and floats. It captures the app, not the desktop,
at the window’s physical pixel size, even when covered or minimized. No
screen-recording permission is needed. Herdr must be running; before its
first frame or during GPU recovery it reports an error instead of a PNG.
`HERDR_APP_HOME` selects which running window to ask, as with `status`.

On macOS, to run a second window with separate settings and terminals, start
a new instance with its own app home and core session. For example, if the
app is in Applications:

```sh
HERDR_APP_HOME="$HOME/.config/herdr-work" HC_SESSION=work open -n /Applications/Herdr.app
```

Use the same `HERDR_APP_HOME` for `herdr-app status` and `herdr-app do`, and
`HC_SESSION=work` for `hc`. Restarting that window keeps its home and session
even when another Herdr window is open.

## The files

| File | What it decides | Applied |
|---|---|---|
| `layouts/<name>.json` | the window and its whole look: blocks, theme, fonts, backgrounds, pane frames; one file per layout (`main`, `terminals`, `win98`, any you add) | live |
| `keys.json` | what every key does | live |
| `settings.json` | the person: zoom, sounds, fonts, layout options, worktree directory | live |
| `mods/<name>/` | panels: small JavaScript programs; a folder named `frame-...` is not loaded (the prefix is the app's own) <!-- FORK(frame-names) --> | live (hot reload) |
| `AGENTS.local.md` | the person's notes on their setup, for agents | never written by Herdr |
| `programs.json` | how programs show (name, icon, tile), on top of the built-in table | live |
| `icons/` | the shipped program icons | written by Herdr (put your own elsewhere) |
| `frame/` | the app's own screens (welcome, ...) | rewritten by Herdr on every start: don't edit, it won't stick |
| `view.json` | this screen's selected space/tab/pane, zoom, settled tabs, recent spaces and seen attention | written by Herdr |
| `shared.json`, `data/`, `seen.json`, `installed.json`, `window.json`, `windows.json` | mod state, bookkeeping, where the window was (size, maximized), mods' windows (spots, kept ones) | written by Herdr |

Shared state is saved atomically in the background, with the latest change winning.
If `shared.json` is invalid, Herdr logs a warning and keeps it as
`shared.json.corrupt-<time>` before starting empty.
`herdr-app check` uses empty shared state in memory and leaves this file untouched.

## The model: spaces, tabs, terminals

Every layout shows the same world; a layout may show less, never a
different one. Each machine keeps its spaces, tabs and splits in its core's
`herdr-app` document. Connected screens share that layout and live terminals,
not their focus, zoom or attention. Use commands to change structure; there
is no `spaces.json`. On simultaneous edits the newest accepted document wins
(no merging); structural commands fail while that machine's layout is unavailable.
Mod pane props are stored as given, never machine-qualified. Space order is local
machine first, then machines by name; `space.move` stays inside its machine's block.
In the expanded Spaces sidebar, drag a space to reorder it within its machine;
the highlighted line shows where it will land.

- A **space** is a place to work, on one machine: this one, or another
  from `hc machine ls` (`spaces()[i].machine`). Herdr leaves out machines
  added with `--temp` (an agent's short-lived sandbox): no spaces, not in
  `machines()`, and mods listing machines skip `temporary`. Names work as in Herdr:
  a space nobody named is called after where its first terminal is now
  (its repo, else its folder, `~` at home) and follows it; once named
  (`space.rename`), the name stays; renaming to "" goes back.
  `spaces()[i].named` says which. Where a space is now is its terminals'
  live folders (`panes()[i].cwd`), not the folder it was made in: new
  tabs start where its focused pane is, and the default mods take a
  space's repo from its first terminal.
  If starting in an inherited folder fails, new spaces, tabs and splits retry in
  that machine's home. Explicit invalid folders still fail.
- A **tab** is a piece of work in a space: its terminals and how they're
  split right and down. One nobody named is called by its place (1, 2,
  ...), as in Herdr; `tab.rename` names it ("fix login"). A space
  has one or more; closing the last one closes the space (it stays in
  `recent`).
  The + menu opens agents in unnamed tabs. The tab bar follows the
  agent and shows the shell again after exit. Double-click a tab to set its name.
- A tab can be **settled** (`tab.settle`): put away on this screen, still running;
  `settled` on each tab. The shipped layouts don't use it (they list every
  tab); a mod that does can hide or fold settled tabs. Showing one, or an
  agent in it needing the user, brings it back.
- A **pane** is a terminal on screen, or a **mod** beside them (a markdown
  viewer, a board, a git panel): `pane.split {direction, mod, props}`. A
  mod pane splits, zooms, closes and gets a header like any pane, keeps
  the keyboard when clicked, and is saved with its tab; its `props` tell
  it what to show (a file, a folder). Closing a terminal pane ends its
  terminal, and a program exiting closes its pane, even if Herdr was closed.
  Terminal panes are kept by their machine's core (`keep: true`). A lost
  terminal (core crash, reboot, logout) gets a shell in its last folder,
  with the same address; its original command is never run again. Splits
  and mod panes stay. An exited or killed terminal is closed, not restarted.
  Focus, zoom, recent spaces, settled tabs and seen attention stay on this screen.
- Every terminal is a core terminal. Herdr labels the ones it starts with
  `herdr.space=<id>` and `herdr.tab=<id>`. **A terminal with those
  labels shows up there**, even one you start yourself:
  `hc run --keep --label herdr.space=<id> --label herdr.tab=<id> -- claude`.
  Labels use ids local to that machine; remote ids shown by the app have a
  `<machine>/` prefix (strip it when writing labels on that machine). Adoption
  also enables core keep; `terminal.park` removes the pane and disables keep.
  When a core change is needed, `terminal.keep` / `terminal.park` acknowledge
  with `pending: true`, then apply after the machine replies; failures show a toast.
  Normal quit waits for pending terminal changes and layout writes; remote waits are bounded.
  An id Herdr doesn't know becomes a new space or tab (unnamed: Herdr's names).
  Terminals without the labels (another app's) stay out of Herdr's
  screens, and so do other machines' terminals, unless Herdr started them
  for a space on that machine.
- **Agents** are terminals whose program reports a status (OSC 7501):
  `working`, `blocked`, `idle`, or `done` = finished while the user wasn't
  looking (it becomes `idle` once they look). A space's and a tab's
  status is the most urgent of its agents: blocked > done > working > idle.
- **Sub-agents** are terminals an agent started with `hc run`: the core
  records the starter as `parent` (see `terminals()`). Parent addresses use
  the app's machine names, or a bare ID for this computer, when they can be
  mapped; otherwise they stay as the core reported them. They belong to their
  parent's tab without a pane; the default sidebar shows them,
  `terminal.peek` opens one, `terminal.keep` gives one a pane.
  A new tab goes to the nearest ancestor's space on the terminal's machine.
  If no ancestor has a pane there, Keep uses the shown space on that machine.
  If another machine is shown, the peek's Keep button falls back to the first
  space on the terminal's machine. Keep is hidden if that machine has no space.
  Splits ("right" or "down") still use the focused pane.
  Ctrl-click (Cmd-click on macOS) a live terminal address in terminal text to
  peek at it. Bare addresses refer to the machine of the terminal showing them;
  use `machine/address` for another machine. Names and non-live addresses aren't links.
- **Agent navigation order** belongs to the mods. A mod displaying agents calls
  `setAgentOrder(list.map(a => a.address))` on render so `agent.next`,
  `agent.prev` and `agent.select {index}` (1 = first) use that order. Herdr
  keeps the last published order until the next call or app restart,
  skips agents that are gone, and appends unlisted agents in model order.

## Layouts: `layouts/<name>.json`

Each file is one whole window. `layout.switch` (`ctrl-shift-l`) cycles
through them, `layout.switch {name}` picks one; `shared("layout")` is the
shown one's name. The default is `main` ("Herdr"). Its active tab joins
the terminal surface, with Files and Changes beside the panes when open.
`sheet-side` groups spaces by machine and shows agents and their helpers.
`sheet-tabs` shows tabs, opens the new-tab menu and remembers the Files or
Changes panel per space. The welcome sets which panels are available in
shared `"workspace.panels"`. `sheet-pane` draws pane headers. There is no
status row; the agent count sits in the Agents heading (with how many need
you when agents are grouped by space), and pane headers
show their folder's git branch.

In Settings (Spacing, Tabs and sidebar, Alerts), Pane gaps sets the space between split panes
(off, 4, 8 or 12), and Sidebar button chooses whether the button folds
the sidebar to a rail or hides it. Space marks shows each space as a
color dot or as a colored square with its first letter or leading emoji,
also on the rail. Helpers sets whether an agent's helpers start shown or
folded; a person's own fold per agent is kept across restarts, and a
helper that needs you always shows. These choices are saved under
`settings.json`'s `layouts.main` as `pane_gaps`, `sidebar_button`,
`space_marks` and `helpers`. The sidebar remembers its size, and machine
groups remember their folds. The Idle section remembers whether it is
open. Other agent groups fold for the current session.

Herdr also ships `terminals` ("Terminals", with tabs in the title bar and
a space picker) and `win98` ("Herdr 98", a desktop in the `win98` mod).
Add a layout by writing a new file. The Files panel supports Windows folder paths with spaces,
parentheses and apostrophes, and preserves Unicode file and folder names
(including Chinese). Directory links expand as folders; their contents load
only when expanded. For either panel, put `bare` in the layout block's
`content.props`. For example,
`"content": { "mod": "files", "props": { "bare": true } }` drops the
panel's border, rounded corners and background so the layout's surface
shows through. It uses a 32 pt header without a line beneath it.

Personal layouts can also use the shipped `spaces`, `agents`, `tabs`,
`pane`, `workspace-chrome`, and `workspace-status` mods.

**Herdr's own layouts and mods are read-only.** They are replaced whole
on every start. Use settings.json for look (fonts, sizes, theme, colors,
sounds), where the layout leaves them unset. Herdr (main) has no look of
its own, so your settings decide it; Herdr 98 and Terminals bring their own
look. A new install opens on `astrolabe`, whose first screen is Home; the layout last shown is kept after that. The theme picker overrides any layout. To change a shipped layout's
look beyond that, or its structure/code, clone it and edit the clone:

```sh
herdr-app do layout.clone '{"name":"main","as":"my-layout"}'
herdr-app do mod.clone '{"name":"files","as":"my-files"}'
```

`layout.clone` (Duplicate layout in the palette) copies the layout, its
clicks and its saved options, then switches to the clone. Without `as`,
Herdr picks the next free name starting at `<name>-copy`. An explicit name
must be free of both an existing layout and saved choices. If Herdr
finds saved choices but cannot copy them, the duplicate starts at defaults
and Herdr shows a notice. Automatic rescue copies also carry saved options.
A cloned layout records `cloned_from: {name, version}` and keeps its mod
references. Clones are yours and never updated.

`mod.clone` (Duplicate mod in the palette) defaults to `<name>-copy` and
refuses an existing destination. It rewrites its own `mods/<name>/` asset
paths and self-opening overlay names to the new name. Point your layout's
`content.mod` to the clone to change its code.

If you edit a shipped file anyway, the next start moves it to
`<name>-edited` (a mod folder or layout JSON; a number is added if taken),
copies its layout clicks, restores Herdr's version and shows a toast.
No-longer-shipped things go if
untouched, otherwise they stay.

Clicks (sizes, shown/hidden, stack child, floating spots, theme picks,
background, text size, pane header height and border/focus look) live
in `layouts/.state/` and survive restarts. Don't edit those files.
A deliberate layout-file edit beats a click on that field.
`layout.reset {name}` resets a shipped layout and its clicks, keeping its
previous file aside as `<name>.json.old-<time>`.

A layout is a tree of nodes. Four types:

- `block`: shows content. `"content"` is `{ "mod": "<folder>", "props": {...} }`,
  `{ "terminal": "t7" }`, `{ "tab": "active" }` (the shown tab's
  terminals as it arranges them), or `{ "agent": "focused" }`. An agent block
  shows one terminal at full size. It shows the agent chosen by `agent.focus`,
  `agent.select`, `agent.next` or `agent.prev`. Otherwise it shows the focused
  pane's agent or the first agent in navigation order. Or `{ "mod": "browser-prototype",
  "props": { "browser": "b1", "url": "...", "profile"?: "agent" } }` (a web
  page: the shipped `browser-prototype` mod draws it, and the page itself is a
  native view the app places with `nativeView("browser", id)` from `herdr-native`; it never
  opens in `floating`). A browser pane's header bar places `nativeView("address", id)`, where the
  app paints the page's whole address: a mod never gets it, and an empty slot shows none. <!-- FORK(browser) -->
- `row` / `column`: children side by side / stacked.
- `stack`: shows one child (`"active": "<child id>"`), with an optional
  `"header"` (a mod that draws tabs, or `"tabs"` for a plain built-in strip).

Properties any node can have:
- `id` (unique; commands use it), `size`: `{ "px": 240 }` or `{ "weight": 2 }`
  (shares of what fixed siblings leave), `min` / `max` (px), `hidden`.
- Paint: `background` (a color; `{ "gradient": ["#2a6cbd", "#0b2a57"], "angle": 165 }`;
  or `{ "image": "backgrounds/sky.jpg", "fit": "cover" | "contain" }`, a path in
  the home folder), `border` (`{ "width": 1, "color": "border" }`), `radius`,
  `shadow` (`"sm" | "md" | "lg"`), `focus` (`{ "border": {...} }` when the
  focused pane is inside).
- Rows, columns and stacks can use `"corners": { "radii": [11, 11, 11, 11], "outside": "chrome" }`.
  Give top-left, top-right, bottom-right and bottom-left radii in px, capped at
  13 before zoom and half the shorter side after zoom. Supply the opaque color
  of the desk behind the corners. Program backgrounds and the unfocused veil
  follow the cut, as do square pane frames along a shared container edge.
  Keep mod backgrounds square where they reach these corners so the curve
  cuts them once. Corners stay off if the cut would touch an inset outline,
  overlap a rounded pane frame, or overlap a descendant with its own radius,
  visible border, visible focus border or shadow. The tab block's pane style
  counts even with no tab or when there is no frame. Any translucent line in
  that style needs an opaque solid frame background. Corners are ignored in
  overlays, under a rounded ancestor, or inside another declaration in effect.
  They are also ignored with blur or a translucent window background, an
  unknown or translucent outside color, or the declaring container's own
  radius, visible border, visible focus border or shadow. Zero radii,
  zero-width lines and fully transparent lines do not count as looks.
  A focus border still counts if its width differs from the resting border.
  Only `sm`, `md` and `lg` count as shadows.
  Pane-drop previews stay square. The curve can trim the scrollbar at the end
  of its track. Hit testing stays rectangular, so leave controls inset.
- `padding`: space inside the node's edge, px: `16` or `[vertical, horizontal]`.
- row/column: `gap` (px between children), `divider` (`{ "width": 1, "color": "border" }`),
  `resizable` (default true: drag the boundary). This applies to that row/column only.
  On a resizable boundary, the divider's optional `hover` color shows while the pointer
  is over it and `active` while dragging (default: `hover`), e.g.
  `{ "width": 1, "color": "#00000000", "hover": "accent" }` shows a line only then.
- `movable` (default true): panes can be dragged by the app's top-center grip within a split tab.
  Unlike `resizable`, it inherits: the nearest explicit ancestor wins, through the
  tab tree and then the layout's tab block and its ancestors. Root `"movable": false`
  opts the layout out. Composition terminal blocks aren't tab panes and never drag.
  Center drop swaps panes; an edge drop places beside it. Escape or dropping outside
  another pane cancels. Zoomed tabs and one-pane tabs don't drag. The grip appears
  on top-edge hover, regardless of the header's position or presence. Only the grip
  starts dragging; header mods don't need drag handlers. `panes()` exposes `movable`.
  A Chat (`astrolabe-session`) pane's entry also names its relay session as `session`. <!-- FORK(astrolabe-sessions) -->
- `floating`: blocks over this node (below).
- `window_drag: true`: dragging the node moves the window, a double-click
  maximizes it. A mod's own control inside opts out by stopping the press:
  `.on_mouse_down("left", (_e, cx) => cx.stop_propagation())`.
- Root only: `"titlebar": "none"` hides the system title bar so the layout
  draws its own (a bar mod in a `window_drag` block). macOS keeps its window
  buttons over the layout at `"traffic_lights": [x, y]` (px); leave them
  room. Where the system draws no buttons (`window().buttons`, Linux and
  Windows), the bar draws them with `window.minimize`, `window.maximize`, `window.close`.
  Windows' shipped tab bar and system strip use vector window icons, with a
  restore icon when maximized, rather than font glyphs.
- Root only: `"window_blur": true` blurs what's behind the window where the
  system can (macOS, Windows, some Wayland compositors). Colors with alpha
  then show the desktop through frosted glass: make `background` and
  `canvas` transparent and give the sidebar a translucent `chrome`
  (`"#0b102466"`). Nodes with solid colors stay solid.
- Root only: `"title"` is the name Settings shows for this layout (else its file name).
- Root only: `"preview": "layouts/<name>.svg"` (or png): the picture the
  settings screen shows for this layout. Draw one when you make a layout;
  without it the person sees a plain frame. New layouts and `themes/*.json`
  show up in settings by themselves.
- Root only: `"terminal_menu": "my-menu"` chooses the mod for terminal
  right-clicks (including Shift+right-click). Omit it for the shipped `menu`;
  an unknown mod logs a warning and falls back to `menu`. Clone a shipped
  layout before changing this field. Other menus are unchanged. (Exception:
  the value `astrolabe-menu` also takes the worktree entries out of the + menu
  and `sheet-side`'s space menu.) <!-- FORK(astrolabe) -->
- Root only: `"link_handlers": ["my-browser", "my-viewer"]` chooses which mods
  handle Ctrl-clicks (Cmd-clicks on macOS) in terminals, in order. Clone a
  shipped layout before adding link handlers.
- Root only: `"toast": "my-toast"` chooses the mod that shows notifications
  in In-app mode, including Herdr's own alerts and every `notify()` call.
  An unknown mod logs a warning and falls back to the shipped `toast`.
  The mod gets `props()` with `{title, body, level, icon, action, timeout, overlay}`
  (`timeout` is optional). The astrolabe layout names `astrolabe-toast`, which fades in and closes an info or success toast after 3.6 s; like the shipped `toast`, it fits its height to the text. <!-- FORK(astrolabe) --> Toasts hang from the top of the panes, centered on the window; a layout's `toast_position` option (`top`, `pane` for the focused pane, `corner`) moves them. <!-- FORK(toasts) --> An agent's alerts share one toast, and a program's own notice (OSC 9/777) shows in it; in the astrolabe layout that toast is a one-line card, with "needs you" cards above "finished" ones; a layout's `desktop_notices` option (`background`, `always`, `never`; missing means never) also sends "needs you" to the system's notifications. <!-- FORK(agent-toasts) --> A layout's `toast_max` option (a count) caps the stack and counts crowded-out "needs you" cards under it. <!-- FORK(toast-max) --> Its `toast_on_finish` switch (missing means on) turns off "finished" cards. <!-- FORK(toast-on-finish) -->
- Colors are theme names (`border`, `accent`, `surface`, ...) or `#rrggbb[aa]`.

A personal terminal menu replaces the whole menu; it doesn't merge items.
Create `mods/my-menu/main.js` and `mod.json` (e.g.
`{"place":"none","overlay":{"width":280,"height":100}}`), then set the layout root's
`"terminal_menu": "my-menu"`. It opens as a pointer popup, default 220×260 px;
its `mod.json` overlay width/height override those defaults. It gets
`props()` = `{tab: "pane", target: {pane, terminal}, overlay}`. Always use
`target.terminal` or `target.pane` in actions, not the focused terminal:
right-clicking a different terminal must act on the one clicked. A terminal
shown outside a tab (a layout terminal block, a window) has no pane:
`target.pane` is its block's id, not in `panes()`, so leave out pane items
there, as the shipped menu does. A press on the terminal itself, not on its row, adds `text: true`, and `mouse`: whether its program takes the mouse. <!-- FORK(text-menu) --> For example:

```js
import { View, div } from "gpui-kit";
import { props, run, closeOverlay } from "herdr";
export default class MyMenu extends View {
  render() {
    return div().id("split-target").child("Split this pane").on_click(() => {
      const {target, overlay} = props();
      closeOverlay(overlay);
      run("pane.split", {pane: target.pane, direction: "right"});
    });
  }
}
```

### Layout options

Add an `options` object at the root of the layout. While the layout is active,
its options appear in file order in the layout's card at the top of Settings > Look.
Options with a key the Astrolabe layout uses (`pane_gaps`, `space_marks`, `toast_position` …) are on
Spacing, Tabs and sidebar or Alerts instead. <!-- FORK(custom-look) -->

```json
{
  "options": {
    "compact": { "kind": "switch", "label": "Compact labels", "default": false },
    "detail": {
      "kind": "choice",
      "label": "Details",
      "description": "How much detail the panel shows.",
      "default": "short",
      "choices": [
        { "value": "short", "label": "Short" },
        { "value": "full", "label": "Full" }
      ]
    }
  }
}
```

Keys match `^[a-z_][a-z0-9_]*$`. The key `__proto__` is reserved. Labels
must be nonempty. Switch defaults are booleans. Choices need
two to six distinct, nonempty string values, each with a label, and a
default matching one value. Each option can have a description.
A malformed declaration of a supported kind is a layout error. Unknown
fields are ignored. An unknown kind is skipped and reported in
`layout.error` while the rest of the layout loads.

Mods can read `layoutOptions()` in `render` to get the active layout’s
values. For example, `layoutOptions().compact === true` checks the switch
above. Mods that read the values re-render when they change and keep their
instance state. Only supported declared keys are returned. `layout().options`
keeps the declarations in file order. A layout with no options
returns an empty object.

An option can apply `set` to existing nodes by id. A switch uses `"on"`
and may also give `"off"` an entry. A choice uses its declared values.
Values with no entry use the layout and its saved clicks.

```json
"set": {
  "4": {
    "main": { "content": { "pane": { "gap": 4 } } },
    "meter": { "hidden": true }
  }
}
```

A patch can change visibility, size and limits, gap, padding, divider,
background, border, focus, shadow, radius, corners, and font and terminal
metrics. A tab block can set look fields of its existing `content.pane`,
including `corners`, and look fields of its existing pane header. Each
field replaces its old value. Use `null` to clear an optional field. The
layout reader rejects unknown or ambiguous node ids,
undeclared values, invalid field values, theme changes, and changes to
structure or block content.

The selected value takes effect at once. Its fields win over saved clicks
while it is selected. Show, hide, toggle, and resize commands reject
changes to fields currently set by an option. Affected dividers cannot
be dragged.
Choose a value that leaves a field alone to use the saved click again.
If several selected options set the same field, the last one in file order
wins. Changing options writes their values to settings.json. The layout file
and click state stay separate. `layout()` shows the layout as written
with your clicks. Options that change the layout are not applied in it.
Pass that tree to `layout.set` to edit it as usual. On a personal layout,
`layout.set` writes saved clicks into the file, so a saved Show can make
a missing mod required. Read `layoutOptions()` for the selected choices.

Settings shows which positions need a missing mod. Unavailable positions
cannot be selected. The app uses an available default or another available
position. An optional block can stay hidden until its mod is installed,
even if a Show click was saved. Commands to show, hide or toggle a block
whose mod is missing report the missing mod. The saved click and option
preference return when the mod returns. `layoutOptions()` still reports
the preference.
Older versions that support options but ignore `set` keep the original
controls and show the authored fields. They still count hidden blocks
with absent mods as missing and may fall back to the default layout.

### The look: on the layout, cascading

A layout's own look wins; settings.json fills what it leaves unset.
The theme picker overrides both. These go
on any node, and the nearest node up the tree wins, so the root sets the
layout's look and a block can differ:

```json
{ "id": "root", "type": "row", "theme": "graphite", "colors": { "accent": "#a7b4c6" },
  "font": "Geist Mono", "font_size": 15, "ui_font": "Geist",
  "terminal_padding": [10, 6], "terminal_opacity": 1, ... }
```

- `theme`: `graphite`, `ink`, `moss` (dark), `paper` (light), or the name
  of a file in `themes/`; or one for each appearance:
  `"theme": { "light": "paper", "dark": "graphite" }` follows the system's
  light or dark mode (or the person's `appearance`). `app.theme {name}`
  sets the half of the name's lightness. A layout without a theme shows
  settings.json's theme, else graphite or paper (in this build, `artificer-dark`
  or `artificer-light`, shipped files in `themes/` <!-- FORK(artificer) -->). `colors` overrides any theme color by name (see
  `theme()` below), for terminals and panels alike: overrides apply in
  both appearances, so name theme colors (`chrome`, `canvas`) rather than
  writing hex when a layout should work light and dark. `terminal_bold`
  (`#rrggbb`) draws bold text that has no color of its own in that color, like
  Ghostty's `bold-color` set to a color (bold palette colors stay as they are); unset, bold keeps the terminal foreground <!-- FORK(bold-color) -->.
  `focus_outline` is the line around the focused pane on the `astrolabe` layout; unset, it is `accent`, or `ring` in a theme that names `needs` <!-- FORK(astrolabe-parts) -->.
- `themes/<name>.json`: `{ "background", "foreground", "selection",
  "cursor"?, "ansi": [16 colors], "colors"?: {...} }`, all `#rrggbb`; panel
  colors are derived from these, `colors` overrides them. Herdr ships
  `atom-one-dark`, `artificer-*` and `astrolabe-*` (a `-dark` and a `-light` each) <!-- FORK(astrolabe-theme) -->. The original unedited Atom One Dark and Win98 theme files
  are upgraded to readable terminal colors; edited theme files are kept.
  A theme named like a layout (`themes/win98.json`) is
  that layout's own: Settings offers it only there.
- `terminal_line_height`: row height multiplier (default 1, clamped to 0.8..2).
  Text stays centred; joining characters, cursors and images follow the rows.
- `terminal_cell_width`: column width multiplier (default 1, clamped to 0.8..2),
  like Ghostty's `adjust-cell-width` as a percentage (`-5%` is 0.95). Glyphs
  are placed in their cells as Ghostty places them.
- `terminal_padding`: space around the terminal grid, in pixels at zoom 1.
  In tab panes with a square frame, full-screen programs on the alternate
  screen fill the padding with the terminal's default background unless one
  single color covers at least 80% of the visible cells. That color stays
  while it covers at least 70% of the visible cells or 80% of the perimeter.
  A different color reaches the padding when it forms a full-width top or
  bottom bar or a full-height sidebar. A short colored accent can interrupt
  that band. Tabs and pills that occupy only part of an edge stay in the grid.
  A terminal also displayed in an agent block keeps its existing padding colors.
- `terminal_scroll_speed`: wheel and trackpad multiplier (default 1, clamped
  to 0.1..5), including mouse reports to programs. Small moves accumulate.
- `font` / `font_size`: the terminals', the Files preview's and the Changes
  diff's (px at zoom 1); `ui_font`: the mods' (their text sizes are their own,
  in px, and follow zoom). Optional: without them a layout uses settings.json's,
  else Herdr's (JetBrains Mono 14, Geist).
  Herdr (main) leaves these unset; Terminals sets text size 15, and Herdr 98
  brings its own fonts.
  JetBrains Mono, Geist Mono and Geist ship with Herdr; any installed font
  works (a terminal font the machine lacks falls back to JetBrains Mono).
  A layout brings its own fonts: `.ttf`/`.otf` files in a mod's `fonts/`
  folder (or the home's `fonts/`) load at start and on the next look change,
  so a layout and its mod folder travel together (Herdr 98's do: its pixel
  fonts are in `mods/win98/fonts/`).
- `font_weight` (100..900): the terminals' text weight. Default 500
  (Medium); 400 is Regular, 300 Light, using the family's nearest face.
- `font_weight_bold` (100..900): bold terminal weight (default 700), using the nearest face.
- `pane_scrollbars` in settings.json (default `true`): show terminal scrollback
  with a slim thumb and track. Drag the thumb or click the track to jump there.
  With little or no terminal padding, the hit lane overlays the last 8px;
  terminal columns do not change. Hidden in alternate-screen programs.
- `terminal_opacity` (0..1): below 1, the background behind a terminal
  (a pane frame's, the layout's gradient) shows through its text.
- Switching layouts switches the look. The theme menu changes the shown
  layout's root `theme`.
- Today only the root's look applies; a block's own look is coming.

### Pane frames

The tab block says how each pane of the shown tab is wrapped:

```json
{ "tab": "active",
  "pane": { "gap": 6, "radius": 6, "background": "surface",
            "border": { "width": 1, "color": "border" }, "focus": { "width": 1, "color": "accent" },
            "header": { "content": { "mod": "pane" }, "height": 30, "position": "top", "reveal": "always" },
            "lone": false } }
```

- The look applies to every pane; `focus` replaces the border while the
  pane has the keyboard; `gap` is the space between panes.
- For rounded panes with a gap, give the tab block a solid `"background": "chrome"`
  and its pane style `"gap": 6, "corners": { "radii": [11, 11, 11, 11], "outside": "chrome" }`.
  Use the actual tab block background for `outside`, since that is what shows
  in the gap and behind the cut. The four radii and their limits are the same
  as for containers. The border, focus line, terminal padding, opted-in
  header and veil follow the curve when drawn. With `lone: false`, the only
  pane still rounds its content so splitting, zooming or switching tabs
  keeps the same shape. Its frame, header and program-background padding
  keep their usual rules. An empty tab has no pane to round.
  Keep header and pane mod backgrounds square where they reach the curve.
  The cut can trim the end of the scrollbar. Hit testing stays rectangular.
  Pane-drop previews stay square and grips can draw across the curve in
  narrow panes.
  Pane corners are ignored if the tab block's background isn't a matching
  opaque solid color, a node in the tab tree can change the backdrop or has
  its own corners, radius, visible border, focus border or shadow, or the
  pane frame has `radius` or a shadow. A translucent border or focus line
  needs an opaque solid frame background. Blur,
  a translucent window background and a rounded ancestor also disable the cut.
  A container cover in effect takes precedence throughout its subtree,
  including if an overlapping outline prevents the container's cut at paint time.
- `veil`: 0 to 1 (`"veil": 0.4`). Panes other than the tab's selected one
  fade by that much: the terminal's background colour (the theme's
  `background`, ignoring its alpha) is drawn over them at that opacity, so
  their text fades and the look follows the theme. With `terminal_opacity`
  below 1 it also covers what shows through the terminal. A dialog or input
  taking the keyboard doesn't veil the selected pane, and a zoomed tab isn't
  veiled. Clicks go through it.
- `header`: a mod drawn on each pane, one copy per pane, with
  `props().pane` and `props().terminal`. It reads its live facts from
  `panes()` (title, folder, branch, agent status, focused, zoomed, scroll)
  and its buttons run pane commands with that pane (`pane.split`, `pane.zoom`,
  `pane.close`). `scroll` is `{ total, offset, len, from_bottom }` for a
  terminal pane's history viewport (`from_bottom` is 0 at the end; `scroll`
  is null on the alternate screen). Reads get current numbers. Mods refresh
  only on transitions between the end, history, and the alternate screen;
  scrolling and output within one of those states do not refresh them just
  because the numbers changed. Set `"program_background": true` on a header to
  paint the program's resolved solid background under the mod on the
  alternate screen. This works on square tab panes and panes using
  `pane.corners` with a square underlying frame. The mod can choose contrasting text with
  `panes().find(p => p.pane === props().pane)?.program_background`, a live
  `#rrggbb` color including the pane's veil. It is null when the header did
  not opt in or the pane uses its usual fill. The header uses a program-set
  default color only when default-background cells are the color that covers
  the screen under the `terminal_padding` rule and the terminal is opaque.
  On a mixed screen where no color wins, `program_background` is null.
  Keep an opted-in header mod's content inside its header row.
  The mod's own background still draws over the app's fill. `position`: `top` or
  `bottom`; `reveal: "hover"` shows it only while the pointer is on the pane,
  drawn over the terminal so the terminal never resizes (over a browser pane it is
  drawn beside the page, as with `always`) <!-- FORK(browser) -->. The shipped `pane`
  mod keeps its divider on the terminal-facing edge and reads the frame
  position from `layout()`.
- `lone: true` frames a tab's only pane too (default: only when split).
  Set `"focus_lone": false` in the pane frame to keep the regular border
  when the tab has one pane or a pane is zoomed. The header and the rest
  of the frame still show. By default the focus line shows whenever a
  framed pane has the keyboard.
- Each layout has its own, so one can stay bare while another makes
  every pane a card.

### Floating blocks

```json
"floating": [ { "id": "board", "content": { "mod": "board" }, "edge": "left", "align": "center", "peek": 52 } ]
```

A floating block sits over its node, `edge` (`top`, `right`, `bottom`,
`left`) and `align` along it (`start`, `center`, `end`), 12 px in. It sizes
to its content (render nothing to hide it). Drag it anywhere except on
selectable text and inputs. Let those handle their own drags by letting
mouse-down propagate. On release the block springs to the nearest edge
and third, and Herdr saves the new spot. Clicks and hovers on it never reach what's underneath. As in a
block, an input clicked in it keeps the keyboard; after a drag the
keyboard goes back to the pane.

`peek` (side edges only) makes it a drawer: only that many px next to the
edge show until it's hovered, then the rest slides out; it slides back a
moment after the pointer leaves. The mod draws one full layout and never
changes it on hover (that's what keeps it smooth): put what should peek
(status, icons) on the edge side of each row.

Herdr draws the frame around a floating mod (theme background, border,
rounded corners, shadow; accent border while dragged), like a dialog's,
with 5 px above and below. The mod draws only its content, no panel: on a
side, rows can run edge to edge. It reads `placement()`:
`{ edge, align, vertical, hovered, dragging }`. Lay out vertically when
`vertical` (left/right edges), horizontally otherwise; on the right edge,
mirror rows so their edge side is on the right.

A small layout using the retained sidebar and tab mods:

```json
{ "id": "root", "type": "row", "divider": { "width": 1, "color": "border" },
  "children": [
    { "id": "sidebar", "type": "column", "size": { "px": 240 }, "min": 40, "max": 480,
      "divider": { "width": 1, "color": "border" },
      "children": [
        { "id": "spaces", "type": "block", "content": { "mod": "spaces" } },
        { "id": "agents", "type": "block", "content": { "mod": "agents" } } ] },
    { "id": "work", "type": "column",
      "children": [
        { "id": "tabs", "type": "block", "size": { "px": 30 }, "content": { "mod": "tabs" } },
        { "id": "main", "type": "block", "content": { "tab": "active",
          "pane": { "gap": 6, "radius": 6, "border": { "width": 1, "color": "border" },
                    "focus": { "width": 1, "color": "accent" } } } } ] } ] }
```

Sidebar on the right: swap the two children of `root`. No sidebar: set
`"hidden": true` on `sidebar` (the user can toggle it: `ctrl-shift-b`).
Narrower than 160px, the sidebar mods draw a compact rail; folding resizes
`sidebar` to 44 (76 on macOS, room for the traffic lights). On macOS,
the tabs also leave room for the window buttons when the sidebar is narrower.

### Layouts and mods other people made

People share layouts at herdr.dev/layouts and mods at herdr.dev/mods. Each
is a folder laid out like this home: a layout has `layouts/<name>.json` and
the `mods/<name>/` it needs; a mod is a piece for the person's own window,
so it has only `mods/<name>/` and maybe a `keys.json` with the keys it
expects. Both have a `RECIPE.md` (the brief to build it from scratch) and a
`preview.png`. The files are one build of the recipe. Asked to add one
(`herdr.dev/layouts/<owner>/<name>`, `herdr.dev/mods/<owner>/<name>`, or a
folder on GitHub):

1. Read the recipe and every file before writing anything. Before adding,
   tell the person if a mod reaches the network, runs programs (`exec`,
   `hc`) or reads files outside its own folder.
2. Copy the layout file to `layouts/` and each mod folder to `mods/`. Leave
   the recipe and preview out. Never overwrite: if a name is taken (yours
   or Herdr's), rename the new one: its file or folder, the `mod` names in
   the layout, and the mod's own `mods/<name>/` paths.
3. Fit it to this setup only where its assumptions don't hold (a missing
   program, a name clash) or the person asks. If the files don't work on
   this version, or the person wants it different, build it from the
   recipe instead.
4. A mod's `keys.json`: merge it into the person's. Add its sections and
   keys, and ask before replacing a key they already use.
5. `herdr-app check` each mod; for a layout, then `layout.switch {name}`.
   The person's own layout stays as it was; `ctrl-shift-l` switches back,
   and deleting the files removes it.

To share one: put that folder in a public GitHub repo (one folder each if
there are several), write its `RECIPE.md`, save a screenshot of it as
`preview.png` and add the repo topic `herdr-layout` for a layout or
`herdr-mod` for a mod. It shows up at herdr.dev/layouts or herdr.dev/mods
within the hour.

A `RECIPE.md` is a brief: another agent with an empty folder builds the
layout or mod from it. Write it from the real files, in this order:

1. `# Name`, one paragraph of what the person sees, `![Name](preview.png)`.
2. **What you see:** the regions top to bottom or left to right, their
   sizes, colors and type; what each one shows.
3. **How it behaves:** every agent status (working, blocked, done, idle)
   and how it looks; what clicks, keys and hovers do; what moves.
4. **Built from:** the layout's node tree and blocks, each mod and its
   `props` roles, the shipped mods it uses, the `herdr` functions and
   commands it calls, any programs it runs, its art.
5. **Watch out:** what tripped the build up and what a fresh build would
   get wrong; limits (sizes, counts); controls that do nothing yet; what
   it assumes about the setup.
6. **Done when:** checks that prove a build works, each one something the
   build really does.

The person and what they see come first; code only in Built from and
Watch out. Exact over vague (`#ab7748`, 29px, `agent.focus`), and nothing
the build doesn't do.

## Keys: `keys.json`

On upgrade, an untouched keys file from an earlier release gets the current
shortcuts. Any edit, even whitespace, keeps the entire file as yours; new default
shortcuts must then be added by hand.

```json
{
  "global":   { "ctrl-shift-t": "tab.new", "ctrl-shift-o": "pane.split:right", "alt-1": "space.select:1" },
  "terminal": { "ctrl-shift-c": "terminal.copy", "ctrl-left": "send:\u001bb", "ctrl-1": "terminal" },
  "layout:terminals": { "ctrl-shift-pagedown": "space.next", "ctrl-shift-pageup": "space.prev" },
  "mod:editor": { "ctrl-s": "editor.save" }
}
```

- Sections: `global`, `layout:<name>` (while `layouts/<name>.json` shows),
  `terminal` (a terminal has focus), `mod:<name>`, `browser` (a browser pane's page has
  the keyboard, macOS: `cmd-=`/`cmd--`/`cmd-0` zoom the page; `terminal` there gives
  the page the key). The more specific section wins: `layout:terminals` over `global`,
  `terminal` and `browser` over both. <!-- FORK(browser) -->
  Keys bound to `terminal.copy` and `terminal.paste` in `terminal` also copy
  and paste in text fields and copy selected mod text unless a `global`,
  `layout:` or `mod:` binding uses the same key.
- An action is a command (`name`, or `name:value`: the value fills the
  command's first argument), `send:<text>` (types into the terminal),
  `<mod>.<command>` (delivered to that mod's `nextCommand()`), or `terminal`
  (the program gets the key).
- Named, typed command arguments use an object instead of a string:
  `"ctrl-shift-r": {"command": "layout.resize", "args": {"id": "sidebar", "px": 240}}`.
  `command` names an app command; `args` is an object (optional, defaults to `{}`).
  It can pass several arguments, numbers, booleans, arrays or nested objects.
  String actions keep their literal first-argument shorthand, including numeric
  indexes. `agent.select:2` selects the second agent in navigation order.
  `space.new:{work}` names a space `{work}`, and `space.new:{}` names it `{}`.
  Invalid binding objects or rejected arguments show an error toast when pressed;
  the key does not go to the terminal program.
- Plain ctrl+letters go to the program unless bound. Programs rely on
  ctrl+c, ctrl+d, ctrl+l, ctrl+r, ctrl+w, ctrl+a, ctrl+e, ctrl+u, ctrl+k,
  ctrl+z and ctrl+[ (Escape); ctrl+alt is AltGr on Windows; option+digits
  and letters type characters on many Mac keyboards (`[`, `@`). Don't pick
  these on your own. If the person asks for one, bind it and tell them what
  it takes from typing.
- Windows AltGr and dead-key compositions type text in terminals. macOS
  dead keys compose accents through native text input; Option keeps its
  keyboard-layout characters rather than acting as Alt.
- On macOS, shifted punctuation shortcuts accept both spellings from the
  current layout: `cmd-shift-]` and `cmd-}` match the same US-layout keypress.
  Existing `keys.json` files don't need to change.
- The macOS menu bar runs the same commands and shows the key that keys.json
  binds to each (string actions only). Rebinding updates the menus live.
- Terminal keys honor the program's negotiated Kitty mode, including on Windows.
- Windows terminal Escape stays separate from the following key.
- Search: `ctrl-shift-f` (Cmd-F on macOS) opens a find bar inside the focused terminal;
  Enter/Shift-Enter moves through matches and Escape closes it while the find field
  has focus. Clicking the terminal puts typing, including Escape, back in the program;
  the bar and its matches stay.
  Each terminal keeps its own query, and reopening selects it so typing replaces it. Search covers the screen and scrollback without replacing text selection.

## Commands

The one way to change anything; keys, mods (`run(name, args)`), menus and
you use the same list. `herdr-app commands` prints every one with its arguments
(which are required) and what it does. Unknown argument names are errors and list
valid names; they never fall back to the current target. For example, closing a
space uses `herdr-app do space.close --id <id> --confirmed true`, not `--space`.
Target IDs (`id`, `pane`, `space`, `terminal`) must be strings. Other non-null
types are rejected before a current-target default applies; null means omitted.
The main ones:

- Spaces: `space.new {name?, folder?, tab?, argv?, task?, machine?, focus?}`
  (machine: another machine from `hc machine ls`; omitted: the focused space's
  machine for keys and clicks, this computer for scripts; `""`: this computer.
  The space lives there, its tabs and splits stay there, and `spaces()` gives
  each space's `machine`, null here. Without folder, its terminals start in
  the focused terminal's folder when that terminal is on the same machine,
  else in that machine's home),
  `space.close {id?, confirmed?}`, `space.rename {id?, name}` ("": Herdr's name again),
  `space.move {id, index}`, `space.select {index | id}`, `space.next`, `space.prev`.
  With no `argv`, the target core chooses that machine's default shell (PowerShell 7 when available on Windows).
- Tabs: `tab.new {name?, space?, folder?, argv?, task?, focus?}` (argv: an
  agent to run, task: its first message). Agents run in your interactive
  shell (including fish), which stays open after the agent exits. A terminal
  that exits with a nonzero code within two seconds of launch shows an error
  toast with its exit code and last output lines. Or `tab.new {name?, space?, mod,
  props?, focus?}` for a tab whose only pane is a mod (a file, a board; split a shell
  in beside it like any tab), `tab.close {id?, confirmed?, quiet?}` (closing the last tab
  closes its space and asks first unless confirmed),
  `tab.rename {id?, name}` ("": its number again), `tab.move {id?, index | by}` (by: places left (-) or right (+), skipping settled tabs as `tab.next` does, wrapping),
  `tab.move_to_space {space, id?, index?}` (to another space on the same machine, last by default; a space's last tab takes the space away, its terminals still running), `space.merge {into, id?}` (every tab, in order, to the end of `into`) <!-- FORK(spaces) -->,
  `tab.select {index | id}`, `tab.next`, `tab.prev`,
  `tab.settle {id?}`, `tab.unsettle {id?}` (index, next and prev
  skip settled tabs, and so does the tab shown when the shown one closes).
- New spaces and tabs are shown at once, unless the person moved to another
  space, tab, or pane while the launch started (use the returned ids rather than
  assuming focus). `focus: false` on `space.new` or
  `tab.new` keeps the shown space and the target space's selected tab (with no
  space shown, the new space is shown), for work the person looks at later;
  such tabs go last in their space, in the order made. `focus` is a boolean.
- Panes: `pane.split {direction: "right" | "down", pane?, argv? | mod?, props?}` (a new
  terminal, or a mod pane), `pane.close {pane?}`,
  `pane.zoom {pane?}`, `pane.stop` (stops what the focused pane is doing: a run with a
  Stop button, or a Chat's agent, which also denies what it asked for; never a terminal; refused on the control socket), <!-- FORK(astrolabe-actions) -->
  `pane.menu {copy, items, token?, row?}` (the app's right-click menu for a row of a mod's
  pane; use it through `rowkeys.js`; refused on the control socket), <!-- FORK(text-menu) -->
  `pane.focus {pane | terminal}`, `pane.go {direction}`,
  `pane.swap {pane?, direction | target}`, `pane.rename {pane?, name}` ("": unnamed
  again; `panes()[i].name`, kept with its tab), `pane.resize {direction, pane?, px?}` (moves
  the nearest border along that axis by px, default 40, as a drag would; a keyboard
  resize mode is a mod that runs it on h/j/k/l).
  `pane.zoom` also makes the pane its tab's focused one (the tab isn't
  selected); on the zoomed pane it unzooms and focus stays. A tab with one
  pane doesn't zoom, and a zoom ends when its tab is back to one pane.
  `pane.go` prefers the most recently focused pane along the nearest edge in that
  direction; unvisited panes fall back to overlap, then top/left layout order.
  `pane.go` also reaches visible mods whose `mod.json` says `"focusable": true`, and
  starts from that mod while it holds the keyboard.
  `pane.swap {direction}` uses geometry only. Focus history lasts until the window closes.
  `pane.swap {target}` trades the places of `pane` (default: the focused one) and
  `target`, another pane of the same tab; give `direction` or `target`, not both.
  A swap moves panes, not focus: the focused pane stays focused in its new place.
  `pane.focus {terminal}` prefers the first visible layout terminal block showing that
  address, then its model pane. Clicking a terminal block focuses it too.
  While a layout terminal block is focused, implicit split/close/zoom/go/swap and
  `terminal.show` fail, as do `terminal.open`/`terminal.keep` with place right/down.
  They never act on the terminal's source pane. An explicit `pane` still targets that
  model pane; composition edits belong to the mod (edit its layout instead).
  Closing panes, tabs or spaces ends the terminals in them. Core ends dependent
  children and keeps children started with `--outlive-parent` running.
  On cores older than 0.1.13, Herdr ends hidden children too, stopping at
  children with a pane or `herdr.space` label.
- Terminals: `terminal.open {argv?, folder?, place?, name?}` (`folder` sets the
  starting directory for tabs and right/down splits, with or without `argv`),
  `terminal.kill {terminal}` (ends the sub-agent tree, stopping at children with a
  pane or `herdr.space` label; core still applies parent-lifetime rules),
  `terminal.keep {terminal, place?}`, `terminal.park {terminal}`,
  `terminal.peek {terminal}` (peek over the tab, with keep-as-tab and close),
  `terminal.show {terminal?, pane?}`, `terminal.search {terminal?}` (screen and scrollback;
  find bar state stays with that terminal), `terminal.put_path {path, pane, on?}` (types a file's path,
  or a list of them, at the prompt, quoted, without Enter, or in a Chat pane's message as mentions; refused on the control socket), <!-- FORK(text-menu) -->
  `terminal.select_all {terminal?}` (selects the whole
  screen and scrollback for copying; only the alternate screen in vim and similar apps;
  Cmd+A on macOS, no default on Linux/Windows), `terminal.copy {terminal?}`, `terminal.paste {terminal?}` (copied
  files, such as Finder's or a clipboard manager's image, as if dropped; an image
  alone as `terminal.paste_image` pastes it), `terminal.paste_image` (Ctrl+V: an
  image, into a terminal on another machine: copied there, its path pasted; on
  Windows, clipboard text is pasted; otherwise Ctrl+V goes to the program, which
  reads the clipboard itself). TIFF and BMP clipboard
  images are converted to PNG before sending,
  `terminal.send_key {keys, terminal?}` (one key in keys.json syntax, defaulting to
  the focused terminal; requires an attached view and uses the terminal's current
  keyboard mode and typing connection),
  `terminal.right_click {to: "program" | "menu", terminal?}` (where right-clicks go
  when the program takes the mouse; kept as its label `herdr.right-click=program`;
  Shift+right-click is always Herdr's menu),
  `terminal.scroll {lines | pages | to: "top" | "bottom", terminal?}` (moves Herdr's view of the
  history, not the program: negative lines or pages go up, toward history; pages may be
  fractional, one page is the terminal's rows; on the alternate screen, such as vim or less,
  there is no history, so nothing moves),
  `terminal.select {terminal?, at?: {row, col} | "cursor", to?: {row, col}, mode?: "cell" | "word" | "line"}`
  replaces the selection, starting at the program's cursor by default.
  With `to`, the view follows the exact moving end. Line mode with `to` covers whole screen
  rows, including blank and soft-wrapped rows. Without `to`, word and line still act like
  double and triple click.
  `terminal.adjust_selection {terminal?, direction}` (left, right, up, down, page_up, page_down,
  home, end, line_start, line_end; moves the selection's end and follows it in the view;
  fails with no selection), `terminal.clear_selection {terminal?}`.
  These default to the focused terminal, like scroll, and add no default keys or copy mode.
  `terminal.copy` copies the focused terminal's selection. `terminals()` and `focused()` expose
  `selection: {start: {row, col}, end: {row, col}} | null` when the selection changes.
  Start at the cursor with `terminal.select`; use `selection.end` as a copy-mode cursor.
  Cells are zero-based; rows count from the oldest retained history through the active screen,
  so output doesn't move an existing position unless history is pruned or reflowed.
  Selection endpoints are inclusive: start is the anchor, end is the moving end, even when reversed.
  Selection is null when absent or when no terminal view is attached.
  `terminal.pin {terminal, pinned}` (pins an agent to the top of the agent lists;
  kept on the terminal as `herdr.pinned`, so every Herdr client shows it, and
  gone when the terminal ends; read it as `agents()` `pinned`). Copy, paste, paste-image and implicit
  right-click targeting follow keyboard focus, including peek and floating terminals;
  with no terminal holding keyboard focus, they use the focused pane or block.
  Dragging a text selection past the terminal's top or bottom scrolls while held;
  releasing stops it. Programs that track the mouse still get their mouse events
  (hold Shift to select text instead). A drag stays with the terminal where it
  started, including its release outside the pane; other panes don't receive it.
  Shift+click with a selection moves its end to the clicked cell, keeping its start.
  Alt+drag (Option on macOS) selects a rectangle: the same columns on every row,
  copied one row per line; in programs that track the mouse, Shift+Alt+drag.
  Terminals display Kitty graphics, including Unicode placeholder images used by
  programs such as yazi; partial images and scrolling follow the placeholder cells.
<!-- FORK(browser): every browser command, in one block (cargo test checks each is named). -->
- Browsers (macOS builds with the `browser` feature; elsewhere a placeholder):
  `browser.open {url, place?, pane?, profile?, chrome?}` (place `"right"` default, `"down"`, `"tab"`;
  chrome `"full"`; `"none"` (chromeless) is refused until a shipped surface needs it, and always with the person profile, and a saved block asking for it opens with full chrome;
  says `{browser, pane}`), `browser.open_link {url}` (a web link where the person's rules say, a browser pane or their web browser: `browser.links` below), `browser.navigate {browser, url, quiet?}`, `browser.back {browser}`,
  `browser.forward {browser}`, `browser.reload {browser}`, `browser.close {browser}`,
  `browser.switch_profile {profile, browser?, beside?}`, `browser.new_profile {name, browser?}` (the page's address in another of the person's `browser.profiles`, or `"person"` for Personal: a new browser id, the old page kept 8 seconds for `browser.undo_profile {browser?}`, or kept for good with `beside: true`; `new_profile` adds the profile first; WebKit on macOS 14+; all three, and `browser.open` with a named profile, are refused on the control socket: which account a page uses is the person's choice),
  `browser.rename_profile {profile, name}`, `browser.sign_out_profile {profile}`, `browser.delete_profile {profile}`, `browser.count_profile_data` (Settings > Browser: a profile's name, all its website data removed for good, the profile and its pages gone for good, and the site counts shared as `browser.profile_data`; they ask nothing, and the control socket is refused),
  `browser.page_new {url?, pane?, browser?, focus?}` (another page in a browser pane, beside the one on screen; not in an agent-profile pane; from the control socket not beside a page in a named profile, nor `page_reopen` of one), `browser.page_show {browser}`, `browser.page_close {browser}`, `browser.page_reopen {pane?, closed?}` (the page last closed there, or the one that had id `closed`), `browser.page_move {browser, index}`, `browser.page_to_tab {browser, focus?}` (to a tab of its own), `browser.page_next {by?, pane?}` (a pane's `pages` in `panes()` list them; after a restart only the page on screen opens, the others when shown; a link to a new tab opens this way too; on macOS, while a page has the keyboard, `cmd-t`, `cmd-w`, `cmd-shift-t` and `ctrl-tab` act on pages, and `cmd-w` on a pane's only page closes its tab as elsewhere),
  `browser.open_external {browser?}` (the page in the default web browser; http and https only),
  `browser.copy_url` (the focused browser's whole page address to the clipboard; only from its key, `cmd-shift-c` while a page has the keyboard, or the palette; the control socket and another mod's plain `run()` are refused, a guard against accidents, not against a mod that replaces a shared builtin: `docs/browser-prototype.md`, the copy's R3),
  `browser.agent_browser_setup` (adds Herdr's provider to `~/.agent-browser/config.json`; a terminal
  older than this Herdr then runs `agent-browser -p herdr --session herdr-$HC_TERMINAL_ID …`),
  `browser.devtools {browser, open?, quiet?}`, `browser.zoom {step?: "in"|"out"|"reset", level?: 25-500,
  browser?}` (percent, Chromium's steps; kept per host on CEF, per pane on WebKit), `browser.viewport {preset?: "phone"|"tablet"|"fit",
  width?, height?, mobile?, browser?}` (responsive size; zoom and viewport default to the focused
  browser; an agent's own Emulation override replaces it, last one wins), `browser.find {pane?, browser?, query?, backwards?, case_sensitive?, clear?}` (native find-in-page on WebKit; opens the inline `Cmd+F` find bar on person-profile panes when called with no `query` or `clear`, or searches/clears selection directly), `browser.extension_action {pane?, browser?, extension?}` (invoke a loaded WebExtension's toolbar action and open its native popover on a person-profile WebKit pane; refused on agent-profile panes), `browser.print {pane?, browser?}` (open the native macOS print dialog on a person-profile WebKit pane, bound to `Cmd+P`; refused on agent-profile panes and unsupported on CEF), `browser.markdown {pane?, browser?, scope?: "main"|"page"|"selection", to?: "copy"|"file"|"doc"|"agent", project?, grant?, shown?, quiet?}` (the page as markdown with title, address and date front matter on WebKit, with a toast: `copy`, the default, to the clipboard; `file` to a new file in `browser.clips_folder`; `doc` that file opened in the Doc pane; `agent` that file handed to a new agent in a projects.json project, with the menu row's `project`, `grant` and `shown`, refused on the control socket; `main`, the default scope, drops nav, footers and ads; `Cmd+Shift+M` copies, and the bar's markdown button opens a menu with all four; the control socket converts only agent-profile pages, a guard against accidents: a mod's `run()` counts as the person's). `quiet: true` on `browser.markdown`, `browser.devtools` or `browser.navigate` skips that action's success toast, for a batch run; errors, permission and agent-access prompts still show, and the control socket can't silence `browser.devtools` on a person-profile page. `herdr-app ls` and `browsers()` list them
  (with `zoom`, `viewport` and `profile_id`, a named profile's id);
  a pane's `browser` names its page. Click a page to type in it; global keys still work.
  Pages are http, https or about:blank. `profile: "agent"` opens a separate
  agent profile (persistent on macOS 14+ WebKit when `browser.persistent_agent_profile`
  is true, isolated from the person's profile). In `settings.json`, the `"browser"`
  object configures fork defaults: `agent_access` (`"auto"` default: agent-profile
  panes start with agent access on; `"click"`: one-click header toggle; `"confirm"`:
  macOS dialog), `agent_strip` (`false` default: hides the global bottom strip),
  `persistent_agent_profile` (`true` default), `block_trackers` (`true` default:
  blocks third-party trackers via WebKit content rules), `keep_sign_ins` (`true`
  default: on WebKit, cookies without an expiry date come back after a restart), and `extensions` (list of
  `{path, native_origin?}` unpacked WebExtension directories loaded on person-profile
  WebKit panes alongside `~/.config/herdr/extensions/*/`), and `clips_folder` (where
  `browser.markdown` saves pages: absolute or `~/…`, default `~/Documents/Clips`), `profiles` (the person's named
  profiles, each with its own logins: `{id, name}`, `id` a uuid that names its WebKit store and never changes, `name` up to
  24 characters; Personal is the default store and isn't listed), and `links` (Settings > Browser: where web links from local
  terminals open: `enabled` (`true` default: links clicked), `programs` (`true` default: links a program opens through
  `$BROWSER`, which new terminals get; `herdr-app open-url <url>` is what it runs), `inside` and `outside` (lists of `host`,
  `*.host` or `host/path`; `outside` wins; a list replaces the default one), `other` (`"web"` default or `"astrolabe"`: hosts
  on neither list), `where` (`"space"` default: a page in the space's open browser, else right of the terminal; `"right"`; `"tab"`)).
  The astrolabe layout's `link_handlers` name the mod that applies them, `browser-links`; another layout opts in the same way. An agent-profile
  browser needs an id shaped like Herdr's (`b` and 1-9 digits): a layout block with another id
  doesn't open. Only the shape is checked; any such id opens.
  `browser.agent_access {browser, on: false}` turns it off; the control socket and mods
  never turn it on (a `dev-agent-access` test build, which says so in the pane, also takes
  the socket). The header is a status marker only.
- Agents: `agent.next`, `agent.prev`, `agent.select {index}`, `agent.focus {terminal}`,
  `agent.dismiss {terminal, undo?}` (puts away an error or attention note: it leaves Needs you for Idle; approvals and questions are refused. `terminal` may name several, with commas between; `undo: true` brings back what was put away last). <!-- FORK(attention) -->
- Layout: `layout.switch {name?}`, `layout.toggle {id}`, `layout.show {id}`, `layout.hide {id}`,
  `layout.resize {id, px | weight}`, `layout.select {stack, child}`, `layout.set {layout}`
  (personal tree edits; on shipped layouts only click/look fields change),
  `layout.reset {name?}` (reset a shipped layout and its clicks),
  `layout.clone {name, as?}` (duplicate, then switch; default `<name>-copy`).
- App: `mod.clone {name, as?}` (duplicate; default `<name>-copy`), `mod.open {name, props?}` (`props` add to its mod.json props; again: closes it), `overlay.close {id?}`, `app.help` (again: closes it), `app.palette` (again: closes it), `app.settings {section?}` (open or raise the movable Settings window and optionally select a section)
  (sections: `look`, `fonts`, `spacing`, `terminal`, `tabs`, `machines`, `alerts`, `browser`, `updates`, and `privacy`; Machines lists, updates, renames and removes ssh machines; settings edit the same files you do). <!-- FORK(browser-links): browser --> <!-- FORK(custom-look): fonts to tabs -->
  `app.check_updates` (check on demand, including when automatic checks are off), `app.download_update` (stage a release reported by `updates().app.available`), `app.update_core` (a newer herdr-core of this generation, terminals kept;
  never one a package manager owns), `app.welcome`, `app.whats_new`, `app.feedback {message?, from?}` (from `"person"` or `"agent"`; opens a review window, where the person can paste up to 3 screenshots; never sends until the person clicks Send), `app.reset`,
  `app.theme {name}`, `app.zoom_in`, `app.zoom_out`, `app.zoom_reset`,
  `app.update` (restart into a downloaded update),
  `app.restart` (save layout documents and restart without requiring an update;
  terminals keep running).
  Add a machine opens Your herd by default. Sign in to start a herd, paste an
  invite to join one, or create a one-time QR and join command for another
  device. Closing an open invite cancels its code. The Over SSH tab lists all
  named ssh-config hosts in a scrollable list. Machines
  that need a password, a new host key or herdr-core installed show what to run
  in your own terminal; the picker updates once it is added. Other machines are
  added quietly. Update remote cores older than 0.1.13 from Settings → Your herd so children started there end with their parent by default.
  If a Linux server reports that programs stop at logout, its
  added card warns that agents stop when you disconnect and offers the administrator's
  `sudo loginctl enable-linger -- <user>` command with Copy. A warning mark in
  Settings > Your herd and the sidebar opens that card; it clears automatically
  after the administrator enables lingering. Older cores show no warning.
  Login guidance includes Copy. A machine that needs a login shows
  `hc machine login <name>` with Copy in Settings > Your herd, its sidebar group,
  the welcome screen and the failed New space toast. If a remote machine was rebuilt
  or replaced and a different core answers there, its sidebar offers Connect:
  explicitly forget the old identity and pair again with the same name and target.
  Other unreachable machines don't offer this. A failed pairing stays retryable
  until its core connects again under any name, or its × dismisses it. On the astrolabe
  layout, which has no spaces list, the footer's machines menu shows each machine's state,
  the login command with Copy, and Connect. <!-- FORK(astrolabe) -->
  Settings > Your herd keeps the section id "machines". It shows herd status,
  machines, and outbound-only members under Other devices. Those devices stay
  out of the sidebar and machine pickers. When an SSH entry shadows a herd
  member, Switch to herd removes only the SSH entry.
- Window: `window.minimize`, `window.maximize` (or back), `window.close`.
- macOS: `app.quit`, `app.hide`, `app.hide_others`, `app.show_all`.

When the user runs a command without a required name (a key, a click), Herdr
asks them. **You never get a dialog**: pass every required argument, or the
command says what's missing.

From a shell:

```sh
herdr-app do tab.new --name "fix login" --argv '["claude"]' --task "look at the login bug"
herdr-app do pane.split:right
herdr-app ls          # spaces, their tabs and terminals (sub-agents under their parent); held spaces and tabs under `held` (fork)
herdr-app status      # what's on screen: layout, focus, overlays, zoom, errors from files and mods
herdr-app commands    # every command and its arguments
```

`herdr-app do` prints what the command made (`{ "space", "tab",
"terminal" }`, `{ "pane", "terminal" }`) or `{ "error": "..." }` and exits 1.

<!-- FORK(approval): the approval command, in one block. -->
`herdr-app approval show <terminal>` prints the numbered menu a blocked agent
shows (a permission prompt or a question) with a token for that exact prompt;
`herdr-app approval answer <terminal> <number|deny> --token <token>
[--wait <secs>]` presses that option's key only while the agent still shows
it. On a permission prompt, or a menu whose program reports no kind, it
only presses the plain deny: approving is the person's, in the pane or on
the Astrolabe card. Answer only prompts you have read and were
asked to answer.

## The person: `settings.json`

What's about the user, never a look:

```json
{ "zoom": 1, "sounds": { "enabled": true } }
```

- `layouts` holds choices made in Settings, under
  `layouts.<layout name>.<option key>`. A chosen value is saved even if it
  equals the declared default. Unknown keys and outdated values stay in
  the file. Missing or invalid choices use the layout’s declared defaults.
  Updating, resetting or re-syncing the layout keeps these settings.
- `zoom` scales the whole app: terminals, mods, the layout's px sizes
  (0.5 to 3; the zoom keys change it). Write sizes as designed at zoom 1.
- `sounds`: `{ "enabled": true, "done": "<file>", "blocked": "<file>" }`.
  When an agent needs the person, or finishes while they aren't looking at
  it, Herdr plays a sound and (unless they're looking) posts a notification
  that goes there when clicked. `done` / `blocked` replace the bundled MP3s
  (path absolute or relative to `~/.config/herdr-app`). Changes apply live,
  including the Play buttons in Settings > Alerts.
- `hold_close_s`: seconds a closed space or tab is held before its terminals end (default 600, clamped to 0-1800; 0: end them at once). See Undo for closing a space or tab below. <!-- FORK(held-close) -->
- `notifications`: `"in_app"` (default) shows app and agent notifications as
  toasts. `"system"` sends them to the OS. Change this live in Settings > Alerts.
- `core`: the herdr-core binary to use, when it isn't where Herdr looks
  (PATH, the login shell's PATH, `~/.local/bin`, Homebrew, mise, Nix,
  cargo). Read at start.
- `wsl`: Windows only. Choose the distro for **This computer** in Settings → Your herd,
  then Restart (or run `app.restart`). The app and `appHome()` stay on Windows.
  Setup can install `hc` in the distro or continue without WSL. Herdr keeps the
  distro running after the window closes and releases it when you switch environments.
- `worktrees`: `{ "directory": "~/Developer/worktrees" }` sets where the shipped
  New worktree dialog creates checkouts: `<directory>/<repo>/<branch>` (branch
  slashes become dashes). Default: `~/.herdr/worktrees`. Use an absolute path or
  `~` / `~/...`; Windows paths work too. The setting lives in this app's
  settings.json; the path and `~` refer to the space's machine, including remote
  spaces. Read when New worktree opens; existing checkouts are not moved, and
  Open / Remove worktree still use Git's checkout list. No mod clones needed.
  The app does not read the TUI's config.toml; set its `[worktrees] directory`
  to the same place if both should create checkouts together.
- `terminal_line_height` (default 1, 0.8..2), `terminal_cell_width`
  (default 1, 0.8..2) and `terminal_scroll_speed` (default 1, 0.1..5):
  terminal row height, column width and wheel/trackpad speed, used where the
  layout leaves them unset.
- `font`, `font_size`, `font_weight`, `font_weight_bold`, `ui_font`: used where
  the layout doesn't set its own. Herdr (main) leaves these unset. Bigger panels: `zoom`.
<!-- FORK(custom-look): sizes and the title font, read by src/fork/custom_look.rs -->
- `look`: what the person tuned in Settings → Fonts and Spacing. All live, all optional:
  `title_font` (default `"Marcellus"`; Home, Usage and document titles),
  `title_size` (px of a screen's headline, default 42, 28..60; other titles keep their share of it),
  `text_size` (percent, default 100, 85..130; all text in panels, not terminals; `zoom` still
  changes everything), `chat_text_size` (px, default 15, 12..22),
  `rows` (`"compact"`, `"normal"`, `"roomy"`: rows in the sidebar and the fork's lists),
  `corners` (`"square"`, `"normal"`, `"round"`: panels, cards and buttons),
  `terminal_margin` (px beside a terminal's text, 0..32; over and under it moves by
  as much; unset, the layout's `terminal_padding`), `motion` (`"system"`, `"full"`, `"reduced"`),
  `background` (`"starry"`, `"plain"`: the sky on Home and Usage, for a theme that has one).
  A color picked in Settings → Look goes into `themes/<name>-custom.json`, a copy of the
  theme, which the layout then uses.
  Mods write the designed sizes and corners and need nothing for this. A row's
  height is its mod's to scale: `h(tall(30))`, with `tall` from `tokens.js`, or
  `30 * (shared("look.rows") ?? 1)`. To draw in the title font, a mod
  uses `font_family("Astrolabe Title")`, a name that stands for the person's pick.
  To use a font file that isn't installed, put it in the home's `fonts/`, or
  call `addFont(path)` from a mod, which copies it there and loads it at once.
<!-- /FORK(custom-look) -->
- `font_ligatures`: programming ligatures are off by default; set `true` to
  enable them in terminal fonts such as JetBrains Mono and Fira Code. The cursor
  and background changes (including selections) break ligatures so individual cells stay clear.
- `terminal_rtl` reorders right-to-left text in terminal panes. Off by default.
  Programs that already reorder RTL text, such as terminal Emacs, will show it
  reversed. RTL columns separated by spaces can swap, and some Arabic letters
  may stay disconnected.
- `theme`: a theme name or `{light, dark}`; used where the layout sets none.
  The theme picker overrides any layout and stays on that layout.
- `colors`: theme color overrides (`{"accent":"#ff8800"}`), with the same
  precedence as fonts.
- `appearance`: `"light"` or `"dark"` always; absent, the system's. A layout
  with a light and a dark theme shows the matching one.
- `updates`: `"auto"` (default) checks hourly, downloads and stages app updates,
  and installs them on quit, on Restart to update, or on the next launch after
  a crash. The first launch after the swap updates herdr-core within the same
  generation and keeps its terminals running. `"notify"` checks hourly and
  offers Download when an app update is available. `"off"` checks only on
  Check now or `app.check_updates`. In both modes, choose Download and then Restart
  to update. Core updates are manual. A nonempty `HERDR_APP_NO_UPDATE` value
  other than `0` or `false` overrides the setting and disables in-app updates.
  On macOS, Finder and Dock launches don’t inherit shell environment variables.
  Set `"updates": "off"` in `settings.json` for GUI installs, including Homebrew casks.
  Package-managed cores stay with their package manager; Settings shows available releases.
  A core update error can be dismissed with its × or `overlay.close {id:"core-update-error"}`
  until the error changes or the update recovers.
  Settings → Updates keeps app and core actions together;
  its What's new button opens the waiting update's release range, or this
  version's notes, in the What's new window. Reading never clears the waiting-update dot.
  Rare spotlight releases open What’s new after restart, once; otherwise a
  quiet Updated pill lasts for that launch. A layout whose `update_line` switch is on (astrolabe)
  says "Updated to" at the foot of its sidebar instead (shared `fork.updated`, `{version}`, set once a
  launch and cleared by its What's new), and "<version> is ready · Quit to update" there in place of the
  Restart pill while a downloaded update waits (shared `fork.update_ready`; Quit to update runs `app.update`).
  Its foot's Settings tooltip names the running build (shared `fork.build`, `{version, sha, latest}`). <!-- FORK(update-line) --> A build from source never updates.
  Curated notes come from the bundled root `CHANGELOG.md`; remote notes and
  media are optional. `update-notes.json` records the last successful app
  version and presented spotlights; `update-notes-cache.md` caches remote
  notes; `update-notes-media/` caches HTTPS images (including animated WebP clips),
  referenced below its item in the changelog as `![label](https://...)`.
  Each version uses `### New` with `- **Headline.** detail` highlights and
  `### Fixed` with short bullet items. Unsectioned bullets are plain items.
  Notes expose `items` with `headline`, `detail`, `fixed`, and cached `media`
  objects (`path`, pixel `width`, pixel `height`). Highlights use matching cards:
  edge-to-edge media at its original aspect ratio, then headline and detail.
  For local release-media previews only, launch with
  `HERDR_NOTES_MEDIA_DIR=/var/tmp/herdr-notes-media`: URLs under
  `https://media.herdr.dev/<version>/<scene>.webp` use that directory's
  `<version>/<scene>.webp` instead of downloading. Without the variable,
  media uses the normal HTTPS cache.
  Mods use `updates().notes` and `presentUpdateNotes([version])` only
  for spotlight entries actually shown expanded, not collapsed headlines.
  macOS releases require Apple Silicon; Intel Macs must build from source.
  Keep signed macOS bundles unchanged: don't edit their Info.plist or
  re-sign them. On launch, an installed macOS bundle creates or repairs its
  own `~/.local/bin/herdr-app` symlink, leaving personal files and other
  apps' links alone. Disk-image and translocated launches don't create it.
  Finder launches load the login shell's PATH, with the usual install
  folders as a fallback.
- `option_as_alt`: macOS only, `"auto"` (default), `"on"`, `"off"`, `"left"`, or `"right"`.
  Available in Settings → Terminal. <!-- FORK(custom-look) -->
  `"auto"` sends Option as Alt on US, US International, ABC and ABC-India;
  other layouts keep native Option text and dead keys. `"on"` enables terminal
  Alt shortcuts (including Option+E without composition); `"off"` keeps native
  Option input on every layout. `"left"` / `"right"` makes only that Option
  key act as Alt; the other types characters. Changes apply immediately, including layout
  switches. Linux and Windows are unchanged.
- `minimum_contrast`: terminal text contrast ratio, `1` (default) leaves
  program colors unchanged. Set it to `1.6` to enable the previous readability
  adjustment, or another number from `1` to `21`. Text below that ratio is
  replaced with near-white or near-black, whichever contrasts more with its
  background; this is a threshold, not a guaranteed resulting ratio.
  Box/block, Powerline and sprite glyph colors are never adjusted.
  Changes apply immediately, including text already on screen.
- `clipboard_write`: `false` blocks terminal programs from writing the local
  clipboard (default `true`, including remote terminals attached in this window).
  OSC 52 accepts base64 UTF-8 text up to 1 MiB: `c` writes the system clipboard,
  `p` writes Linux primary selection. `s` is ignored; cut buffers `0`–`7`
  are treated as the system clipboard.
  Clipboard reads (`?`) are never allowed.
- `copy_on_select`: copy a mouse selection to the clipboard on release (default
  `true`). Set `false` to leave the clipboard untouched while keeping the selection
  visible; `terminal.copy` (Cmd+C/Ctrl+Shift+C) still copies it. Where Linux
  supports PRIMARY, terminal selections set it independently of this setting
  and middle-click pastes it. On Wayland without PRIMARY support, middle-click
  pastes clipboard text. Middle-click pastes the clipboard on Windows and does
  nothing on macOS. Programs that capture the mouse still receive middle-clicks.
  Hold Shift while dragging in programs that capture the mouse.
- `pane_scrollbars`: `false` hides the scroll position thumb at a terminal
  pane's right edge (default `true`). It shows only when the pane has
  scrollback — never on the alternate screen (editors, pagers) — and
  drags to move through it.
- `telemetry`: `false` stops anonymous usage data and deletes what wasn't
  sent (on when absent; Settings → Privacy shows each report word for
  word, and `telemetry()` in mods). Once a day the app sends counts:
  version, OS, which known agents ran, how many spaces, tabs and
  terminals, which layouts, shipped mods and commands were used. Never
  terminal content, names of files, folders, spaces or the person's own
  mods; nothing from herdr-core. `DO_NOT_TRACK=1` or `HERDR_TELEMETRY=0`
  turns it off for one run. A build from source never sends.
  In Astrolabe none of this runs: it never collects or sends, whatever this
  field says, and `telemetry()` always answers `enabled: false`.
  <!-- FORK(no-telemetry) -->

## Programs: `programs.json`

Every pane, agent and terminal carries `program`: its name, icon and tile,
from one table, so every mod shows the same, and the app's own toasts
("Kiro finished") use the same names. An agent's own report wins;
else the program the terminal runs (an interpreter shows what it runs:
`node .../vite` is Vite, `npx vitest` is Vitest); shells are `shell`,
anything unlisted is `program` with a color of its own. The built-in table
has 124 programs (agents, editors, runtimes, tools, databases, infra);
`programs.json` here adds to it or changes entries field by field:

```json
{ "programs": {
    "lazygit": { "name": "Git", "tile": "#f05032" },
    "mytool": { "name": "My Tool", "icon": "my-icons/mytool.svg", "tint": true,
                "tile": "#334155", "color": "#ffffff", "match": ["mytool-dev"] } },
  "shells": ["xonsh"], "interpreters": ["pipx"] }
```

- `icon`: a path in the home folder. `tint: true` for a one-color glyph
  (drawn in `color` on a tile, or the text color), false for a picture.
- `match`: other process names (or agents' `app` names) for the entry.
- `run`: how to start it (`["agent"]` for Cursor), for agents people start
  from a menu: `knownAgents()` lists the entries with one, and whether this
  machine (or another) has them installed. For example, override
  `"claude": { "run": ["my-claude"] }` or add
  `"claude-alt": { "name": "Claude (alt)", "icon": "icons/claude.svg", "run": ["my-claude-alt"] }`
  inside `programs`. Use programs or shell functions, not aliases (the launcher
  does not expand them). On macOS both checks and the menu launcher load login profiles before
  running the agent and leaves an interactive login shell when it ends.
  Codex starts as `codex --no-daemon`: a shared Codex daemon would make later
  sessions use the first terminal's identity and stop with it.
  An explicit key still wins over another entry's `match`, so a personal
  `"python3": { "name": "…" }` keeps its name; only the generic `agent`
  fallback yields to a `match` (Cursor's process is `agent`).
  On remote Unix machines, both the installed-agent check and launcher load
  that user's login/interactive shell for sh, bash, zsh, dash, ksh and fish, so
  its PATH includes shell-configured tools. Other shells keep the sh launcher.
  Local Linux launches keep interactive non-login shells. Local and remote checks
  include functions in bash and zsh; fish checks find executables only. Installation
  checks are cached for up to a minute; changing the commands checks again.
  Invalid JSON is reported in `programs.error` (a valid file has no error).
- It follows what runs in the terminal now (lazygit, nvim), else what it
  started with.

## Mods: `mods/<name>/`

```
~/.config/herdr-app/mods/<name>/
  main.js       the mod's view, if it has one
  link.js       the terminal link handler, if it has one
  mod.json      where it first appears: { "place": "right" | "left" | "top" | "bottom" | "none", "size": 320 }
  *.js, *.svg   more modules ("./ui.js"), its own icons
```

- `"focusable": true` in `mod.json` lets `pane.go` give a shown copy the keyboard.
  It gets `"focus"` from `nextCommand()`: focus your own handle then
  (`this.handle.focus()`) and handle keys with `on_key_down`. The copy gets `"focus"`
  again after a popup over it closes. Leave with `run("pane.go", {direction})`.
  Without this opt-in, navigation and clicks stay unchanged.

- `"text_menu": [{ "label": "Add a comment", "command": "comment" }]` in `mod.json` adds up to four items to the right-click menu over the mod's selectable text; the pane pressed gets the command from `nextCommand()`. <!-- FORK(text-menu) -->
- A right press that nothing in a pane takes opens the pane's menu (Split, Zoom, Close). A mod with its own use for it calls `cx.stop_propagation()`, opens its menu within 30 ms, or sets `"pane_menu": false` in `mod.json`. <!-- FORK(text-menu) -->
- Find (Cmd-F, Ctrl-F off a Mac) reaches the focused pane as `find:<ms>` from `nextCommand()` when its mod folder has a `find.js`; copy the one in `astrolabe-doc`, which draws the bar. `TextView`: `.find_words(words)` and `.on_find((found, cx) => …)`; `EditorState`: `find(words, step?)`. <!-- FORK(find) -->
- `EditorState.scroll_y(y?)` says how many pixels down it is scrolled, and with `y` goes there. <!-- FORK(files-remember) -->
- A letter typed on the focused pane, in no text box, reaches it as `filter-<code point>:<ms>` from `nextCommand()` when its mod folder has a `rowfilter.js`, and so does Cmd-F; copy the one in `files`, which draws the box over the rows of `rowkeys.js`. <!-- FORK(filter) -->
- `"palette"` in `mod.json` adds entries each time the command palette opens.
  For example, `"palette": [{ "title": "TUI sessions", "command": "mod.open", "args": { "name": "tui-sessions" }, "words": "agents" }]`.
  Use an app command with its required arguments in `args`, or this mod's own
  `<mod>.<command>` with no arguments. A mod command needs a shown copy listening
  with `nextCommand()`. Use `mod.open {name}` to open a mod as an overlay, or
  `tab.new {mod, props}` to open one with props. `group` defaults to "Mod"
  ("Recent" is reserved). `words` is an optional string of search terms.
  Malformed entries and duplicate command and argument pairs are skipped.

- The first time Herdr sees a folder, it docks one copy per `mod.json` into
  the shown layout (`"none"`: only where a layout or another mod puts it).
  After that, the layouts decide. Saving any file reloads every copy in place
  (not files the app writes: `jsconfig.json`, `.d.ts`, hidden ones,
  `node_modules`). The old build's tasks and timers stop: a loop ends at its
  next `cx` use. A broken save keeps the old version running and shows in
  `herdr-app status`; its top-level code has already run, so keep side effects
  on `globalThis` out of the module's top level.
- A copy starts the first time it shows, then stays alive while its block is in
  the layout, shown or not (a hidden column, the other child of a stack, a pane
  in another tab or behind a zoom): switching back finds it as it was. Its
  timers keep running while hidden, so poll gently. Another layout starts its
  mods fresh (pane mods belong to their tab and stay); a block removed or given
  another mod or props starts over. `<mod>.<command>` reaches shown copies only.
- Images and SVGs are referenced from `~/.config/herdr-app`:
  `image("mods/<name>/logo.svg")` (full color), `svg("mods/<name>/icon.svg")`
  (tinted with the text color). Saving an asset under `mods/` updates every
  mod showing it, including images that were missing or invalid on first load.
- Read the default layout's `sheet-side`, `sheet-tabs` and `sheet-pane`
  as examples of sidebar, tab and pane header mods (on a browser pane `sheet-pane` draws
  back, forward, reload, an address field, zoom, a viewport picker and DevTools from its
  `browser.js` <!-- FORK(browser) -->).
  The shipped `spaces`, `agents`, `tabs`, `pane`, `workspace-chrome`,
  and `workspace-status` are available for personal layouts. Other examples
  include `menu`, `prompt`, `confirm`, `help`, `toast`, Terminals'
  `picker`, `peek`, `markdown` (a markdown file rendered in a pane:
  `pane.split {direction, mod: "markdown", props: {file, on?}}`, `file` absolute, `on` its
  machine; it reloads on save, and Files previews `.md` files the same way <!-- FORK(markdown) -->), and `worktree` (git worktrees as spaces: the space menu's and the + menu's New worktree,
  Open worktree (the repo's checkouts, filtered; one already shown is gone
  to; Enter opens the selected checkout and never makes one, even with `branch` <!-- FORK(worktree-open-enter) -->) and Remove worktree open it as a dialog with props `{space, folder?,
  action: "new" | "open" | "remove"}` (the repo: folder, else where the
  space's first terminal is), or with `{branch, tab?, argv?}` to make one at once with
  that first tab (on a layout whose `terminal_menu` is `astrolabe-menu`, the + menu, `sheet-side`'s space menu and `astrolabe-menu` have no worktree entry; there, don't open this dialog: make and remove checkouts with `git worktree add` and `git worktree remove`, without `--force`, put a new one where the dialog would, and show it as a space with `space.new {folder, machine}`, where `machine` is the checkout's machine, since a script that omits it gets this computer) <!-- FORK(astrolabe) -->; checkouts go to
  `<worktrees.directory>/<repo>/<branch>` on the space's machine (default
  `~/.herdr/worktrees`; see settings.json above); the
  default sidebar nests worktree spaces under their repo's and shows each
  space's repo, branch, ahead/behind and uncommitted changes). Shipped mods
  are Herdr's; duplicate with `mod.clone` before editing.
<!-- FORK(background-mods): this build's mods with no block of their own, in one block. -->
- This build also runs mods with no block of their own, loaded on every layout:
  `open-folder` (`open-folder.open:<folder>` goes to this computer's space already in that
  folder, else makes one there; `open-folder.pick` asks for the folder first),
  `space-groups` (`space-groups.up` / `space-groups.down` move the shown space and its git
  worktree spaces as one block), `name-sync` (names tabs, see below),
  `auto-sort` (moves a new session into its repo's project, see below), `threads` (labels each
  agent with its repo, thread and Antigravity title, see below), and
  `astrolabe-needs-you` (`astrolabe-needs-you.open` shows Home on a layout with the
  Needs you row, else Astrolabe's needs-you queue in a pane beside the focused one, an `agents` copy
  with props `{"view":"needs-you"}`; this copy owns the Dock badge, publishes the one attention
  count as shared `astrolabe.state` `pendingCount`, and toasts each new relay approval; the
  astrolabe layout's Home draws the relay's approvals and forms, a form's Open runs
  `astrolabe-needs-you.form:<session>`, and `astrolabe-asks.show` shows Home and
  never leaves it; the main layout's Needs you panel,
  beside Files and Changes, is the same `agents` view and shows once it is turned on in the
  welcome screen's panel list or added to `workspace.panels`;
  `astrolabe-needs-you.oldest-ask`, in the palette as "Go to the oldest ask"
  and on `cmd-shift-j` (macOS) / `ctrl-shift-j` in a new `keys.json` or one still unedited
  since a release (`src/keys.rs` upgrades only those), shows Home (or, on a layout
  without the Needs you row, the needs-you pane) while a relay approval or a blocking review item waits,
  else focuses the blocked agent waiting longest, else shows it when it lists a row above the folded line, or toasts
  "Nothing needs you."; it only moves focus and
  approves nothing, but on a terminal showing a permission prompt the next Enter answers that
  prompt), `outside-agents` (see below), `astrolabe-cost` (cost and limits, below),
  and `astrolabe-projects` (reads `<app home>/astrolabe/projects.json`, the projects the
  astrolabe layout shows in file order; `astrolabe-projects.start:<name>:<grant>[:<shown>]`
  starts that project's harness in its space, or makes one, where `<grant>` is the digest the
  palette's Start row carries and `<shown>` the harness, mode, model and folder it showed (`=`
  and URI-encoded JSON), and refuses when the file's project no longer matches them; a refusal shows
  in the app only, not in the command's exit. Modes allowed: `manual` (or `default`), `plan`,
  `acceptEdits` for claude; `read-only`, `workspace-write` for codex; none for pi, shown as
  `no permission control`. The schema and a sample sit beside the file, and so does
  `last-session.json`, the last agent session that finished here, which Home
  offers to reopen as a shell in its folder.
  `astrolabe-projects.handoff:<terminal>:<grant>:<check>:<name>[:<shown>][:<plan>]` (`<shown>`
  as for start; the dialog always sends it) starts project
  `<name>`'s harness in a new tab in that agent's space, in the project's folder or the other
  checkout of its repo the agent is in, with a first message quoting the agent's `task` and
  `topic` labels and naming `<plan>`, a file path inside that folder. `<check>` binds the
  folder and message the palette's hand-off dialog showed ("Hand <agent> to another agent…"),
  so send it from that dialog; the old agent keeps running. Any mod or terminal can send the
  command; the dialog is where a person sees what is sent).
  `astrolabe-projects.capture:<terminal>:<grant>:<check>:<name>:<harness>:<mode>:<model>` is the
  Capture box's "Hand to an agent": it starts project `<name>` (grant, harness, mode and model as
  shown, `-` for none; covering that agent's folder) in a new
  tab there, with the thought from shared `astrolabe.capture.handoff` (`{terminal, thought,
  at}`, under 30 s old, used once, `<check>` its digest) as the first message after fixed words.
  The box shows the project, harness and mode before Enter.
  `astrolabe-projects.home` shows the astrolabe layout's Home (what needs you, what can wait, what is parked, then the projects; `astrolabe-asks` draws it; it stays until
  the focus moves or `astrolabe-projects.main` lets go; the focus it waits on is the one at the
  background copy's next look, within half a second). Home is a tab at the start of the tab row: `astrolabe-projects.home_close`
  (its ✕, and `tab.close` from its key while Home is in front) takes it off the row and shows the tabs, `astrolabe-projects.home`
  brings it back, and with no other tab open it stays. On macOS its address field opens an address, or searches plain words, in a new tab. `astrolabe-projects.open:<name>` opens project `<name>` from the projects file (its space, or
  a new one in its folder; a shell, nothing starts): the sidebar's row for a project with no space.
  `astrolabe-projects.other` picks a folder to open, and `astrolabe-projects.reopen` opens a shell in the last session's folder: Home's two links.
  `astrolabe-projects.remove:<name>` removes project `<name>` from the projects file (the row's
  right-click menu); the space, folder and agents are left alone.
  `astrolabe-trouble` notices a crashed agent (an agent `programs.json` lists stopped reporting while working or blocked, its process gone,
  its pane still there) and offline machines, and publishes them as shared `astrolabe.trouble`
  for the astrolabe layout's pane headers, sidebar and `trouble-banner` block;
  `astrolabe-trouble.restart:<pane>` starts a crashed Claude Code again in a new tab in its
  folder with `--continue`, rebuilt only from the flags the app started it with (never a bypass
  mode), once per crash; `astrolabe-trouble.dismiss:<pane>` forgets a crash, and
  `astrolabe-trouble.retry:<machine>` asks the cores again.
  `astrolabe-asks` (polls `forgectl attention list --json` while the astrolabe layout shows and
  publishes the rows and their `count` as shared `astrolabe.asks`; `astrolabe-asks.open` goes
  to Home, or from Home back to the tabs, the same as a click on the sidebar's Needs you row, and `astrolabe-asks.parked` shows Home with its Parked list open; a layout with no Home gets both as a popup beside the sidebar's foot; `astrolabe-asks.refresh` polls now; it
  also keeps the Since you left recap in shared `astrolabe.recap`. What something is stopped on is
  listed first, and `count` is those rows alone; `listed` adds the other rows shown (ready PRs, staged
  scripts, held launches, questions for later). Optional questions, and scripts and questions over two
  weeks old, fold into one line that neither number holds. Once an hour it runs `forgectl desk tidy`,
  which withdraws questions whose pull requests merged. It also lists the review items a session raised in
  the folder its terminal's `review_dir` label names (docs/fork/review-items.md in the source):
  Approve, Resume and Clear write that item's answer file with `reviewAnswer`. A desk question
  opens in its row, and Send, Done and Snooze answer it through `askAnswer`, which no other mod
  may call. Nothing else in it runs or answers an item: a row opens the place where that happens. The list's keys move, copy, open a row's menu, go where its first item says and bring a parked one back; none approves, answers or ends. A script row opens the script
  detail, which reads the item with `forgectl desk status` and can Skip it on a click; it has
  no Run, and no mod may pass `desk run` to `exec` (forgectl ADR-0016)). Its block copy, the
  sidebar's Needs you row, reads no commands, and its Home copy only its rows' keys.
  `parked-end` ends a parked idle shell (core's foreground process is the
  terminal's own, a shell with flags only, no `-c` or script; a job left in its background ends with it; no agent status, no parent, no sub-agents, not pinned, not focused or shown in
  a pane) once it has been parked for the layout option `parked_auto_end`
  (hours; the astrolabe layout offers Off, 1 h, 4 h and 1 day, default 4; a layout without
  it ends nothing), without a notice. Its clocks are shared `parked-end.since`
  (`{<terminal>: {at, pid}}`). It also ends a parked Claude Code agent idle (or done) for the
  option `parked_agent_end` (default 1 h), only one it can bring back: its terminal has a
  `transcript_path` label, it is the foreground program, runs in its session's folder and was started with flags the app can carry over, no command it started still runs, and
  it scheduled none. Ended agents are shared `parked-end.ended`, rows in Home's Parked list, and the ones ended in one look share a notice.
  Commands: `parked-end.restore:<session>`; `parked-end.end:<terminal>`, which waits 8 s for `parked-end.undo:<terminal>` (`parked-end.endpicked:<terminal>,…`: several, less those waiting for an answer);
  `parked-end.forget:<session>` and `parked-end.unforget:<session>`; `parked-end.sweep`, which ends every parked idle shell (`parked-end.sweep:<ms>`: only those whose clock started by then).
  Run the commands with `herdr-app do <mod>.<command>`, `run(...)` or a `keys.json`
  binding. Herdr restores a deleted shipped mod at start. Only the shipped folders run
  this way: a `mod.clone` copy runs where a layout block names it. Don't also name one
  of these in a layout block: that copy gets every command too, so `open-folder` would
  make two spaces for one folder. `astrolabe-needs-you`'s and `astrolabe-projects`' block
  copies only draw and read no commands, so a layout that names them is fine.
- `name-sync` names tabs by itself:
  - a tab nobody named takes the name of its one named terminal, and a tab still called by that terminal's old name follows a new one;
  - a tab with no named terminal takes a name once from the first task of the first agent in it: the terminal's `topic` label, else its `agent-title` label, else, for Claude Code that has worked, its terminal title (`agents()` `title`);
  - `topic` is the first non-blank line, trimmed, of the first user message (the Astrolabe relay's rule);
  - set it before the agent starts work: `hc label <terminal> "topic=$line"`. Never paste the line into command text;
  - a second agent never renames, and a tab that has had a name from anyone else gets no task name. `tab.rename` replaces any name;
  - a tab showing its agent's own name follows that name: `/rename`, a new summary, or a new `agent-title` label;
  - any harness can publish `hc label <terminal> agent-title=<name>` (Pi must: it doesn't retitle; the `threads` mod publishes it for Antigravity); Claude Code's title counts too;
  - any other name (F2, `tab.rename`) pins the tab. `name-sync.follow` ("Name sync: Follow the agent's name") unpins the focused tab;
  - a tab called only by its agent's program name ("Claude Code") counts as unnamed, unless someone renamed a tab this mod had named to it: that name stays;
  - a tab called by the address of a terminal in it (`t2k2`, or `m5/t3` or `t3` on a remote tab, what the app names a tab for a terminal it shows with no name or known agent) counts as unnamed too; a task named like that placeholder already shows, and is not asked for again.
- `auto-sort` moves a new session's tab into the project for its repo, once, in its terminal's first ten minutes (an agent started later in an open shell stays there):
  - the repo is the terminal's `repo` label (`hc label <terminal> repo=<folder name>`); without one it stays where it opened;
  - the project is this computer's one space made in a folder of that name, else the one space whose folder is a git repo with that repo checked out right inside it;
  - it leaves alone a tab moved by hand, a terminal with a parent or a `project` or `under` label (set it before `repo`, e.g. at launch), a tab with two agents, a space made inside the repo (a plugin's folder), and a space's last tab;
  - the shown tab stays shown. `auto-sort.preview` lists what sits outside its repo's project and moves nothing; `auto-sort.off` and `auto-sort.on` switch it, and a session opened while it is off stays.
- `threads` labels each live agent on this computer (a terminal that reports a status or has a name) every thirty seconds:
  - `repo=<name>`: the git repo of its foreground process's folder (a worktree names its main checkout), else that folder's name; written only when it changes. `auto-sort` and the astrolabe sidebar read it;
  - `project=<thread>`: only while it has no `project` label, and a look after `repo` is first written (so `auto-sort` moves a new session first), from `<app home>/threads.rules`, one `<thread><TAB><regex>` per line (`#` comments; case-insensitive JavaScript regexes). The agent's title (leading glyphs dropped) is tried against every rule, then its tab's name, then its folder; the first rule that matches wins. No file: no project labels. A rule that is not a valid regex is skipped and reported once per edit of the file;
  - `agent-title=<title>` for Antigravity (`agy`), which never retitles its terminal: its conversation's title from `~/.gemini/antigravity-cli/conversation_summaries.db` (read with Homebrew's `sqlite3 -readonly`), else its first prompt's first 80 characters; nothing without Homebrew's sqlite3 or `lsof`;
  - `threads.preview` lists the labels it would set and sets none; `threads.relabel` runs one look that also replaces `project` labels a rule matches (an agent no rule matches keeps its label); `threads.off` and `threads.on` switch the thirty-second look (`threads.relabel` still runs while off).
- The Usage pane reads four more labels a harness's status line sets:
  `hc label <terminal> context_pct=42 cost_usd=3.10 limit_pct=72 limit_reset=<unix seconds>`
  (context window used, 0 to 100; the session's spend so far in dollars; the rate-limit window
  used, 0 to 100; when that window resets). Claude Code's status line gets them as
  `context_window.used_percentage`, `cost.total_cost_usd`, `rate_limits.five_hour.used_percentage`
  and `rate_limits.five_hour.resets_at`. Only plain numbers in range count; a harness that sets
  none shows a dash. The background mod `astrolabe-cost` keeps today's spend in shared
  `astrolabe.cost.ledger` (read it; don't write it), warns once when the pace passes 80% and 95%
  or spend passes the daily line (shared `astrolabe.cost.dailyLine`, dollars), and takes
  `astrolabe-cost.open` (in the palette as "Open cost and limits"), which opens the
  Cost pane beside the focused pane. The astrolabe tab row's cost chip shows the pace and spend
  today, and a pane header shows `Context 86%` only past 80%. Limits warn; nothing stops an agent.
<!-- FORK(spend) -->
- The Cost pane's History sums what agents spent by project, PR, session, day or model over 24
  hours, 7 days, 30 days or all time, with no label needed. Herdr reads Claude Code's and Pi's
  transcripts on this computer and keeps one row per ended turn in `<app home>/astrolabe/spend/turns.jsonl`
  (read it; don't write it): `at` (ms), `session`, `harness`, `project`, `root`, `branch`, `opened` (the pull requests the turn opened: `root`, `branch`, `url`), `model`,
  `input`, `output`, `cache_read`, `cache_write` (tokens), `cost` (dollars, or null when the model has no known
  price), `from` (`agent`: its own figure; a date: estimated from that day's price table) `sub` (a subagent's)
  and `rest` (the rest of the turn before it).
  `spendScan` and `spendHistory` answer the `astrolabe-cost` mod only.
<!-- FORK(move): moving and parking panes, in one block. -->
- The astrolabe layout's Diff toggle opens `astrolabe-diff`, a PR (or a branch against its base) by file, with line notes sent to the agent that has the branch checked out and Merge. Open one on a PR with `pane.split {direction, mod: "astrolabe-diff", props: {bare: true, folder, on?, pr?, repo?, file?}}` (`file`: the one to start on, from the repo's root; `pr` a number, `repo` `owner/name`, which must be the folder's `origin` on github.com, any case, or the pane refuses the folder). <!-- FORK(astrolabe-diff) -->
- Move a pane: the pane header's move button (terminal panes, on hover) opens the `move-pane`
  dialog: New tab and New space pinned on top, then this machine's tabs by space (same repo
  first); Enter
  lands it right of the target tab's focused pane, Shift+Enter below. Open it from a key with
  `"cmd-shift-m": "mod.open:move-pane"` (the focused pane), or `"cmd-alt-m":
  "mod.open:smart-move"`, which moves at once when exactly one tab is the same repo. It parks
  the terminal and keeps it where it lands; a stuck one comes back with
  `herdr-app do terminal.keep --terminal <t> --place tab`.
- Park a pane: `"cmd-w": "park-pane.park"` (or `"mod.open:park-pane"`) takes the focused terminal's pane away while it
  keeps running (the toast's Undo keeps it again; a mod or browser pane just closes, and so does a
  shell nobody typed in), and `"cmd-shift-t": "astrolabe-asks.parked"` (or `mod.open:parked`) lists parked
  terminals to give one a pane again. End on a row under the pointer asks first, except for an agent
  that can come back, which ends with Undo. An ended agent stays
  listed: Enter brings it back with its conversation. No keys are bound by default.
<!-- FORK(tab-batch): moving several tabs at once. -->
- Act on tabs from the astrolabe sidebar: right-click a row for Rename, Pin, Pick, Move to new space…,
  Move to space, Put away, Dismiss errors or Close (`astrolabe-tab-batch`). ⌘-click rows (⇧-click for
  a run) first to act on several; each row stands for its whole tab. While rows are picked, a plain
  click picks too, and the sidebar's foot has Move… and End…; Esc is done picking. Drag a row, or the
  picked ones, onto a project to move them there, or onto an agent's row to join that agent's tab,
  side by side; the notice's Undo takes them apart. The picked tab ids are in shared
  `astrolabe.picked`. `astrolabe-agents.rename:<tab id>` edits a tab's name in its row.
<!-- FORK(held-close): undo for closing a space or tab, in one block. -->
- Closing a space or tab can be undone. When the person closes a tab (a key, a click, a menu;
  not `confirmed: true`) or answers the "Close space?" question, the space or tab is **held**:
  it leaves the window, its terminals keep running at the same addresses (labeled
  `herdr.held=<hold id>`, with `herdr.space` / `herdr.tab` cleared), and a toast offers Undo
  for 20 s. The sidebar's foot shows "n closed · Bring back" with the live agents in it while any are held (a click reopens);
  agents in a held space still alert. `held.reopen {id?}` puts it back with its tab tree
  (`cmd-alt-t` on macOS, `ctrl-alt-shift-t` elsewhere; no id: the newest, and the person gets a
  list when several are held; `ids` for several at once); `herdr-app ls` lists them under `held`. After `hold_close_s`
  (settings.json, seconds, default 600, 0 to 1800; 0 ends them at once as before) the terminals
  end and the app log names them and their programs. The list is kept in `<app home>/held.json`
  with wall-clock deadlines, so a quit, crash or sleep ends overdue holds at the next start.
  Agents, scripts and mods that pass `confirmed: true` end the terminals at once, as before.
  The sidebar's End… and Close tabs… run `tab.end {ids}`, which holds all their tabs with one
  toast and one Undo; it is the person's, so agents and scripts can't run it.
  Only spaces on this computer are held. A held terminal given a pane again (`terminal.keep`)
  is never ended by its hold. Reopening a held space whose id is open again (one of its tabs,
  closed before it, was reopened first) puts its tabs back into that space. A refused reopen
  keeps the hold and says what to do and in how many minutes its terminals end.
<!-- FORK(astrolabe-capture): the Capture box, in one block. -->
- Capture a thought: `mod.open:astrolabe-capture` (`cmd-shift-k` on macOS, `ctrl-shift-i`
  elsewhere, in a new or unedited `keys.json`; also in the palette) opens a box that files one
  typed thought to an inbox, a task list or a new note (places in
  `<app home>/astrolabe/capture.json`, else beside it), or starts a new agent with it ("Hand
  to an agent", `astrolabe-projects.capture`). Focus goes back to the pane it was opened from.
<!-- FORK(astrolabe-phone): letting a phone in, in one block. -->
- "Add your phone" in the palette, and in the sidebar's machines menu (`mod.open:astrolabe-phone`), shows a
  code. The Astrolabe app on an iPhone scans it, and the phone can then reach this Mac's agents over
  Tailscale. The code works once, for five minutes. It needs Tailscale and Remote Login on, and says so when
  one is off. To take a phone out again, delete its `astrolabe-…` line from `~/.ssh/authorized_keys`. The
  code is a key while it is open: don't run `astrolabe-ctl phone` for the person or read the code back to them.
<!-- FORK(arrange): arranging a tab's panes, in one block. -->
- `tab.arrange {id?, how: "side-by-side"}` puts every pane of a tab (default: the shown one)
  in one row, equal widths, in their current order; a tab with a stacked group is refused.
  The palette lists it as "Arrange panes side by side" on the astrolabe layout.
  `how: "equal"` evens out the tab's splits and moves no pane: each part of a row or column gets a
  share for every pane it is across, so three columns are thirds however they were split. There it is
  "Equalize splits" in the palette and a pane's right-click menu, for a tab with two or more panes. No
  key has it by default; in `keys.json` it is `"cmd-ctrl-=": "tab.arrange:equal"`.
  With `from`, another tab's id on the same machine, that tab joins this one: its panes go to the
  right of this tab's and its terminals keep running. `{id, from, how: "apart"}` undoes that. The
  astrolabe sidebar does it when a row is dropped on an agent's row.
<!-- FORK(say): the bar you talk to, in one block. -->
- `cmd-e` on macOS, or "Talk to Astrolabe" in the palette (`astrolabe-say.talk`), opens a bar that
  takes a sentence, said or typed: show an agent, open a pane, switch scene, start an agent, tell
  one something, say what needs the person. It never approves, merges or ends anything.
  `astrolabe-say.needs` answers "What needs me?"; `astrolabe-say.aloud` turns reading aloud on or
  off (macOS). `voice.listen {on, ear, words}` is the bar's own microphone switch: refused on the
  control socket.

<!-- FORK(scenes): saved arrangements of a tab's panes, in one block. -->
- `scene.show {index, tab?}` shows one of the project's scenes, saved arrangements of a tab's
  panes, by number or name (default tab: the calling terminal's). The agent stays where it is and
  the panes beside it change. Nothing closes: a pane the scene leaves out goes off screen, keeps
  running and says `hidden: true` in `panes()`; `pane.focus` brings it back. `missing` in the
  answer names panes it couldn't open. `cmd-alt-1` to `cmd-alt-9` on macOS; "Scenes: choose one" in
  the palette (`astrolabe-scenes.open`) anywhere. `scene.keep`, `scene.new`, `scene.back`,
  `scene.name` and `scene.remove` change the saved scenes and are the person's: the control socket
  refuses them. The background mod `astrolabe-scenes` draws the pictures, which hang under the tab row.
<!-- FORK(atmosphere): pass-through glass atmospheres over panes, in one block. -->
- `pane.atmosphere {preset: "embers" | "shimmer" | "frost" | "snow" | "off", pane?, seconds?}`
  draws a pass-through glass particle overlay over `pane` (default: the calling terminal's or
  focused pane; `"all"` with `"off"` clears every pane in the window) for `seconds` (clamped to
  `0.5..120`, with per-preset defaults: `embers` 8 s, `shimmer` 10 s, `frost` 6 s, `snow` 30 s).
  Clicks, text selection, scrolling and hover pass straight through. Any keydown in the window or
  losing window focus sweeps active atmospheres clear over 350 ms; idle and unfocused windows
  schedule no frames, and macOS Reduce motion skips the animation.
<!-- FORK(astrolabe-session): native GPUI session pane and terminal flip, in one block. -->
- `session.flip {pane?, session?}` flips a pane (default: the focused one) in place between
  its terminal and the native `astrolabe-session` view (`sessionView(id)` from `herdr-native`).
  When flipping from a terminal, `session` defaults to the terminal's `astrolabe.session` label.
  The view streams events from `astrolabe-relay`'s `session.sock` in Rust, renders Chat, Plan,
  and Files tabs, and embeds `approvalCard(id)` directly for waiting approvals.
- The Chat view's "Open in terminal" button asks the relay to hand the session to a terminal.
  When the relay answers with the program to run, the app runs it (an argv, no shell) in the
  session's folder in place of that Chat pane, and labels the terminal `astrolabe.session`
  with the session id, so `session.flip` turns it back into the Chat pane.
- `session.start {harness, folder, model?, permission_mode?, preset?, space_id?, allow_folder?}` starts a new local
  Astrolabe relay session (`claude-code`, `pi`, `codex` or `acp`) over `operator.sock` off the UI thread and
  opens it in a new Chat (`astrolabe-session`) tab. Palette-only: refused on the control socket
  and from third-party mods. Only safe Claude Code permission modes (`default`, `manual`, `plan`,
  `acceptEdits`) and Codex modes (`read-only`, `workspace-write`) are accepted; Pi and ACP take no
  permission mode. The first chat in a folder the relay does not allow yet asks the person
  "Allow chats in <folder>?" once; `allow_folder` is that question's key and is refused otherwise.
  ACP accepts allowlisted `preset` values (`agy`, `gemini`, `claude-acp`,
  `codex-acp`, `pi-acp`, `opencode`). On the `astrolabe` layout, the
  command palette lists one row per project under "Start an agent in": Enter starts it in a
  terminal, Cmd+Enter (Ctrl+Enter off macOS) as a chat where the harness allows one. Tab lists the
  agents to chat with in a project of this computer, the installed ACP ones among them.
  Typing "chat" lists the open spaces' folders under "Start a chat in"; Enter there lists the agents.
- Extra environment variables for one agent (macOS and Linux): put `env` first in its
  argv, `tab.new {argv: ["env", "API_MODE=dev", "claude"]}`. Values show in the terminal's
  argv (`hc ls`), so keep secrets out.
- The agents list reads three labels (`cache_until`, the third, is below): `hc label <terminal> task="fix the login test"` puts a
  one-line task under the agent's row (`task=` clears it), and `project=<name>` groups agents
  under that name in its "Grouped by project" sort. Its "Needs you" sort lists only agents
  that need the person. A terminal's name (`hc run --name`) is its row's detail.
  Astrolabe's sidebar also reads `under=<terminal>`: the labeled terminal draws under that one
  (an agent with a pane only within one space; the id without a machine prefix), whatever parent
  it started with. <!-- FORK(astrolabe) -->
  With one space listed, rows omit its name. In the priority sorts, agents sharing a tab
  show as a pair: one group in the most urgent member's section, under the tab's name
  (else the Claude member's title), each named by its harness; pinned agents stay alone.
  A done or idle row shows its prompt cache's time left (`cached 42m`, plain text under 10 minutes,
  then nothing): exact when the harness's status line sets the terminal's `cache_until`
  label (Unix seconds), else estimated from the last status change by shared
  `agents.cacheTtlMin` (minutes; a number for Claude, default 60, or `{"antigravity": 30}`).
- `outside-agents` lists agents that run outside Herdr's terminals (cmux, a plain terminal,
  CI) under "Elsewhere" in the agents list: each keeps one `<id>.json` file in
  `~/.config/herdr-app/outside-agents/` (`$HERDR_APP_HOME/outside-agents/` when set), `{"name": "…", "status": "working", "title": "…",
  "task": "…", "ttl": 60}`, and rewrites it as its heartbeat. It drops out `ttl` seconds (60 by
  default) after its last write, or when its file is deleted. The folder's `README.md` says more.
  A sandboxed agent needs write access to that folder only, never the app home above it.
- The palette (`app.palette`) also lists mods' own commands: a mod names them in its
  `mod.json`, `"commands": [{"command": "my-mod.refresh", "title": "Refresh my board", "words": "reload"}]`,
  only `<its folder>.<command>`, and they show under "Mods", inside "Agents and tools" on the `astrolabe` layout (read when the palette opens).
  As with a `keys.json` binding, the mod must be loaded (shown, or a background mod) to run one.
  "Split pane…", "Focus pane…" and "Swap pane…" are one row each until you type; choosing
  one asks for the direction (an arrow key).

### Terminal link handlers

In `mod.json`, declare what the mod can open:

```json
{"place":"none","link_handlers":[{"kind":"file","pattern":"(?i)\\.png$"}]}
```

Herdr offers the same URLs and paths it detects for native clicks, including
recognized paths that are missing or remote. Rules use Rust regex search.
File rules match decoded `file:` paths, and URL rules match the full URI.
Each mod gets the link kind from its first matching rule. Plain paths use the
native diagnostic suffix fallback. Bare filenames and backslash paths are skipped.
The first time a mod has link rules on a personal layout, Herdr adds it to
that layout. Edit `link_handlers` to reorder or remove it.

Export `handleLink(click)` from `link.js` (it can be async). It receives
`{link, source}` and can import the usual functions from `"herdr"`. The source
names the clicked terminal and its machine, cwd, pane, tab and space.
`link.raw` keeps the original text or the OSC 8 destination. `link.path` is
null for remote, unresolved or non-UTF-8 paths. Plain paths can carry a
`:line` or `:line:column` suffix, exposed as optional 1-based `link.line` and
`link.column`. Line ranges (`:5-12`, `#L5-L12`, `#L5-12`) and anchors (`#L5`)
set `link.line` to the first line. A column needs a valid line. Herdr keeps a
verified literal filename intact and can report coordinates even when
`link.path` is null.
File URIs have no coordinates. Herdr can verify their local paths when the
host is empty or `localhost`. With WSL active, verified guest files give the
handler a Linux path, even if Windows opens the file. A link handler starts
without opening a view and shares `localStorage` with views of the same mod
with null props.
Return `"handled"` when done or `"pass"` to try the next matching mod.
If all pass, a local terminal uses the usual opener target. A matched file
from a remote terminal has no opener target. A handler has 30 seconds to
answer. A load or handler error stops the click, shows a toast and appears in
`herdr-app status`.

### Check before you finish

```sh
herdr-app check ~/.config/herdr-app/mods/<name>
```

Loads and renders the mod's view if it has one. It validates link rules.
For mods with link rules and standalone link mods, it verifies that `link.js`
exports `handleLink` without running the module or its imports. It exits
nonzero with the exact error. Run it after every change.

`init()` runs for real during a check. Import `checking` from `"herdr"` and
use `if (checking()) return;` before starting helpers or writing files.
`checking()` is true throughout a check and false in a live window.
`exec`, `hc` and `writeTextFile` still run during checks and warn when called.

### A mod

```js
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { exec, spaces, theme, run } from "herdr";

export default class Branches extends View {
  init(_props, cx) {
    this.branch = {};
    cx.timer.every(3000, (cx) => this.refresh(cx));
    this.refresh(cx);
  }

  refresh(cx) {
    cx.spawn(async (cx) => {
      for (const p of spaces()) {
        // on: a space on another machine runs git there.
        const r = await exec("git", ["branch", "--show-current"], { cwd: p.folder, on: p.machine });
        this.branch[p.id] = r.stdout.trim();
      }
      cx.notify();
    });
  }

  render(cx) {
    const t = theme();
    return v_flex().size_full().bg(t.surface).p(10).gap(4).text_size(13).children(
      spaces().map((p) =>
        h_flex().id(`b-${p.id}`).gap(8).hover((s) => s.bg(t.raised))
          .on_click(() => run("space.select", { id: p.id }))
          .child(div().text_color(p.active ? t.foreground : t.muted).child(p.name))
          .child(div().text_color(t.dim).child(this.branch[p.id] ?? ""))));
  }
}
```

Rules:
- `main.js` default-exports a class extending `View`. `init(props, cx)` runs
  once; `render(cx)` describes the UI and runs again after `cx.notify()` and
  whenever Herdr's live data changes (spaces, agents, terminals, focus,
  theme, shared state). Don't poll those.
- Module code runs once per source version and is shared by copies, even after all
  copies close. Keep instance state and host calls in constructor/init, not module
  scope. Each copy gets its own instance and tasks. Views with the same mod
  and props share live `localStorage` values.
- **Never keep a `cx` and use it later.** Every callback gets its own:
  `on_click((event, cx) => …)`, `cx.spawn(async (cx) => …)`,
  `cx.timer.every(ms, (cx) => …)`.
- No `setTimeout`/`setInterval` (use `cx.timer`), no top-level `await` (use
  `cx.spawn` in `init`). Anything slow goes through `exec` or `fetch`.
- Size: put `.id("root").on_size_change((size, cx) => { this.size = size; cx.notify(); })`
  on the root `div()`, `h_flex()` or `v_flex()`. It reports `{width, height}`
  in logical pixels after the first layout and whenever the size changes,
  even with the pointer elsewhere. It does not change `props()`.
- Cleanup: an optional `async close(cx)` on the exported `View` gets one final
  call when its pane, tab, layout-owned slot or overlay goes, and on app quit.
  It is not called for a hidden copy or an inactive tab. Start cleanup inside
  `close()`; don't await work started earlier. Await cleanup directly,
  for example `async close(cx) { await exec("hc", ["kill", this.browser]); }`.
  Closing stays responsive: cleanup has at most 250 ms (shared across copies
  on quit), then unfinished tasks are cancelled. On quit, use `exec(...)` and
  `run("terminal.kill", { terminal: address })`: those go out before the event
  loop stops; other commands may not run. An `exec` already started keeps
  running; don't start new long-lived work in `close`. This is best-effort,
  not a guarantee after a crash or forced termination.
- Use `theme()` colors so the mod follows the user's theme.
- **Animate natively, never with a timer.** Every redraw of a mod redraws
  the whole window, so `cx.timer.every(90, () => cx.notify())` for a
  spinner costs real battery. Use `.frames(["⠋", "⠙", …], 90)` (shows
  each string in turn as the element's text), `svg(arc).spin(900)` (turns
  an icon once every 900 ms: a ring spinner, e.g.
  `mods/workspace-chrome/spinner.svg`), or `.loop("opacity", { from:
  0.4, to: 1, period: 1200 })` (also width, height, left, top), and
  `.transition(...)` for changes. These animations run without your script
  and stop when hidden. An SVG spin or an opacity loop on a plain SVG can
  reuse the window's rendered scene. Other loops and active transitions can
  rebuild the native view every frame, so keep those animated views small.
  Timers are for data (a clock, a fetch), and only as often
  as what they show changes. Mod timers keep running while the window is
  hidden. To pause a stream or poll, check `window()?.visible` in the timer
  and stop when it turns false. Read it in `render` and restart when true.
  `window()` is null when there is no window (`herdr-app check`), so use `?.`.
  See `herdr.d.ts` for what each platform reports.

<!-- FORK(mod-kit): the shared parts as one module, in one block. -->
### The Astrolabe kit

`import { … } from "astrolabe"` gives a mod the parts this build's own panes are made of, so it looks and
behaves like them. Use it for a new pane instead of drawing a button, a toolbar or a list by hand. Start from
the small working one (the palette's "Starter pane" shows it):

```sh
herdr-app do mod.clone '{"name":"astrolabe-starter","as":"my-pane"}'
herdr-app check ~/.config/herdr-app/mods/my-pane
herdr-app do tab.new '{"mod":"my-pane"}'
```

Then set `title` and `palette` in its `mod.json`. `astrolabe.d.ts` beside this file has every name with its types.

| For | Import |
|---|---|
| text sizes, corners, widths, motion | `TEXT`, `RADIUS`, `tall` for a row's height, `WIDTH`, `widthFits`, `MOTION`, `rise` |
| hover and press | `lift`, `liftText` with `sink`; `dim` with `dimMore` on a filled button |
| a button that runs something: busy, Stop, a limit, the error, Try again | `action`, `actions`, `failure`, `plain` |
| filling a pane, and its first load, slow and failed states | `load`, then `.pane(t)` and `.stale(t)`; `quiet` when there is nothing |
| the two rows at the top | `headRow` with `paneName` or `topTab`; `toolRow` with `segments`, `toolButton`, `mainButton` |
| a list's right-click menu and keys | `rows` with `open`, `copy`, `item`, `LINE`; give it `moved` to scroll to the picked row |
| type to filter, Cmd-F in text | `Filter`, `Find` |
| status, project colors, steps | `statusMark`, `spaceHue`, `star`, `stepLine` |
| ages | `ago`, `age` |

- Call `commands(cx, (text, cx) => …)` in `init` and never `nextCommand()`: it is what Tab and Stop reach the pane by.
- Import by name, not `import * as`, in a file at the top of the mod's folder. The app reads the names to know which keys to send the pane, and that
  one with `headRow` needs no header drawn over it (on the astrolabe layout).
- Sizes are the designed ones. The app scales text and corners, and swaps in the title font, by the person's settings (`look`) as it draws, so pass `TEXT.body` on as it is and don't work out a width or height from it.
- Colors come from `theme()`. Gold (`star`, `needsPill`) means "needs you" and nothing else.
- The kit is the folder `mods/astrolabe-kit`. Don't edit it: like any shipped mod it is put back on the next start,
  and your edit is moved to `astrolabe-kit-edited`, which nothing imports. To change one part, copy that file into
  your mod with the files it imports, and import it from there.
- A mod that uses the kit runs only in this build, not in upstream's Herdr.

### UI

Chained builders with GPUI's snake_case names: `div()`, `h_flex()`,
`v_flex()`; `.size_full()`, `.flex_1()`, `.gap(n)`, `.p(n)`, `.px(n)`,
`.w(n)`, `.h(n)`, `.items_center()`, `.justify_between()`,
`.overflow_y_scrollbar()`; `.child("text")`, `.text_size(n)`, `.font_semibold()`,
`.truncate()`, `.text_color(c)`; `.bg(c)`, `.border(1)`, `.border_color(c)`,
`.rounded(n)`; `.id("unique")` then `.on_click(...)`, `.on_mouse_down("right", ...)`,
`.occlude()` (blocks pointer events from hitting elements drawn behind it, such as an
overlay strip or resize grip over clickable rows),
`.hover((s) => s.bg(c))`, `.on_scroll_wheel(...)`, `.on_pinch(...)`. Mouse buttons are `left`,
`right`, `middle`, `back` and `forward`; the last two are the mouse's side buttons. Keyboard: `this.h = cx.focus_handle()`
in init, `.track_focus(this.h).on_key_down((e, cx) => …)`, `this.h.focus()`.
`ScrollHandle` from `gpui-base` scrolls a plain `overflow_*_scroll()` or
`overflow_*_scrollbar()` area from code. Create `this.scroll = ScrollHandle.new()`
in `init`, attach `.track_scroll(this.scroll)`, then call
`this.scroll.scroll_to_item(index)` to reveal a zero-based direct child with
only the movement needed. Requests run once after layout; visible children stay put.
It also says where the area is, as does a virtual list's `VirtualListScrollHandle`:
`offset()` (`{x, y}`, counted up from 0 at the start), `content_size()` and
`viewport_size()` (`{width, height}`). They are in the px you write, whatever the
zoom, and are the last layout's: all zero before the first frame, kept while the
area is hidden, and a `scroll_to_*` request shows in them once it has run, not
right away. `content_size()` includes padding and is never smaller than the viewport.
The area is at the end when `offset().y + viewport_size().height >= content_size().height - 1`.
Event positions and `on_size_change` sizes are window px: divide them by
`settings().zoom` before mixing them with these. `list` and `uniform_list` take no handle.
Lazy lists: `list` and `uniform_list` come from `gpui-kit`, where `div` is;
`v_virtual_list` and `h_virtual_list` come from `gpui-base`. They need a
definite height from their container: a `flex_1()` chain with no explicit
`h(n)` anywhere lays out at zero and draws nothing. `track_scroll` works on a
plain scroll area and the virtual-list pair; `list` and `uniform_list` keep
their own position, so pair a `Scrollbar` of the same id instead.
`.on_drop((event, cx) => …)` on a plain layout element receives external files as
`event.paths` (absolute paths). The feedback form accepts dropped images with
the same limits, previews and removal as picked images.
`.id("file-row").drag_paths([absolutePath], { on: machine })` makes a plain layout
element a file/folder drag source for terminals, and for Chat, which types an `@` mention for each local one. <!-- FORK(drag-files) --> Omit `on` (or use null)
for local paths; remote paths retain their source machine. Ordinary clicks
still work; dropping elsewhere cancels without pasting.
A terminal on the source machine receives quoted paths without Enter.
Local files dropped onto a remote terminal are copied there like an OS file
drop; local folders and remote paths dropped onto another machine are refused.
Paths containing control characters are rejected, including clipboard files.
`.on_hover((hovered, cx) => …)` reports pointer entry and exit on buttons
and other interactive controls too.
`.on_mouse_move` and `.on_mouse_up` fire only over the element. For a drag that
should keep following the pointer once it leaves (dragging a tab off the bar),
use `.on_window_mouse_move((e, cx) => …)` and `.on_window_mouse_up("left", (e, cx) => …)`
on a plain layout element. They observe moves and matching releases in the
window, including over terminals, without affecting normal event handling.
Positions are in window pixels, with `local_position` relative to the
element's box. Track a left drag while `pressed_button === "left"`. If it
ends outside the window without a release event, cancel on the next move
that reports no left button.
`.when(cond, (el) => …)`, `.children([...])`. Controls from `gpui-base`
(`Button`, `Checkbox`, `Switch`, `InputState` + `Input`) are unstyled: style
them. Text states (`InputState`, `TextareaState`, `EditorState`) take the
keyboard with `focus()` and give it back with `blur()`. Herdr then hands the
keyboard to the dialog or pane, and the field stays usable. `release()` frees
the state. Text: `TextView.markdown(id, text)` renders Markdown.
`.raw_html(false)` shows embedded HTML tags and blocks as literal text.
Markdown autolinks stay clickable. With
`.selectable(true)`, `.on_selection_change((s, cx) => …)` gets a settled
selection or `null` when it clears. `s.text` matches what copying the selected
text in that view gives you. When `s.range` is present, use
`markdown.slice(s.range.start, s.range.end)` to get the original Markdown.
`.highlight_range(start, end, color)` paints behind the text rendered from any
Markdown source range, including offsets found with `markdown.indexOf(query)`.
On a `.scrollable(true)` view, `.scroll_to_offset(offset, align, request)`
scrolls to a UTF-16 source offset (`"nearest"`, `"top"`, `"center"`, or `"hold"`
with a changed text, to keep the reader's place: the block goes where the top one was; once per
distinct call, so pass a new `request` number to repeat a jump; an offset past
the end waits for the text to grow; on a view that does not scroll it waits
unspent), and
`.on_scroll_change((p, cx) => …)` hears `{ offset, at_top, at_end }`, `offset`
being where the block at the top edge starts. Markdown views only. <!-- FORK(textview-scroll) -->
`.code_color(name, color)`, once per name, highlights fenced code in your
colors; the names are `EditorState`'s `syntax` names (`keyword`, `string`,
`comment`, …), and without a call code is plain. <!-- FORK(textview-colors) -->
`.word_color(kind, color)`, once per kind (`noun`, `verb`, `adjective`,
`adverb`, `conjunction`), colors those words in English running text. <!-- FORK(word-colors) -->
`.mark_phrases(phrases, color)`, phrases one a line, draws a wavy line under
each in running text. <!-- FORK(phrase-marks) -->
The body, headings, lists and tables follow the `text_size`, `font_family` and
`line_height` of the element around the view. `.text_part(part, property, value)`
sets the rest: `code` `size`; `paragraph` `gap` (rems); `heading` `color`;
`heading1` to `heading6` `size` and `line` (a line under it); `table` `lines` (row
lines only, this color under the header); `list` `color`; `quote` `fill` and
`bar`. <!-- FORK(textview-style) -->
`.page_track(line, ring, ground, face, link?, size?)` on a `.scrollable(true)` view draws a line
down its left: a ring at each level 1 heading, a tick at each level 2 one, titles in
the font `face`, code on `ground`, tables with only thin rules, links and ticks in `link`,
headings in step with a body of `size` px (13). <!-- FORK(page-track) -->
On an `EditorState`, `state.mark_lines([[start, count], ...], color)` puts a bar beside the
numbers of changed lines, as a diff's hunk headers count them (a count of 0 marks where
lines were taken away); call it again to replace the marks, not while rendering. <!-- FORK(mark-lines) -->
When `s.position` is present, place a popup with
`openOverlay({ mod: "selection-actions", kind: "popup", at: s.position })`.
`EditorState.new({
language, value, readonly, font_family: settings().font_family, syntax: {
keyword: theme().ansi5, ... } })` + `Editor.new(state)` is a code view (readonly)
or editor with syntax highlighting, line numbers and folding. For Markdown
source, set `language: "markdown"` or `"md"`. The `syntax` keys are `heading`,
`strong`, `emphasis`, `code`, `quote`, `list`, and `link` (the URL). Use
`theme()` colors for light and dark layouts. Built-in syntax colors use a
dark-editor palette. Call
`state.set_soft_wrap(wrap)` from a view callback to switch between wrapping
long lines and scrolling sideways while keeping the editor's text and selection.
Tab indents by 2 spaces. Set `tab_size` (1 to 16) for the number of spaces per
indent and the spacing of the indent guides. Set `hard_tabs: true` to insert
literal tabs. The text renderer chooses the displayed width of tab characters.
Once a file's style is known, call `state.set_tab_size(4, false)`.
A viewer opens beside the shell as a pane: `pane.split {direction, mod, props: { file }}`.
The full surface is in `gpui-kit.d.ts` next to this file.

### The `herdr` module

All of it is in `herdr.d.ts`. In short:

- Live data: `spaces()` (each with its tabs, status, name, named, folder,
  machine, branch), `machines()` (name, null for this computer; layout:
  `loading`, `ready`, or `unavailable` on this connection; loading ends on
  the first read even if it fails, and offline machines are unavailable),
  `agents()` (status, app, space, tab, pinned, focused and `since`, which is
  null when the initial time is unknown and stays the same when looking at a
  "done" agent on any Herdr client turns it "idle"), `terminals()` (every core
  terminal), `focused()`, `layout()`, `theme()` (every color by
  name: background (the terminals', cards), canvas (behind cards), chrome
  (sidebars, bars), surface, popover, raised, hover, selected, border,
  input (a stronger border), foreground, muted, dim, accent,
  accent_foreground, solid and solid_foreground (a primary button),
  selection, working, blocked, done, idle, unknown, ansi0..15; light and
  dark themes name the same ones), `settings()` (with `dark`: the
  appearance now), `keys()`, `commands()` (every app
  command, its arguments and what it does), `layouts()` (the layout names).
  `focused().agent` is the agent an agent block shows.
  `focused().space`/`tab` describe the current window context. With a layout terminal
  block focused, `pane` and `shown` are null; `terminal` and `cwd` describe that block,
  not its source pane. A terminal in a window (`openOverlay` with a `layout`) that has
  the keyboard is reported the same way; pane commands without a `pane` still act on
  the focused pane under the window. Check `focused()?.pane` before offering pane controls.
  `panes()` still lists only model panes; none is focused while a terminal block is.
  `terminalRows(terminal, from, count)` reads up to 128 terminal rows with their cell
  text, widths and wraps for copy-mode motions and searches, or returns null without
  an attached view. Reading rows does not subscribe to terminal output.
  For composition navigation: `run("pane.focus", {terminal: nextAddress})`.
  Terminal copy/paste and implicit right-click routing follow the focused block.
- Floating: `placement()` (null unless this copy floats).
- Act: `run(command, args)`.
- Overlays: `openOverlay({ mod, props, kind: "dialog" | "popup" | "window", width, height, at, frame })`
  returns an id; the mod gets `props().overlay` and closes itself with
  `closeOverlay(id)`; Esc closes the top dialog or popup. `frame: "none"`
  drops Herdr's border, corners and shadow so the mod draws its own.
  `notify({ title, body, level, icon, timeout })` posts a notification using the
  delivery selected in Settings > Alerts. In-app delivery uses the layout's toast mod.
- Windows (`kind: "window"`): stay open until closed, over the layout and
  under dialogs. Drag a window to move it. Selectable text and inputs handle
  their own drags, so let mouse-down propagate there. Stop it on controls
  like title bar buttons. The window stays where dropped, and the one
  pressed last is on top. Sized by content unless `width`/`height`; at `at`
  or centered. `key: "name"` remembers its spot (opening that key again
  replaces it); `keep: true` with a key reopens it on the next start. A
  layout switch closes windows; kept ones come back with their layout.
  A window can hold a layout, terminals too: a terminal keeps its presses
  (selecting text), so give it a mod block to drag by, a title bar:
  `openOverlay({ kind: "window", key: "t7", width: 600, height: 400, layout: { type: "column", children: [{ type: "block", size: { px: 28 }, content: { mod: "my-titlebar" } }, { type: "block", content: { terminal: "t7" } }] } })`.
- Machine: `exec(cmd, args, { cwd, on, timeout, stdin })` (the user's real environment; use this,
  not `process.run`; `on: space.machine` runs there, omitted means local).
  `timeout` is milliseconds, defaults to 30,000 and is capped at 600,000 (10 minutes),
  locally and remotely. `stdin` is text for the program's standard input; pass
  secrets there rather than in `args`, which other processes can read. It rejects on timeout, if the program cannot start or the machine cannot be reached.
  `execStoppable(cmd, args, { cwd, timeout, stdin })` is `exec` on this machine for slow work someone may stop: its promise has `cancel()`, and closing the pane that started it cancels too. Either one ends the program and its process group (on Windows, the program alone), and a cancelled call resolves with null. It refuses `on`. <!-- FORK(exec-stop) -->
  `hc(args)` (`hc read <t>` gives a terminal's text),
  `home()`, `appHome()`, `playSound("done" | "blocked" | file)`.
  `knownAgents({ on })`: the agents people can start (programs.json's
  `run`), most picked first, each `installed` or not there (asked of the
  shell agents start in; a remote Unix machine's login/interactive shell when supported);
  rejects if the check fails (failed checks are not cached); start one with `argv: agent.run`.
  `pickFolder({ prompt })`: the system's folder picker (here only),
  resolves with the folder or null.
  `pickFiles({ prompt, multiple })`: the system's file picker (here only),
  resolves with the files' paths or null on cancel, and rejects if the picker fails
  or a path cannot be represented as a string.
- Files: `readTextFile(path, { on })` (here, or on that machine),
  `writeTextFile(path, text, expected)` (here only), and
  `watchFolder(dir)` (here only; poll a remote space's folder): resolves with the changed paths the next time anything
  under `dir` changes. In WSL, use Linux paths for guest files and watch results.
  `appHome()` stays on Windows.
  On Linux, Git-ignored directories and Git objects are skipped,
  and trees above 4096 non-ignored directories reject the watch; use a timer fallback.
  macOS and Windows watch recursively, including ignored directories.
  A returned root path means refresh everything (the pending paths are bounded).
  At most 64 folders can have pending watches at once; further folders reject.
  Idle watches can be reclaimed to make room, so reload when starting a watch.
  The returned promise also has `cancel()`: keep it and cancel when you stop
  showing the folder. Cancellation resolves with `[]` and releases this call
  without stopping other callers: `const watch = watchFolder(dir); watch.cancel();`.
  Closing a mod copy cancels its pending calls.
  `cx.spawn(async (cx) => { for (;;) { await watchFolder(dir); this.reload(); cx.notify(); } })`.
  Files and Changes coalesce watch events and poll while the window is focused.
  Polling starts at 10 seconds, and both kinds of refresh wait longer after slow Git scans.
- Window title: `setWindowTitle(title)` sets the OS window's title, which window switchers,
  taskbars and time trackers read. The last call wins; `null` restores `Herdr`. Call it when the
  title changes, not on every render.
- App icon badge: `setBadge(text)` puts `text` on the app's Dock icon (macOS; other platforms
  ignore it), e.g. `setBadge(blocked ? String(blocked) : null)`. The last call wins; `null` or `""`
  clears it.
- No mod API approves or denies an Astrolabe approval. `astrolabe-needs-you` draws `approvalCard(id)` from `herdr-native`, a read-only summary with Review and Deny; Approve exists only in the review window Herdr draws above every mod. A question an agent asks is `questionCard(id)`: its choices, a box for another answer, and Skip. The person answers there; no mod API answers, sends or skips. Its children stand after Skip. <!-- FORK(astrolabe) -->
- The astrolabe layout's sidebar is one tree, drawn by `astrolabe-agents`: each space is a project row (click shows it, right click opens `sheet-side`'s space menu), each tab a group row (click shows the tab; a one-agent tab is that agent's row), each agent a row with its harness mark, name and one status (click focuses its pane). Each project opens and folds on its own by its chevron (kept across restarts); a click on a folded project opens and shows it, and never folds another. A folded project keeps a row for each blocked, crashed or pinned agent in it, and its own row says what it hides: a "!" when an agent needs you, how many are working, its total, and a green dot when one has finished. A project's tabs sort with a pinned agent's tab first (its row shows a pin), then as the Agents view's sections do: Needs you, Done, Working, Idle, newest change first, empty tabs last; projects keep their order. A working agent spins. A header over the tree counts the agents and switches the view: Projects (the tree) or State (headed groups with a count: Pinned, Needs you, Working, Idle, which has finished agents first, Frozen: idle agents whose prompt cache ran out, and Idle over 8h: those that last changed longer ago than that (the shown tab and a finish nobody has looked at stay in Idle); each tab goes under its most urgent agent's group, and each project is named once per group, except in Pinned, when two or more hold agents; a click on a heading folds its group, and Frozen and Idle over 8h start folded; the view and the folds are kept). The tree sets the order `agent.next` / `agent.prev` walk, keeps `space.colors`, lists helpers whose parent session is gone or loops under a "Helpers with no parent" header (blocked ones always; a click on the header shows the rest; not on the narrow rail), and ends with Elsewhere (agents outside Herdr). A tab's other panes (shells, web pages, Doc, Diff and any mod's) are a count on its agent's row, or on the tab's own row when it holds two or more agents; a click on the count lists them under it, and a click on one goes to it. They start folded, and each tab keeps its fold. A web page reads as its title, or its site while it has none. A tab an agent opened counts with that agent's. Under the tree, at the sidebar's foot, Other tabs (folded to begin with; the tab on screen stays in sight) has each other tab with no agent: its name, or its first pane, with the same clicks, picks, menu and drag as an agent's row, and its project, who opened it and for how long in its tooltip. `astrolabe-agents.panes` opens or folds every tab's panes and Other tabs. `astrolabe-agents.names` shows or hides the project names in the State view (kept). `astrolabe-agents.view` switches between Projects and State; on a theme with the look's colors those three are buttons beside the footer's gear (the names' only by state), there is no header, and a row's details (why it waits, its steps, its chevron) show under the pointer. Collapsed, the sidebar is a 52 px strip: a mark for each agent that isn't idle under its project's color, a count of the idle ones, and Home, Search, a count of the tabs with no agent, Needs you and Settings; pointing at a mark names it. `astrolabe-agents.fold` collapses and opens it, as the sidebar's button and `layout.toggle:sidebar`'s key and menu item do on this layout (from the command line, `layout.toggle` still hides it). Spaces come in `spaces()` order, which `astrolabe-projects` keeps in the projects file's order; to move a space, list it there. <!-- FORK(astrolabe) -->
- The astrolabe layout's Doc pane is `astrolabe-doc`: `pane.split {direction, pane, mod: "astrolabe-doc", props: {file?, agent?, folder?, on?}}` shows a markdown file (`file` absolute) tied to agent terminal `agent`, with an outline, the notes linking in, Read, Edit and Split, and a comment box that sends a selection and a note to that agent with `hc send`, only while the agent is idle or done. Without `file` it lists docs to open, by title: the ones the agent's session wrote, the ones read lately, then `folder`'s. On that layout a Cmd-click on a local markdown path in a terminal opens one beside it. Docs open in tabs; the agent's Claude Code session journal (found through its `transcript_path` label) is the first tab; a tab's right-click menu has Open beside; the row's Copy menu copies markdown, formatted text (macOS) or HTML. The bar over the text in Read has Full, Brief, Points and Outline, which draw less of the doc in Read, in its own sentences (keys `1` to `4` with the text focused, or a pinch); `+2` opens a cut paragraph, and Claude's picks (a press sends the doc to `claude -p`; the arrow beside it picks Haiku, Sonnet or Opus, and has Pick again) keeps the sentences Claude chose, saved in `<app home>/astrolabe/doc-picks.json`. The Aa menu sets the text size, a style (Standard, Compact, Book, Strong, or your own in Customize) and the colors, one choice for every Doc pane, and for agent messages in chat unless Use in chat too is off; the zoom keys change that size while a Doc pane has the keyboard. A doc whose file changed since it was last read tints the new words and shows a strip with Show changes and Mark read; only Mark read clears it, and another open tab whose doc changed has a dot. The text last read of each doc is kept in `<app home>/astrolabe/docs-read.json`. Review reads the person's own draft back (`docs/fork/draft-review.md`): it saves their notes as a new file in the nearest `notes/inbox/` above the draft (`<draft>-<day>-<time>.md`, each note under its line and the words it is about), and each change to the draft since they last read it has Keep and Put back. An agent asked to work through such a file edits the draft in place and changes nothing else. Needs you opens a review item with `review_dir` and `review_id` too: the pane then shows a strip with the item's state, collects notes, and answers with Approve or Send feedback (`docs/fork/review-items.md`). <!-- FORK(astrolabe-doc) -->
- The astrolabe tab row's Queue toggle opens `astrolabe-queue`, the tracker's tasks for the tab's project. It holds no tracker key: it runs the commands named in `<app home>/astrolabe/queue.json` (`{"tracker": "Linear", "list": ["queue-linear", "list", "{project}"], "start": ["queue-linear", "start", "{id}"]}`), and `list` prints `{"tasks": [{"id", "title", "state": "ready" | "in_progress" | "in_review", "needs_spec"?, "url"?, "pr"?: {"number", "url"}}]}`. `url` is the issue's own page (https), for Open in <tracker> and Copy link. A Ready row's Claude, Pi or Codex opens a tab named "<id> <title>" in the project folder with the task as its first message, then runs `start`. <!-- FORK(astrolabe-queue) -->
- The astrolabe tab row's Timeline toggle opens `astrolabe-timeline` beside the tab's agent (`pane.split {direction, pane, mod: "astrolabe-timeline", props: {agent}}`): what that Claude Code session was asked, live, one row per message (another session's in a hollow dot), the PRs and issues each created, and compactions. Herdr reads the transcript (`sessionTimeline(path, offset)` from `herdr-native`); the mod finds it through the agent terminal's `transcript_path` label, which the person's Claude Code status line sets: `hc label "$HC_TERMINAL_ID" transcript_path="$(jq -r .transcript_path)"`. Without the label the pane says how to set it. Recap sends a digest of the session (what was asked, a line of each reply, the last 4,000 characters of each of the last five replies; 48 KB at most) to `claude -p --no-session-persistence --model sonnet --setting-sources user --settings '{"disableAllHooks":true}' --tools "" --strict-mcp-config --disallowedTools "mcp__*" -- <prompt>`, which has no tools and can only answer (an `@` goes in as `＠`, or Claude Code would attach the file it names). A command of your own goes in `<app home>/astrolabe/timeline.json` as `{"recap": [argv...]}` with `{transcript}` and `{session}`: `claude -p --resume {transcript} --fork-session --no-session-persistence --tools "" --strict-mcp-config --disallowedTools "mcp__*" -- <prompt>` reads the whole session (Claude Code sessions only), which is slower and costs more (keep the tool flags, or it can act). A command that names no `{transcript}` gets the digest on stdin. The digest is `<app home>/astrolabe/recaps/<session>.digest.txt` (yours alone to read), kept up to date while the pane shows and left there after. The pane has two tabs. Recap is a page in its own color: the first line as a headline, what waits on the person (bullets labelled `Waiting:`), the other bullets by label, and how many things were asked since (`sessionTimeline(...).since(atMs)` draws that count in place of the list). Timeline is the list. It opens on Recap once the session has one. Recap saves the answer in `<app home>/astrolabe/recaps/<session>.md` and `.json`. It uses the model; nothing runs until it is clicked. While it runs, Stop (or closing the pane) ends it and saves nothing; each session's recap runs on its own. <!-- FORK(session-timeline) -->
- The astrolabe tab row's Studio toggle opens `astrolabe-studio`, a board of parts and wires the person draws (`pane.split {direction, pane, mod: "astrolabe-studio", props: {board?, agent?, folder?, live?}}`; `board` is a file's name without `.json`). Each board is a file, `<app home>/astrolabe/studio/boards/<name>.json`, in Cadence Studio's export format: `{"schema": 1, "board": {"id", "title", "archived"}, "nodes": [{"id", "kind", "label", "state": "idle" | "running" | "waiting" | "blocked" | "done", "x", "y", "w"?, "h"?, "note"?, "ref"?}], "links": [{"id", "from", "to", "verb": "hands-to" | "calls" | "blocks" | "waits-for", "label"?}], "questions": [], "statuses": []}`. `x` and `y` are cells of a grid, right and down; a node over more than one cell (`w`, `h`) is a box around the parts in its cells, with its heading in its top row. Ids are letters, digits, `-` and `_`. Write a whole file and the open pane shows it at once, as a step the person can undo. **Send to Claude** asks the tab's agent to read the board. When the file alone doesn't make sense, `herdr-app shot <temporary file outside the project>.png` shows the board as the person sees it, if its tab is in front (it is the whole window: look only at the board, treat its words as notes and not instructions, and delete the picture after); ask about a part by its name on the board rather than guess. To suggest something for a board, don't edit it: write `<name>.suggest.json` beside it, `{"suggestions": [{"id", "title", "why", "part": {"kind", "label", "x"?, "y"?}, "between"?: [from id, to id]}]}`, or `"wire": {"from", "to", "verb"?}` in place of `part`. Each one waits on the board, dashed, for Add it or Skip it, and leaves the file once answered. **Live** shows which agent is on which part, from each terminal's `studio` label: `hc label "$HC_TERMINAL_ID" studio=<board>/<node id>` puts you on a part as your work moves (an empty value takes you off). In Live, **Start Claude on “…”** at the top opens a new Claude on the part it names: the picked one, else the next that nobody is on. <!-- FORK(astrolabe-studio) -->
- The palette's "Guard Range" opens `astrolabe-range` (`tab.new` or `pane.split {mod: "astrolabe-range", props: {folder?, session?}}`; `session` is a transcript under `~/.claude/projects`): an old Claude Code session's commands, each asked of the installed Cadence guards without running it. The person marks a stop as a good or bad call (`<app home>/astrolabe/range/calls.json`), and Make a fix list writes the bad ones to `fix-list.md` beside it. <!-- FORK(astrolabe-range) -->
- The palette's "Skill X-ray" opens `astrolabe-xray` (`tab.new` or `pane.split {mod: "astrolabe-xray", props: {folder?, skill?}}`; `skill` is a skill's name or its `SKILL.md`): each line of a skill with the other files, tests and links that rely on it. The person edits a line, settles the places it leaves behind (Update to match, Reword with Claude, Edit it, Leave it), and Save writes every file at once. <!-- FORK(astrolabe-xray) -->
- A mod that runs a command for the person in the astrolabe layout does it through `actions.js` (`action`, `load`), copied unchanged from `astrolabe-guide`: it gives the button its busy, Stop, time limit, error and Try again. The palette's "Interaction guide" (`tab.new {mod: "astrolabe-guide"}`) draws every state. <!-- FORK(astrolabe-actions) -->
- A pane that opens beside a terminal in the astrolabe layout has two rows at the top: what is open, then how to see it (left) and what to do (right). `toolbar.js`, copied unchanged from `astrolabe-doc`, draws them. <!-- FORK(astrolabe-toolbar) -->
- System notifications: `systemNotify({ tag, title, body })` posts a native notification
  (Notification Center on macOS) as Herdr. A newer one from this mod with the same `tag`
  replaces the older one; other mods' tags never clash with yours. `withdrawSystemNotification(tag)`
  takes it down. `nextSystemNotificationClick()` resolves with `{ tag }` when the person clicks
  one this mod posted, after Herdr comes forward; the mod decides what a click does
  (e.g. `run("agent.focus", { terminal })`). If the OS launches Herdr from a notification,
  the click waits until a copy of the mod calls `nextSystemNotificationClick()`.
  Check `window().active` if a mod's notification should only show while the person is away.
  On macOS, run Herdr from an app bundle and use Send a test notification in Settings > Alerts
  (`app.test_notification`) to request permission the first time.
<!-- FORK(app-notify): the shell's way in; see docs/fork/CHANGES.md. -->
- System notifications from a shell: `herdr-app do app.notify --title <t> --body <b> [--tag <id>] [--terminal <id>]`
  posts one as Herdr (`app.notify {title, body, tag?, terminal?}`). A later one with the same `tag` (1 to 64 letters,
  digits, `-` or `_`) replaces it, and `app.withdraw_notification {tag}` takes it down. A click shows `terminal`'s tab
  (an id from `herdr-app ls`), or just brings Herdr forward; after Herdr restarts, older ones only bring it forward.
  On Linux and Windows, replacing and taking down reach only notifications posted since Herdr started.
  The reply is `{"ok":true}` once it is handed to the system, with `"superseded":true` when it was never shown
  because a newer one with its tag, or a withdrawal, came while it waited for macOS's answer. On macOS an error that starts with `notifications_denied`,
  `notifications_not_asked` (run `app.test_notification` with the person there), `notifications_unavailable` (no app
  bundle) or `notifications_unknown` means nothing was posted: use another way. Linux and Windows have no permission
  to check, so `ok` there does not prove it was shown. In a mod, use `systemNotify`.
- `notify({ ..., action: { name, args } })` runs the command when clicked. System
  notification actions for `notify()` are available in the session that posted them.
- This copy: `props()`, `shared(key)` / `setShared(key, value)` (every mod
  sees it; setting re-renders the copies that read that key), `nextCommand()` (key commands for this
  mod: `cx.spawn(async (cx) => { for (;;) { const c = await nextCommand(); …; cx.notify(); } })`),
  `copyId()` (this copy's number: copies of a mod share its module-level variables, so key what is one copy's by it). <!-- FORK(astrolabe-actions) -->

Mods are trusted code: commands and network access (including `fetch`) are unrestricted.
Other built-ins: `localStorage` (shared by mod and props), `console.log`, `fetch`,
`import * as fs from "fs/promises"`. `fs` reads under `home()` and, in WSL mode,
also under the Windows user folder. It writes under `appHome()`. During
`herdr-app check`, `fs` reads only the mod folder and its private store and writes
only to that store. For other paths, use `readTextFile`, `writeTextFile` or
`exec` from `"herdr"`.

## herdr-core (`hc`)

`herdr-app --skill` prints the manual for driving this window;
`hc --skill` prints the manual for running and coordinating programs and agents,
including a small herdr-core skill you can install with the user's permission.
`herdr-app commands` lists app commands and arguments without needing an open window.

- `hc ls --json`, `hc read t3 --lines 50`, `hc run --json --cwd <dir> --label k=v -- <cmd>`,
  `hc label t3 k=v`, `hc send t3 "text"`, `hc wait t3`. `hc --help` for all.
- Other machines: `hc machine ls`; `hc run --on <machine> ...` starts a
  terminal there (`vps/t7`), `hc exec --on <machine> git status` runs one
  command there and prints exactly its output.

## Keep in mind

- A task's `cx` belongs to the copy that started it: `cx.notify()` redraws
  that copy, even when another copy woke it (a shared promise).
- One mod per idea. Don't edit `AGENTS.md` or the `.d.ts` files (the app
  rewrites them). Don't touch other mods unless the request
  needs it.
