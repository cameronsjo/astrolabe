<!-- FORK(readme): this section is the fork's; everything from "# Herdr" down is upstream's README, unchanged. -->
# Astrolabe

Astrolabe is a Mac app for running many coding agents at once. It shows what each one is doing, brings the ones that need you to the front, and puts the plan, the diff and the chat beside the terminal they belong to.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/fork/images/home-light.webp">
  <img alt="Home: the agents that need you, every agent by project with its step line, and each project as a constellation" src="docs/fork/images/home.webp">
</picture>

It is a personal fork of [Herdr](https://github.com/herdrdev/herdr-app), the desktop app for terminals and coding agents. It works with Claude Code, Codex and Pi, and ships as `Astrolabe.app`, signed and notarized, on [Releases](https://github.com/cameronsjo/astrolabe/releases). Some features came from an earlier fork of the Herdr terminal app, [cameronsjo/herdr](https://github.com/cameronsjo/herdr). A weekly job merges upstream's changes in; nothing here goes back upstream.

The screenshots are the real app with made-up projects. They show the Astrolabe layout and theme, which you [switch on after installing](#install-on-a-mac). [What the fork changes](#what-the-fork-changes) lists everything else, and [upstream's own README](#herdr) is at the end, left as it is.

## What the Astrolabe layout does

### See what an agent was asked, beside its terminal

![A Claude Code terminal with the Timeline pane beside it](docs/fork/images/timeline.webp)

**Timeline** lists what the session was asked, live, with the PRs and issues it made. **Recap** sends a short digest of the session to a tool-less Claude for a summary. In the Astrolabe theme, an agent's planned steps show as a line on Home and in its pane header, and in its sidebar row when you point at it.

### Answer the ones that need you

![Home with its lists: what is stopped on you, what can wait and what is parked](docs/fork/images/needs-you.webp)

**Home** lists what is stopped on you first: approvals, questions, plans to review and stuck agents. What can wait and what is parked sit below. The Needs you row in the sidebar goes there and back. `cmd-shift-j` opens it when an approval or a plan is waiting, and otherwise jumps to the agent that has waited longest.

### Approve a plan, or send it back with notes

![A plan open in the Doc pane, with Keep planning and Approve](docs/fork/images/plan.webp)

**Doc** opens markdown beside its agent, with the session's journal as the first tab. Select words to pin a note to them, then approve the plan or send your notes back. For long documents it can show the full text, a brief, the points or just the outline. It also marks what changed since you last read a file. [Review](docs/fork/draft-review.md) reads back something you are writing yourself.

### Chat, or drop to the terminal

![A chat with an agent: its edits, its steps and a network approval](docs/fork/images/chat.webp)

**Chat** shows a session as a conversation, with edits, test runs and approvals in line. It works for sessions started through the [Astrolabe relay](astrolabe/), the background service that comes with the app. You can flip the pane between Chat and Terminal.

### Review the work

![The Diff pane with the branch's commits as stops on a line](docs/fork/images/diff.webp)

**Diff** shows a PR or branch by file, with its commits as stops on a line and a ring where you last looked. Click a line to send the agent a note, or merge from the pane.

### Watch the limits

![The limit window as a night sky, with each agent's context and spend](docs/fork/images/usage.webp)

**Usage** (called Cost in other themes) shows today's spend, each agent's context, and whether your pace fits the limit window. It warns past 80% and 95%, and keeps a history by project, PR, session, day and model.

### Draw how the work moves

![A Studio board in Live, with one agent working and one waiting for an answer](docs/fork/images/studio.webp)

**Studio** is a board of parts and wires you draw. **Live** shows which agent is on which part, and which one waits for you.

### And the rest

- **Sidebar.** One tree of projects, tabs and agents, or the same agents grouped by state. Pin one to keep it on top, or pick several rows to move them together.
- **Queue.** The project's tracker tasks, from a command you configure, with a button to start an agent on one.
- **Files.** The project's files, with the ones this branch changed marked.
- **Browser.** Real web pages in a pane, in tabs, which stay signed in after a restart. Type an address or a search on Home, or make Astrolabe your Mac's web browser. An agent can use a separate test browser once you allow it.
- **Capture.** `cmd-shift-k` jots down a thought, or hands it to a new agent.
- **Stop.** `cmd-.` stops what the focused pane is doing. In a terminal it does nothing.

## Install on a Mac

Astrolabe works on its own; you don't need upstream's Herdr. The install commands in upstream's README install upstream's app, not this one.

1. Get the build, one of two ways:
   - **Download it.** Each merge to `master` publishes a signed, notarized build as a `browser-<sha>` prerelease. On a Mac with no checkout, install it once into `~/Applications`; it then updates itself ([details](docs/browser-dev.md#another-mac-no-checkout)).
   - **Build it.** Run `just bootstrap` once: it installs what the build needs (the `vendor/ghostty` submodule, CI's Rust and Zig, `just`) through rustup, mise and Homebrew, and prints the command for anything it can't install. Then run `just browser-build --webkit --release`, then `bash scripts/browser-daily on` to make it your everyday app ([details](docs/browser-dev.md#as-your-everyday-herdr)).
2. Open it (`browser-daily on` already did). If `herdr-core`, the program that runs the terminals, isn't on this Mac yet, the first screen offers to install it.
3. A new install opens on Home, in the Astrolabe layout. If upstream's Herdr was opened on this Mac first, Astrolabe starts with a copy of its settings and layout instead, so Home may not show: `cmd-shift-l` cycles layouts.
4. For the look in the screenshots, pick the `astrolabe-dark` and `astrolabe-light` themes in Settings. A new install starts in the Artificer theme.

Install upstream's Herdr only if you want an app to switch back to, and open Astrolabe first. From a checkout, `bash scripts/browser-daily off` quits Astrolabe and opens `/Applications/Herdr.app`. Upstream's `curl` installer puts Herdr in `~/Applications`, where that command doesn't look, so use its DMG.

The Astrolabe relay (the background service behind the Chat pane and approvals) lives in [`astrolabe/`](astrolabe/), with its own build steps in its README. The released app carries it and installs it itself.

## Updates

The app updates itself. It downloads a newer build in the background and shows a **Restart** prompt. The new build goes in when you click it, when you quit the app, or at the next start after a crash, and your terminals keep running ([details](docs/browser-dev.md#keeping-it-current-the-apps-updater), including how to remove the old `daily-update` agent).

## Runbooks

Step-by-step pages for the jobs that come up most, each short enough to follow alone: [docs/fork/runbooks/](docs/fork/runbooks/).

## Status-line labels

Some panes need numbers only your agent knows. They read them from terminal labels that your Claude Code status line sets with `hc label`. Without them, those panes show a dash or a hint.

| Label | Claude Code status-line field | Used by |
|---|---|---|
| `transcript_path` | `transcript_path` | Timeline, Doc journal, step lines (Astrolabe themes) |
| `context_pct` | `context_window.used_percentage` | Cost, pane header |
| `cost_usd` | `cost.total_cost_usd` | Cost |
| `limit_pct` | `rate_limits.five_hour.used_percentage` | Cost |
| `limit_reset` | `rate_limits.five_hour.resets_at` | Cost |
| `cache_until` | `prompt_cache.expires_at` | Agents list cache timer |

A status-line script can publish them before printing its line. This one runs on the stock macOS bash:

```bash
#!/usr/bin/env bash
json=$(cat)
if [ -n "${HC_TERMINAL_ID:-}" ]; then
  labels=()
  while IFS= read -r kv; do labels+=("$kv"); done < <(jq -r '{
      transcript_path: .transcript_path,
      context_pct: .context_window.used_percentage,
      cost_usd: .cost.total_cost_usd,
      limit_pct: .rate_limits.five_hour.used_percentage,
      limit_reset: .rate_limits.five_hour.resets_at,
      cache_until: .prompt_cache.expires_at
    } | to_entries[] | select(.value != null)
      | "\(.key)=\(.value | tostring | gsub("\n"; " "))"' <<<"$json")
  [ ${#labels[@]} -gt 0 ] && hc label "$HC_TERMINAL_ID" "${labels[@]}" >/dev/null 2>&1
fi
jq -r '.model.display_name' <<<"$json"
```

The step lines also need a task list, which Claude Code gives newer models only when `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` is set where it starts.

Only plain numbers in range count, so a missing or odd value shows a dash, never a wrong figure. The full rules are in [`defaults/AGENTS.md`](defaults/AGENTS.md).

## What the fork changes

### A web page in a pane (macOS)

- **Browser pane.** Open a real web page beside your terminals, using the Mac's own WebKit engine (a Chromium build is also there, off by default). It saves as an ordinary mod block, so a stock Herdr shows it as a mod that didn't load instead of failing to load the layout.
- **Agents can drive it, with your say-so.** A coding agent in a Herdr terminal can read and click a page in a separate test profile through [agent-browser](https://github.com/vercel-labs/agent-browser), but only after you click **Allow agent…** and confirm. **Stop agent** cuts it off. The agent always reaches the window that holds its terminal now, even after the terminal moves.
- **It keeps you signed in.** Sites that forget you when a browser quits still know you after the app restarts or updates. `browser.keep_sign_ins: false` in `settings.json` turns it off.
- Details: [design and security model](docs/browser-prototype.md), [building and running it](docs/browser-dev.md), [moving to upstream's browser when it ships](docs/browser-transition.md).

### Knowing which agents need you

- **Why an agent needs you.** The "Needs you" badge says why when the agent reports it: Approval, Question, Sign in or Error.
- **Flag a turn that ends with a question.** A hook or script can mark an agent that finished but is waiting on you in words, so it doesn't sink among the done ones. An agent stuck on the same screen for too long can show as Stalled (off until you turn it on). [More](docs/fork/attention.md).
- **Answer approvals from outside the pane.** The fork's `herdr-app` command gains `approval show t3`, which prints the prompt a blocked agent is showing, and `approval answer t3 deny --token …`, which denies a permission prompt (a question takes an option's number instead), from a shell, a script or another device, without pressing keys blind. [More](docs/fork/approval.md).
- **Decisions pane.** When Claude asks a batch of questions through cadence's ask-questions flow, the cards open in a Herdr pane beside its terminal instead of a browser tab. Pick options, compare, add notes, review and send.

### The agents list

- **Task line.** `hc label <terminal> task="…"` shows a short line under an agent's row saying what it is on.
- **Names.** An agent started with a name shows that name in its row.
- **Needs-you view.** A sort that shows only the agents waiting on you.
- **Grouped by project.** A sort that groups agents under a `project` label, across spaces.
- **Agents running elsewhere.** A program outside Herdr's terminals can show up in the list by writing a small status file, under "Elsewhere".

### Spaces and tabs

- **Move a tab to another space**, panes and running terminals included, and **merge two spaces** into one (`tab.move_to_space`, `space.merge`).
- **Open a folder's existing space.** The `open-folder.open:<folder>` command (run with `herdr-app do`) goes to the space already working in that folder instead of making a second one.
- **Move a repo's worktree spaces as one group** with `space-groups.up` and `space-groups.down`.
- **Move a pane to another tab or space** from the move button in its header (or the `move-pane` and `smart-move` mods on a key), and **park a pane** with its terminal still running (`park-pane`; `parked` lists them).
- **A named agent names its tab**, and the tab follows when the agent's name changes. With no named agent, the first agent's first task gives the tab a short name, once. A tab you renamed yourself is left alone.
- **A new session goes to its repo's project** by itself, once, soon after its terminal opens. A tab you move yourself stays put; `auto-sort.off` turns it off.
- **Agents are labeled with their repo and thread** by themselves: the git repo they work in, a thread from your rules in `threads.rules` in the app's folder, and an Antigravity session's conversation title. `threads.preview` shows what it would set.
- **Extra environment variables for an agent**: start it with `argv: ["env", "KEY=value", "claude"]`; no shell quoting involved.

### Command palette

- **Mods can add their own commands** to the palette by listing them in their `mod.json`.
- **One row per direction family.** "Split pane…", "Focus pane…" and "Swap pane…" open a small chooser where an arrow key picks the direction.

### Look and settings

- **Artificer theme**, dark and light, is the default for layouts that don't name their own theme.
- **Astrolabe theme**, dark and light, is the second pair, with its own home, chat, diff, queue and usage screens.
- **Font picker lists every font.** Upstream's shows only the first 200 font families unless you search.

### Under the hood

- **Background mods.** A mod can run with nothing on screen, which is what the folder, worktree-group, tab-name, project-sort, agent-label and outside-agent features above use.
- **Release on merge.** Each change merged to `master` is built on GitHub's Mac runners, signed with the fork's Developer ID and notarized, and published as an attested prerelease. CI checks the attestation and that the commit's tests passed before it points the app's update feed at the build. The app downloads it, checks its sha256, signature and notarization, and swaps it in when you click **Restart**, when you quit the app, or at the next start after a crash.
- **Weekly upstream sync.** A scheduled Claude session reviews upstream's new code for supply-chain risk before running any of it, then merges it in. A clean sync merges itself once tests pass. One with conflicts or a workflow change waits for a person, and a security concern stops the sync and opens an issue. [How it works](docs/fork/weekly-sync.md).
- **Extra CI** for what upstream's doesn't test: the WebKit browser build on macOS and the fork's own mods.

## Where the docs live

- [`defaults/AGENTS.md`](defaults/AGENTS.md): every command, mod and label, fork ones included. Agents read it.
- [`docs/fork/CHANGES.md`](docs/fork/CHANGES.md): the fork ledger, every difference from upstream with the files it touches.
- [`docs/fork/`](docs/fork/): how sync, attention, approvals, auto-merge and the UI screenshots on PRs work.
- [`docs/browser-dev.md`](docs/browser-dev.md): building, running and updating the fork's app.
- [`astrolabe/`](astrolabe/): the relay, with its own README and AGENTS.md.
- [CLAUDE.md](CLAUDE.md): the rules for keeping syncs easy.

---

# Herdr

Herdr is a desktop app for terminals and coding agents. Keep work in spaces, see which agents need you, and leave terminals running when you close the window.

## Install

### Linux and macOS

```sh
curl -fsSL https://releases.herdr.dev/app/install.sh | sh
```

Linux needs a desktop session and a working Vulkan driver. macOS builds are available for Apple Silicon; Intel Mac users can [build from source](#build-from-source). Linux builds are x86-64 and ARM64.

The installer adds Herdr to your apps and puts the command in `~/.local/bin`.
Add that folder to your PATH if the installer asks.
On macOS the app lives in `~/Applications/Herdr.app`.
For drag-and-drop installation on Apple Silicon, download [Herdr.dmg](https://releases.herdr.dev/app/Herdr.dmg) and drag Herdr to Applications.

On macOS (Apple Silicon), you can also install with [Homebrew](https://brew.sh/):

```sh
brew install --cask herdr-app
```

### Windows

Run in PowerShell on x64 Windows with curl and tar installed (Windows 10 1803 or newer):

```powershell
irm https://releases.herdr.dev/app/install.ps1 | iex
```

Herdr appears in the Start menu. The installer adds `%LOCALAPPDATA%\Programs\herdr-app` to your user PATH. Open a new terminal to pick it up.

The shell and PowerShell installers download and run code. Read the [shell installer](distribution/install.sh) or [PowerShell installer](distribution/install.ps1) first if you prefer.
They also install [herdr-core](https://github.com/herdrdev/herdr-core) if it is missing.
The app can help install or update a core it cannot use.

On Windows, uninstall Herdr from **Settings → Apps → Installed apps**.
Your settings, mods, and herdr-core are kept (to remove herdr-core too, close your terminals and delete `%LOCALAPPDATA%\Programs\herdr-core`).

## Find your work

A **space** holds work on one machine, usually in one repo. Each space has **tabs**. Split a tab into **panes** to put terminals or mod panels beside each other.

An unnamed space follows its first terminal's folder. Name a space or tab when you want a label that stays.
New tabs start in the focused terminal's folder.

The agents sidebar brings agents from your spaces into one list, including workers started by another agent.
Agents that report status show as:

- **Working:** still busy.
- **Blocked:** waiting for you.
- **Done:** finished while you were looking elsewhere.
- **Idle:** not working, or a finished agent you have looked at.

Click an agent to see it. A worker without a pane opens in **peek**, over your tab. Keep it as a tab if you want it beside your other work.
Ctrl-click a live terminal address in terminal text to peek at it; use Cmd-click on macOS.
An address such as `t7` means a terminal on the same machine as the terminal showing it. `vps/t7` names one on another machine.

The window arranges terminals. The core runs them.
Closing the window leaves them running; closing a pane or tab ends its terminals.
After a reboot or core crash, kept panes come back in their last folders.
A program that tells the terminal how to resume it ([OSC 7577](https://www.superlogical.com/rex/docs/build/program-resume), pi does) starts again there; other panes get a fresh shell.

## Work on another machine

Add an SSH machine from Settings → Machines or the sidebar's Add machine action.
Pick a host from your SSH config or type how SSH reaches it.
Spaces on that machine run their terminals there, not on your computer.

Each machine keeps its spaces, tabs and splits in its core. Connected screens share that structure and the live terminals, but keep their own focus and zoom.
Remote work keeps running when your local window closes or your laptop sleeps, as long as the remote machine and core stay up.

## Make it yours

Open the command palette to find an action by name, or open Settings to change fonts, colors, sounds and other preferences.
Settings > Look also adjusts terminal line height, cell width and scroll speed. All default to 100%; layouts can override them with `terminal_line_height` (0.8–2), `terminal_cell_width` (0.8–2) and `terminal_scroll_speed` (0.1–5).
The built-in layouts include Herdr, Terminals and Herdr 98.
A **layout** arranges the window. **Mods** are small JavaScript programs that draw its panels, menus and dialogs.

Duplicate a shipped layout or mod before changing its structure or code. Your copies stay yours; Herdr updates the shipped ones on start.
Save a personal layout, mod or key file and the window reloads it.
A broken edit keeps the last good version and reports the error.

Ctrl+Shift+P shows every command and its key (Cmd+Shift+P on macOS). Change any key in `keys.json`; see [the keys section](defaults/AGENTS.md#keys-keysjson) of the mod guide for the format, including JSON objects for named, typed command arguments.

On macOS, Cmd+A selects the terminal's whole screen and scrollback, ready for Cmd+C.
In vim and other alternate-screen apps, it selects only that screen.
Linux and Windows keep Ctrl+A for the shell; bind `terminal.select_all` in `keys.json` if desired.

[Layouts and mods](docs/mods.md) · [Commands](docs/commands.md)

## Updates and privacy

Settings → Updates lets you choose Automatic, Notify only, or Off. Automatic checks hourly, downloads updates, and applies them on quit or restart. Notify only checks hourly and lets you choose when to download and restart. Off checks only when you click Check now. Your terminals keep running through an update.
Package managers can set `HERDR_APP_NO_UPDATE=1` to disable in-app updates.
On macOS, Finder and Dock launches don’t inherit shell environment variables. Set `"updates": "off"` in `settings.json` to turn off automatic updates for GUI installs, including Homebrew casks.
What's New opens after select updates and is available from the command palette.
Builds from source do not update themselves.

Astrolabe never sends usage data. <!-- FORK(no-telemetry) -->
Mods are trusted code, not sandboxed extensions. Read [security and privacy](docs/security.md) before installing someone else's mod.

## For agents

```sh
herdr-app --skill
```

This prints the agent guide for driving the window. The herdr-core skill points agents here.
Use herdr-core for running and coordinating programs; use the app to change what you see.

```sh
herdr-app ls
herdr-app status
herdr-app commands
```

The first two inspect the open window. The command list also works without one.
See the [command reference](docs/commands.md) for arguments.

## Build from source

For bugs, mod API requests and code contributions, see [Contributing](CONTRIBUTING.md).

Clone this repo with its submodules. Use Rust 1.95.0 and Zig 0.16.0, the versions used in [CI](.github/workflows/ci.yml).
Linux needs the development packages listed in that workflow.

```sh
git clone --recurse-submodules https://github.com/herdrdev/herdr-app.git
cd herdr-app
just build
just test
just install
```

Install [just](https://github.com/casey/just) to use these recipes.
The platform installer builds a release and adds the app to your desktop.
On Linux it links to this checkout, so keep the checkout in place.
Quit and reopen Herdr to use the new build.

Documentation checks also need [Bun](https://bun.sh): `just docs-check` checks generated pages and CLI examples; `just docs-generate` refreshes the reference pages.

To compare drawing changes on Windows, Linux or macOS, run the same fixed workloads against each build:

```sh
python scripts/bench.py --bin <app executable> --set spinners --seconds 20
```

The runner requires `hc` on PATH and uses the Python executable running the script. It prints a unique artifact folder with the run settings, counters and results, then stops its private app, terminals and core. Every set uses Python fixture programs; the default set’s TUI workload replaces historical `btop` measurements. `--only spinners` measures just the quiet native spinner scenario. `--set titles` runs eight agents whose titles spin after a prefix (`π ⠹ task`) on the main layout. Keep the window visible and the display awake, and compare the same window activity and display settings; inactive windows may draw at a lower rate. Windows records visibility, foreground activity and display Hz at each measurement boundary; other platforms mark these observations unavailable. Visibility does not establish occlusion. Draws are window render calls. Render-to-paint elapsed time stops before scene finalization, backend drawing, uploads and presentation; it is separate from OS process CPU time. Neither measures physical presentation or the FPS HUD’s derived MAX FPS.

`python scripts/bench_compare.py ghostty --root <artifact folder>` reuses a run’s fake agent for the macOS comparison. Benchmark checks: `python -m unittest discover -s scripts -p test_bench.py`.
