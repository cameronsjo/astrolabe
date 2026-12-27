# The attention queue

With many agents running, the agents list is where you look to see who needs you. The fork makes it say why, and catches two cases it used to miss (cameronsjo/herdr-app#16).

## Why an agent needs you

The "Needs you" badge now says why, when the agent said: **Approval**, **Question** or **Sign in** for a blocked agent that reported `kind=permission`, `question` or `auth` over OSC 7501, and **Error** for an agent that reported `state=error`. herdr-core already keeps both facts; the app used to show them all as "Needs you". Mods read the same thing from `agents()`'s `reason`.

## The attention label

Some turns end waiting on you in prose: a question, "please run X", a usage limit. The agent reports `done` or `idle`, so the turn sinks among finished agents. A program that reads the end of a turn (a classifier, a hook) can flag it:

```sh
hc label t7 herdr.attention="asks you to run make deploy"
```

While the label is set and the agent isn't working, the app shows it as blocked: it sorts with blocked agents, its dot and its space's roll-up say so, the badge shows the label's text (at most 40 characters), and the needs-you sound and toast fire once. A label written just after a turn ends rings twice: Done for the finish, then the needs-you alert when the label lands. herdr-core's own status doesn't change, so `hc wait`, `hc list` and other automation never see it. The app removes the label when the agent starts working again; write it empty (`herdr.attention=`) to remove it yourself, which counts as dealt with: no Done alert, and the agent isn't shown as an unread finish.

Labels are shared, so every Herdr client sees it, but only this fork acts on it.

## Dismiss

Some errors can't be fixed in the agent: a usage limit that resets in two days, say. Right-click the row in the sidebar and pick **Dismiss** (`agent.dismiss {terminal}`). It shows for **Error** and for the attention label, never for an approval, question or sign-in, which you answer in the agent.

- An error: the app writes the `herdr.dismissed` label with the agent's current `turn`. While the agent is still in error in that turn, the app shows it idle, with "Error · dismissed" on its row, and `agents()`'s `reason` is null and `dismissed` is true. An error in a later turn needs you again. herdr-core's status stays `error`, so automation still sees it. An attention label set under the error goes too.
- The attention label: the app takes it off, as writing it empty does.

Either way the turn is marked seen and no Done alert fires. The row changes when herdr-core echoes the labels; a failed write opens an error toast. The command answers ok before the write lands, so a script learns of a failure only from the log. The turn is core's counter, which goes up when the agent stops working, so an error after the agent worked again counts as new.

`terminal` can name several, with commas between, which Home uses for several picked rows. `agent.dismiss {terminal, undo: true}` writes the labels back as they were, while the agent is still in that turn; the app remembers the last dismissal of each terminal until it quits.

## Stalls

An agent can stay `working` forever when its integration misses the end of a turn. Turn on the stall check in `<app home>/fork.json` (the app home is `~/.config/herdr-app` by default):

```json
{ "stall_minutes": 10 }
```

Then a working agent whose screen and status report both stay the same for that long shows **Stalled** in place of its spinner, until either changes. The app reads each working agent's screen once a minute for this (`terminal.read`). A screen that can't be read counts as a sign of life, never as a stall. Off by default; the file is read again within 30 seconds of a change. Mods read it as `agents()`'s `stalled`.

The check sees only change. A spinner or an elapsed-time counter on screen keeps a hung agent from ever stalling, and a quiet command that runs longer than `stall_minutes` (a silent test suite) shows as stalled while it is fine.
