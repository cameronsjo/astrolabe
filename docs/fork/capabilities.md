# What herdr-app can do, and what each thing costs

A reference for planning UI on this fork (Astrolabe and anything after it).
Every row says how hard a thing is, so a mockup can be checked against it
before anyone builds.

- **Checked against:** `origin/master` at `da03d96` (2026-12-03).
- **Sources of truth:** `defaults/AGENTS.md` (the app's own manual, written
  into `~/.config/herdr-app/` on every start), `defaults/herdr.d.ts` (the mod
  API), `docs/browser-*.md` (browser pane), `docs/fork/CHANGES.md` (every fork
  divergence). When this page and those disagree, they win. Fix this page.

## How to read the tiers

| Tier | What it means | Typical cost | Where it lives |
|---|---|---|---|
| **Easy** | JSON or a JavaScript mod. No Rust. Hot-reloads while the app runs. | Hours | `defaults/layouts/`, `defaults/mods/` |
| **Some work** | Needs a Rust change in the fork: a new native element, a host function, a window-level layer. Goes behind a `FORK(<feature>):` seam and passes macOS CI. | Days | `src/fork/`, `src/window/fork_*.rs`, plus a marked seam line |
| **Hard** | Fights the engine, the OS, or upstream's design. A new subsystem, an Apple entitlement, or a rewrite of something upstream owns. | Weeks, or not possible | n/a |

The fork's rule is **mod first** (see `CLAUDE.md`, "Merge-friendly by
construction"). A Rust change is only right when a mod truly can't do it.

## The building blocks

| Block | What it is | Example in this repo |
|---|---|---|
| **Layout** | One JSON file is the whole window: a tree of `row`, `column`, `stack` and `block` nodes, plus look (colors, radius, borders, background images, blur). | `defaults/layouts/astrolabe.json` |
| **Block** | A leaf that shows one thing: a mod, the active tab's panes, one terminal, the focused agent, or a browser page. | `"content": {"mod": "astrolabe-needs-you"}` |
| **Stack** | Shows one child at a time, with an optional tab strip. This is how a "panel" works. | `panel-body` stack (Files / Changes / Needs you) in `main.json` |
| **Floating block** | A mod drawn over a node, docked to an edge. Can be a drawer that peeks out on hover. | none shipped in astrolabe yet |
| **Pane** | A terminal on screen, or a mod beside terminals in a tab. Splits, zooms, closes, saved with its tab. | `markdown` mod pane, needs-you pane |
| **Pane header** | A mod drawn on every pane (title, branch, buttons). One copy per pane. | `pane`, `sheet-pane` |
| **Mod** | A JavaScript view that describes native GPUI elements. No HTML or CSS. Live data, commands, `exec`, `fetch`, files, shared state. | every folder in `defaults/mods/` |
| **Overlay** | A mod opened as a `dialog`, `popup` or free-floating `window`. A window can hold a mini layout, terminals included. | `move-pane`, `confirm`, `prompt` |
| **Background mod** (fork) | A mod copy with no block, loaded on every layout. Runs timers, watchers and commands, never drawn. | `astrolabe-needs-you` (Dock badge), `open-folder`, `name-sync` |
| **Browser page** (fork) | A real WKWebView placed over a block or pane. macOS only. | Astrolabe session and doc pages |
| **Native element** (fork) | A Rust-drawn element a mod can place but not control. | `approvalCard(id)` from `herdr-native` |
| **herdr-core (`hc`)** | The daemon that runs every terminal and agent. Survives the window closing. Any program can start, read, label and wait on terminals. | `hc run --label herdr.space=…` |

There is **no separate plugin system**. Layouts and mods are the unit. They
are shared as folders (herdr.dev/layouts, herdr.dev/mods), each with a
`RECIPE.md` another agent can rebuild from.

## Layout and panels

| I want to… | Tier | How |
|---|---|---|
| Move, resize, hide or restyle any region | Easy | Edit the layout JSON; it applies in a second. Clone shipped layouts first (`layout.clone`). |
| A sidebar with lists (spaces, agents, queue) | Easy | Column of mod blocks. Astrolabe already does this. |
| A right-side panel with tabs (Files / Changes / Needs you / anything) | Easy | A `stack` with a header. Add a child per tab. |
| A collapsible drawer that peeks from an edge | Easy | `floating` block with `peek`. |
| Settings toggles for a layout (compact mode, show/hide a region) | Easy | Layout `options` with `set` patches; they show in Settings > Look. |
| Own title bar, traffic-light position, frosted glass | Easy | Root `titlebar: "none"`, `traffic_lights`, `window_blur`. |
| Rounded card panes with gaps, a veil on unfocused panes | Easy | Tab block `pane` frame: `gap`, `corners`, `veil`, `header`. |
| A status bar | Easy | A thin block with a mod. `astrolabe-status` is one. |

