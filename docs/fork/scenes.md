# Pane setups

A pane setup is a saved arrangement of a tab's panes: the agent on the left, and what is beside it. Each project keeps its own, up to nine. `⌥⌘1` to `⌥⌘9` show them on a Mac; anywhere, **Pane setups: choose one** in the palette shows their pictures to click.

Every project starts with three:

| Key | Setup | Beside the agent |
|---|---|---|
| `⌥⌘1` | Build | a terminal |
| `⌥⌘2` | Review | the diff, over a web page (a web page only where Astrolabe has browser panes) |
| `⌥⌘3` | Write | a document |

## What a switch does

- **The agent stays put.** It keeps its place on the left and its width. If the tab has no agent, its first terminal stays.
- **Nothing closes.** A pane the setup doesn't use goes off screen and keeps running. The pictures say so for a moment: "The terminal is off screen and still running."
- **A missing pane opens.** Build in a tab with no second terminal starts one in the agent's folder.
- **A pane off screen comes back when it is wanted**: choose its agent in a list, answer its toast, or press its button in the tab row.

`⌃1` to `⌃9` still pick the project. The same setup key opens each project's own setup.

## When a setup changes

Close or open a pane and a strip asks what to do: **Keep it**, **New setup** or **Put it back**. Leave it and nothing is lost: the change waits in that tab until you answer. A divider you drag is just remembered.

The palette also renames and removes the setup shown (**Pane setups: rename this one**, **Pane setups: remove this one**). A removed setup has Undo.

## For scripts and agents

The commands, the files and the code call a pane setup a scene. `herdr-app do scene.show '{"index":2}'` shows one in the calling terminal's tab (`index` is a number or a name). It answers with `missing`, the panes it couldn't open. Changing the saved scenes is the person's: `scene.keep`, `scene.new`, `scene.back`, `scene.name` and `scene.remove` are refused on the control socket. `panes()` says `hidden: true` for a pane that is off screen.

## How it works

- The scenes are the shared value `astrolabe.scenes`, by machine and folder, so a project opened again has them. A web page is saved as its scheme and host only.
- A pane off screen is upstream's `hidden` node, directly under the tab's root. Upstream draws no hidden node and keeps its terminal and mod copy, so nothing is parked or restarted.
- `src/fork/scenes.rs` is the tree work, `src/window/fork_scenes.rs` the commands, and `defaults/mods/astrolabe-scenes/` the pictures and the strip.
