# Panel bench: which panels lag

`scripts/fork/panel-bench` opens each Astrolabe panel in the real app, beside an agent, and measures the main thread's work. It answers "which panel is slow, and is it JavaScript or Rust?" with numbers (Linear CAM-3349).

## Run it

On your own Mac, with an app built from a checkout that has `FORK(panel-bench)`:

```bash
bash scripts/fork/with-toolchain cargo build --release --locked && scripts/fork/panel-bench
```

In CI, `.github/workflows/fork-panel-bench.yml` runs it on Linux and macOS when the bench changes, or by hand:

```bash
gh workflow run fork-panel-bench.yml -R cameronsjo/astrolabe --ref <branch>
```

The tables are in the run's summary, with the errors the app logged for each panel: a panel that can't draw its rows looks fast. `results.json`, every frame's time and a shot of each panel are in its artifacts.

It uses a temporary app home and core session, as `scripts/bench.py` does. Keep the window on screen and leave the mouse alone while it runs (about 15 minutes; `--only doc,chat` is shorter). On macOS the terminal you run it from needs Accessibility permission, because the wheel events are real ones.

## What it measures

| Phase | What happens |
|---|---|
| `rest` | Nothing. A panel that costs anything here burns battery for no reason. |
| `scroll` | Wheel events over the panel, 2 s down, 2 s up (up first where the panel opens at its end). |
| `stream` | The agent in the pane beside it prints 20 lines a second under a spinner and updates its cost labels every 2 s. |
| `both` | Scroll while that agent streams: the closest to a busy day. |
| `live` | The panel's own content grows (Chat, Doc and Timeline only). |

- **Main ms/s**: CPU time of the app's main thread per second. It covers everything there: scripts, layout, paint and handing the frame to the GPU.
- **Frame p50 / p95 / max**: from the window's render to the end of its paint, per frame. 8.3 ms is the whole budget at 120 Hz, 16.6 ms at 60 Hz.
- **Redraws, script renders, rebuilds**: counts. They don't depend on how fast the machine is, so compare these first when two runs disagree.
- **What a relay write costs**: the background Needs you copy watches the relay's whole state folder, so every line the relay appends to `events.jsonl` can wake it. The last table counts those wakes and what each write adds to the main thread.
- **How long the Diff pane took to open**: it draws nothing until its last git question is answered, so the bench waits for that before it measures. `diff_loads` in `results.json` has the time of each question.
- **Whether a 1,200-line file shows in Diff at all.** The pane says nothing when its script is stopped (500 ms at a time) or a row throws, so the bench reads the app's log: `big_diff` has the answer and what was logged.

`no-chrome` and `none` are the floor: one terminal without and with the astrolabe layout around it.

## What it can't tell you

- **GPU time and dropped frames.** A CI Mac is a virtual machine with a virtual GPU and a 60 Hz display. A frame that is cheap on the main thread can still arrive late.
- **120 Hz, trackpad momentum and how it feels.** The wheel events are even steps, not a finger.
- **Your data.** The fixtures are a 1,500-line plan, a 40-file branch, a 120-turn chat and 31 agents.
- **Chat on your own Mac**, unless you name a session: Chat reads the account's real relay, so the stand-in relay runs only on CI. `--chat-session <id>` with `--bin ~/Applications/Astrolabe.app/Contents/MacOS/Herdr` opens a real one, and measures everything but `live`.

## How it works

The app writes per-second totals when `HERDR_APP_BENCH=<file>` is set (`src/bench.rs`, upstream's). `src/fork/panel_bench.rs` adds each frame's own time and each `watchFolder` wake in `<file>.panels`. Both are off otherwise.

## One mod by size

The panel bench times the whole app at the fixture's 31 agents. `crates/herdr-shell/src/tests/fork_mod_cost.rs` (`FORK(mod-cost)`) loads the shipped sidebar, `astrolabe-agents`, under a stand-in `herdr` module and times its script render, its materialize and a frame that reuses the description, at any number of agents. It runs on Linux, without the app:

```bash
cargo test -p herdr-shell --release --features render-test-support fork_mod_cost_sidebar_by_size -- --ignored --nocapture --test-threads=1
```

- `render-test-support` raises the render budget to 400 ms, so a size past the app's 50 ms is measured, not cut off. The table marks a render over 50 ms.
- `FORK_MOD_COST_SIZES=31,100,300,600` picks the sizes.
- `FORK_MOD_COST_MODS=<folder>` loads the mod from another `defaults/mods` folder, so the commit before a change runs in the same build: `git archive origin/master defaults/mods/astrolabe-agents | tar -x -C /tmp/base --strip-components=2`, then `FORK_MOD_COST_MODS=/tmp/base`.
- `fork_mod_cost_sidebar_tree`, with `FORK_MOD_COST_DUMP=<folder>`, writes what the sidebar draws and what it asks the app to do for twelve fixtures: the bench's own at 31, 100 and 300 agents, and a richer 60-agent account (shared tabs, helpers, a crashed row, chats, picks, the rail, the State view, both themes). Run it on both sides of a change made for speed and `diff -r` the folders: they must match.
- `fork_mod_cost_profile`, with `FORK_MOD_COST_N=<agents>`, is for `valgrind --tool=callgrind`.

What the sidebar's render cost on 2026-12-26 (a Linux cloud machine, four shared CPUs; best of three runs of five batches), before and after the change that cut its repeated host reads and its lookups across every agent (it draws the same description):

| Agents | Before | After |
|---|---|---|
| 31 | 5.4 ms | 4.5 ms |
| 100 | 16.7 ms | 13.9 ms |
| 300 | 52.6 ms | 44.5 ms |
| 600 | 125 ms | 91 ms |

Materialize and the frame don't change with it: about 6 ms and 18 ms at 300 agents. About a tenth of a render is the host reads (`agents()`, `terminals()`, `panes()`, `spaces()`); the rest is the script describing each row, about 0.15 ms an agent.
