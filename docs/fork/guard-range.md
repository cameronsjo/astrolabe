# Guard Range

Replay an old Claude Code session against today's Cadence guards. See what would stop, say which stops were wrong, and get a list to fix the guards from.

## Try it in five minutes

1. Press the palette key (`⇧⌘P`) and type **Guard Range**.
2. It opens your newest session in this project, at the stop that looks most like a mistake: a guard stops it today, and it ran fine back then.
3. Press **Good call** or **Bad call**. It moves to the next one.
4. Press **Make a fix list**. The bad calls open as a doc beside the pane, by guard, ready to hand to an agent.

The row at the top has your three newest sessions. **More…** has the rest.

It needs `cadence-hooks` and Python 3 on the computer, and at least one Cadence plugin switched on in Claude Code.

## What the bars mean

One bar is one command, in order. A long session puts a few commands in one bar.

| Bar | Meaning |
|---|---|
| Tall, red | A guard stops it |
| Middle, gold | It runs with a tip, or a guard asks first |
| Short | No guard had anything to say |
| Green | A stop you are looking past with **Look without …** |

**Look without …** hides one guard's answers in this view, to see what would get through. It doesn't change the guard.

## What it does with your commands

- **It never runs one.** Each command goes to `cadence-hooks group …` as the JSON Claude Code would send, and the guard answers.
- **It uses your real setup:** the `PreToolUse` hooks of the plugins that are on in `~/.claude`, and the `CADENCE_*` settings in `settings.json`.
- **It leaves no trace in the guards' records.** Their counts and "ask once" notes go to a temporary folder that is deleted after. If the app stops a replay midway, the next one deletes it.
- **Nothing leaves the computer.** Text that looks like a token or a password shows as `•••`, in the pane and in the fix list. It goes by known token shapes and by names like `DB_PASS`, so an odd one can still show: read the fix list before you share it.

## What it can't tell you

- Some guards judge how things are right now: the branch, unsaved files, the open pull request, other sessions. Asked about an old command, they would judge today, so they sit out. The line at the bottom says how many; hover for their names. The list is `LIVE` in `replay.js`.
- It covers terminal commands, not file edits.
- It shows the last 2,000 commands of a session.

## Where things are

| What | Where |
|---|---|
| Your good and bad calls | `<app home>/astrolabe/range/calls.json` |
| The fix list (written again each time) | `<app home>/astrolabe/range/fix-list.md` |
| The replay, a Python program with no packages | `defaults/mods/astrolabe-range/replay.js` |
| The rules and the plain words for each guard | `defaults/mods/astrolabe-range/range.js` |
| Tests | `scripts/fork/astrolabe-range.test.ts` |

A guard with no plain words in `SAYS` (`range.js`) shows its own first sentence, so a new guard works without a change here.