## Mods: what they can and can't do

**Can (Easy):**

- Read live data: `spaces()`, `agents()` (status, why it needs you, stalled),
  `panes()`, `terminals()`, `browsers()`, `focused()`, `theme()`,
  `settings()`, `keys()`. Re-render happens on change; no polling needed.
- Run any app command (`run`), any program (`exec`, local or on another
  machine), and `hc`. Fetch URLs (`fetch`).
- Read files anywhere, write under the app home, watch a folder for changes.
- Share state between mods (`shared` / `setShared`), keep per-mod
  `localStorage`.
- Open dialogs, popups and windows; post toasts with a click action; set the
  Dock badge and the window title.
- Register palette entries and commands; take the keyboard when focused.
- Draw Markdown (`TextView.markdown`, selectable, with highlights), a code
  view or editor (`EditorState` with syntax colors, folding, soft wrap), lazy
  virtual lists, inputs, checkboxes, switches.
- Animate natively (`.frames`, `.spin`, `.loop`, `.transition`) without
  costing battery.
- Accept dropped files, start a file drag into a terminal.
- Show a live terminal inside a block or a window.

**Can't (Hard, by design):**

- HTML, CSS, a web view, Node APIs, `setTimeout`. A web page is a layout
  block, not something a mod draws.
- Hold a WebSocket or a streaming connection. `exec` is bounded (30 s
  default, 10 min cap). The workaround is a daemon that writes a file the mod
  watches, which is what the Astrolabe relay does with `state.json`.
- Draw outside its own block except through an overlay.
- Change how a terminal draws its text.
- Keep a secret or make a trusted decision. **Every mod in a window shares
  one JavaScript context**, so any mod can drive any other. That is why
  Astrolabe's Approve button is Rust, not JS.
- Talk to a browser page's JavaScript, or be called by it. There is no
  bridge in either direction. Pages and mods meet through a local server
  (the relay) and files.

**Watch out:**

- Every mod redraw redraws the whole window. A chatty timer costs real
  battery. Use native animation, and only redraw when data changes.
- Shipped mods and layouts are replaced on every start. Clone before you
  change one, or the edit moves to `<name>-edited`.
- `astrolabe-agents` and `astrolabe-menu` are whole clones of upstream mods.
  A test (`CLONED_FROM` in `scripts/fork-mods.test.ts`) fails when upstream
  changes the source, so the port is a known chore on each sync.

## Panes

| I want to… | Tier | How |
|---|---|---|
| A mod beside a terminal (viewer, board, chat transcript) | Easy | `pane.split {direction, mod, props}` or `tab.new {mod, props}`. |
| A Markdown file viewer that reloads on save | Easy | Shipped `markdown` mod. |
| Move a pane to another tab or space, park it, bring it back | Easy | Fork's `move-pane`, `smart-move`, `park-pane`, `parked` mods. |
| Peek at a sub-agent without giving it a pane | Easy | `terminal.peek`. |
| Agents that run outside Herdr show in the list | Easy | Write `outside-agents/<id>.json` as a heartbeat. |
| A pane that isn't a terminal or a mod (native video, a canvas) | Some work → Hard | Needs a native view like the browser. The browser took about 8,100 lines. |

## The browser pane (fork, macOS)

| I want to… | Tier | Notes |
|---|---|---|
| Open any web page in a pane or block | Easy | `browser.open {url, place, profile}`. Separate `person` and `agent` profiles. |
| A chromeless page for our own local app | Some work | Refused until a shipped surface needs one (CAM-2564): it then needs a trust check beyond the URL's shape. Never with the person profile. |
| Let a coding agent drive a page | Easy | `agent-browser`, after the person clicks Allow in the pane. |
| Pages that talk to mods, or mods that run page JavaScript | Some work | Needs a Rust script-message bridge. Not built. Today they meet through a local server. |
| React to a page's redirects after it loads | Some work | Needs a `WKNavigationDelegate` hook in Rust. Deferred from Astrolabe v1. |
| A browser on Linux or Windows | Hard | The engine is macOS WKWebView only. |
| Passkeys or security keys in a page | Hard | Needs an Apple-managed entitlement Herdr's team doesn't have. |
| `herdr-app shot` that shows the page | Hard | Shots render GPUI only; pages show as a placeholder. Use a screen recording. |
| A page that gets `cmd-w`, `cmd-1`… | Some work | Global keys always win today. |

