# Panel bench: which panels lag

`scripts/fork/panel-bench` opens each Astrolabe panel in the real app, beside an agent, and measures the main thread's work. It answers "which panel is slow, and is it JavaScript or Rust?" with numbers (Linear CAM-3349).

## Run it

On your own Mac, with an app built from a checkout that has `FORK(panel-bench)`:

```bash
bash scripts/fork/with-toolchain cargo build --release --locked && scripts/fork/panel-bench
```

In CI, `.github/workflows/fork-panel-bench.yml` runs it on Linux and macOS when the bench changes, or by hand:

```bash
gh workflow run fork-panel-bench.yml -R cameronsjo/herdr-app --ref <branch>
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
- **Whether a 1,200-line file opens in Diff at all.** The pane's script gets 500 ms at a time and is stopped without a word when it runs over, so a long diff can stay on "Loading…". `big_diff` has the answer and what the app logged.

`no-chrome` and `none` are the floor: one terminal without and with the astrolabe layout around it.

## What it can't tell you

- **GPU time and dropped frames.** A CI Mac is a virtual machine with a virtual GPU and a 60 Hz display. A frame that is cheap on the main thread can still arrive late.
- **120 Hz, trackpad momentum and how it feels.** The wheel events are even steps, not a finger.
- **Your data.** The fixtures are a 1,500-line plan, a 40-file branch, a 120-turn chat and 31 agents.
- **Chat on your own Mac**, unless you name a session: Chat reads the account's real relay, so the stand-in relay runs only on CI. `--chat-session <id>` with `--bin ~/Applications/Astrolabe.app/Contents/MacOS/Herdr` opens a real one, and measures everything but `live`.

## How it works

The app writes per-second totals when `HERDR_APP_BENCH=<file>` is set (`src/bench.rs`, upstream's). `src/fork/panel_bench.rs` adds each frame's own time and each `watchFolder` wake in `<file>.panels`. Both are off otherwise.
