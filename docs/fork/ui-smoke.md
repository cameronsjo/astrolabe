# UI smoke run

To check one pull request: [Check a UI change](runbooks/check-a-ui-change.md). This page says how the run works.

Every PR that can change the app runs it and shows what it looks like. Nobody
has to open the app to see a change. A PR that touches only fork docs, fork
scripts, the relay or fork workflows takes no shots and gets no comment
(`.github/workflows/fork-ci-scope.yml`): its app is master's.

## What runs

`.github/workflows/fork-ui-smoke.yml` has two jobs:

1. `shots` (read-only token, `ubuntu-24.04`) builds the app, installs
   upstream's `herdr-core` (sha256-checked against `core/latest.json`), and runs
   `scripts/fork/ui-smoke`.
2. `post` (write token, runs no PR code) keeps PNGs that are really PNGs, puts
   them on the `ui-shots` branch under `pr-<n>/`, and edits one PR comment
   (marked `<!-- fork-ui-smoke -->`) to show them. Fork and Dependabot PRs
   get no comment (their token is read-only); their shots are in the run's
   `ui-smoke` artifact. `ui-shots` keeps every run's commit, so old comments
   still show their images; it grows by about 3 MB a run.

`scripts/fork/ui-smoke` starts the app in the headless sandbox
(`scripts/sandbox`: Weston + Xwayland) with fixture state, runs each step
through `herdr-app do`, and saves `herdr-app shot` after it. A step fails when
its command fails or `herdr-app status` lists an error (a mod, layout,
settings or keys error). The run's summary has the step table; the artifact
also holds `app.log`, `weston.log`, `ls.json` and `status.json` for each part,
in `part-1/` to `part-3/`.

The steps run as three parts side by side, each with its own app, core and
display, so the run takes as long as its longest part, about 3.5 minutes, in
place of 8 for all steps in a row:

| Part | Steps |
|---|---|
| 1 | The opening, the sidebar, the Doc pane |
| 2 | The Diff, Files, Queue and Cost panes, asks, review items |
| 3 | The palette, tab overflow, settings, sessions, decisions, the Astrolabe theme, each pane at about 320 px |

Every part runs the opening first (the same two projects and four agents);
part 1 shoots it, and in the others a problem in it still fails the run. The
shots and `steps.tsv` are numbered through all parts, in this order.

## Fixtures

| What | Where it comes from |
|---|---|
| Relay state (`~/.local/state/astrolabe/state.json`) | `astrolabe/tests/fixtures/state-sessions.json`, the relay's own test fixture. Time fields shift so the newest is five minutes old; the shape stays. |
| Asks (`forgectl attention list`) | `scripts/fork/ui-smoke-fixtures/forgectl`, a stand-in on the window's PATH |
| Projects | `<app home>/astrolabe/projects.json`, written by the script |
| Agent tabs | `scripts/fork/ui-smoke-fixtures/fake-agent`, copied as `claude`, `codex` and `pi`: prints and sleeps. A first word like `@working` or `@blocked:kind=permission` is the status it reports over OSC 7501, so the sidebar shows working, blocked, done and idle agents. |
| Work queue | `<app home>/astrolabe/queue.json` lists with `scripts/fork/ui-smoke-fixtures/tracker`, a stand-in that prints fixed tasks |
| Timeline pane | `scripts/fork/ui-smoke-fixtures/transcript.py` writes a small Claude Code transcript under the sandbox user's `.claude/projects/`. The stand-in's `--transcript=<path>` sets its terminal's `transcript_path` label with `hc label`, as a status line does |
| Studio pane | `scripts/fork/ui-smoke-fixtures/studio-board.json`, copied to `<app home>/astrolabe/studio/boards/build-loop.json`, and `studio-suggest.json`, what an agent suggested for it |
| Guard Range pane | `scripts/fork/ui-smoke-fixtures/range.py` writes three old sessions and a plugin whose hooks name the guards; `cadence-hooks` beside it is a stand-in for the real program, on the window's PATH |
| Skill X-ray pane | `scripts/fork/ui-smoke-fixtures/xray.py` writes a small project of made-up skills whose rules repeat |
| Add your phone | `scripts/fork/ui-smoke-fixtures/astrolabe-ctl` answers `phone code` with a made-up code and waits on `phone wait`; every other verb fails, as with no relay |
| Diff and Doc panes | The `beta` project is a git repo on branch `retry-backoff`, two commits past `main` (the Diff pane lists `README.md` and `retry.js`), with one uncommitted change and a `plan.md`. The Doc pane reads `alpha/docs`: five notes, one with a very long name |
| Theme | The first-open screen is shot in the default theme. The script then sets settings.json `appearance` to `dark` (the app reloads it) and every later step runs in `artificer-dark`: `app.theme` alone only sets the dark half, and CI's system is light. Near the end, `astrolabe-dark` and `astrolabe-light` shoot the same window in the second theme pair |

## Adding a step

A new screen or flow gets a step in `scripts/fork/ui-smoke`:

```bash
step my-panel my-mod.open          # runs `herdr-app do my-mod.open`, waits, shoots
step my-view layout.switch '{"name":"astrolabe"}'
setup tab.new '{"name":"x"}'       # a command with no shot of its own
close_overlays                     # dismiss what the step opened
```

Put it in the part it belongs to, inside that part's `if`. A step can only
count on the opening and on what its own part did before it. When one part is
much longer than the others, move steps to a shorter one. To run one part:
`UI_SMOKE_PART=2 scripts/fork/ui-smoke target/ui-smoke-2`.

Step names are 1-40 characters of `[a-z0-9-]` and at most 200 steps. The post
job drops other names and posts at most 200 shots. Keep fixture data
generic: this repo is public.

## README screenshots

`scripts/fork/readme-shots` takes the README's pictures with the same sandbox
and stand-ins: made-up projects, the Astrolabe theme, twice the pixel size. It
runs in CI only, because the chat pane reads the relay's files in the account's
own home. To take them again:

1. On a draft PR, add a temporary commit that makes `scripts/fork/ui-smoke` run
   `exec "$(dirname "$0")/readme-shots" "$@"` right after `set -euo pipefail`.
   The PR comment then shows the README shots.
2. Look at every shot. Then save each one the README uses as
   `docs/fork/images/<name>.webp`, quality 88 (about 100 to 200 KB each).
3. Revert the temporary commit, so the PR gets its normal smoke run before it merges.

## Not covered

- The browser pane: it builds on macOS only.
- Anything that needs a live relay socket (`session.sock`, `hook.sock`), such
  as sending in the chat pane.
- Pixel diffs: shots are for a person or agent to look at; nothing compares
  them to a baseline yet.

## Running it yourself

On Linux with `weston`, `xwayland`, `python3`, `uv` and `hc` on PATH:
`scripts/fork/ui-smoke` writes to `target/ui-smoke` (or the folder you name;
it deletes only its own files there). The Rust parts (approval card, chat
pane) read the relay's files under your real home, not the sandbox's, so a
local run shows your real relay state there; CI writes the fixture to the
runner's home instead. Cloud agent sessions can't build the app (the
proxy blocks ghostty's Zig dependencies), so they push and read the PR
comment instead.