## Agents, terminals and attention

| I want to… | Tier | How |
|---|---|---|
| Show agent status (working, blocked, done, idle) anywhere | Easy | `agents()`. Status comes from OSC 7501. |
| Say *why* an agent needs you, flag stalled ones | Easy | Fork's `FORK(attention)` fields on `agents()`. |
| Answer a blocked agent's prompt from outside its pane | Easy | Fork's `herdr-app approval` (cameronsjo/herdr-app#36). |
| Group or sort agents by repo, project, priority; a task line per agent | Easy | Labels (`task=`, `project=`, `repo`; the `threads` mod sets `repo` and `project`) and `astrolabe-agents` sorts. |
| Start an agent in a new tab with a first message | Easy | `tab.new {argv, task}`. |
| A trusted Approve button no mod can fake | Some work (done) | Rust `approvalCard` + review modal (`src/fork/astrolabe_*.rs`, about 1,800 lines). |
| Run agents as a separate macOS user or in a VM | Hard | CAM-1975. Outside the app. |

## Notifications and chrome

| I want to… | Tier | How |
|---|---|---|
| Toasts with a click action | Easy | `notify({…, action})`. Swap the toast mod per layout. |
| Dock badge count | Easy | `setBadge`. Only one mod should own it (today `astrolabe-needs-you`'s background copy). |
| Sounds on done / blocked | Easy | `playSound`. |
| macOS notification center, menu bar item | Some work | Not exposed to mods. A mod can `exec` a helper (for example `terminal-notifier`). |
| A modal above everything, mouse-blocking | Some work | Only Rust can paint above every mod. The review modal is the pattern. |

## Talking to other programs

| I want to… | Tier | How |
|---|---|---|
| Show data from a local daemon (relay, forgectl, Factory) | Easy | Daemon writes JSON to a folder; mod `watchFolder` + `readTextFile`. Or mod `fetch`es a localhost URL on a timer. |
| Send an action to a daemon | Easy | Mod `exec`s its CLI (fast, under 30 s). `astrolabe-ctl` is the pattern. |
| Stream tokens into a native GPUI view | Some work | No socket in mods. A daemon appends to a file the mod watches, and each update redraws the window. Fine for status, costly for 60 fps text. CAM-1900 is this question. |
| A rich, streaming chat view today | Easy | A browser page served by the relay (`/session/:id`). That's what Astrolabe ships. |
| Reach the app from a phone or another Mac | Hard | Needs a listener over Tailscale and a trust story. Astrolabe Phase 5, needs Cameron's go. |

## What Astrolabe uses today

| Astrolabe part | Built from | Tier it took |
|---|---|---|
| Cockpit layout (sidebar, tab row with pane toggles, status bar) | `astrolabe.json` + `astrolabe-tabs` (clone of `sheet-tabs`) | Easy |
| Agents list with repo sort and title-first rows | `astrolabe-agents` (clone of `agents`) | Easy |
| Needs-you queue, Dock badge, panel and pane copies | `astrolabe-needs-you` + background mod | Easy (background mods were Some work, once) |
| Approve / Deny that no agent or mod can fake | `approvalCard` + review modal in Rust | Some work |
| Rich session and doc views | Browser pages served by `astrolabe-relay` | Easy on the app side; the relay is its own repo |
| Network posture pill | `astrolabe-status` reading relay state | Easy |
| `astrolabe-channel` (coordinator policy per space) | Mod exists, **not named in the layout** | Easy to wire |

## Keeping this page current

Update this page in the same PR when any of these happen:

1. An upstream sync changes `defaults/AGENTS.md` sections "What you can and
   can't do", "Mods" or "The `herdr` module", or `herdr.d.ts` gains or loses
   a function.
2. A fork PR adds a Rust seam that mods can use (a host function, a native
   element, a window layer). Move the row from Some work to Easy.
3. A browser gap in `docs/browser-*.md` closes or opens.

Then bump the **Checked against** line at the top.
