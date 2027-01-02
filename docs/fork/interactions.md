# How controls behave

Every action a person can start in Astrolabe, they can follow, stop and repeat. These rules apply to
every pane the fork owns. The palette's **Interaction guide** draws each state from the shared parts.

## Use the parts

`defaults/mods/astrolabe-guide/actions.js` does the work. Copy it, unchanged, into the mod that needs
it (with `tokens.js`), and change it only there first: a test holds the copies equal.

```js
import { action } from "./actions.js";

// init
this.recap = action({
  id: "timeline-recap",
  label: "Recap",
  doing: "Recapping",
  done: "Recapped",                 // leave out when the pane shows the result
  limit: 600_000,                   // at most 10 minutes, the app's own limit
  stopped: "Nothing was saved.",
  run: async (go, session) => {
    const out = await go.must("claude", ["-p", "…"], {}, "Claude didn't answer.");
    go.commit();                    // it saves from here, so Stop goes away
    await writeTextFile(file, out.stdout);
  },
});

// render
this.recap.view(t, { args: [session] })
```

- `action` is one button. `actions` is the same button for many things, each with its own lock.
- `load` is what fills a pane. `pane(t)` draws the first load; `stale(t)` is the line over old rows.
- A missing word stops the pane from loading.
- A test (`scripts/fork/astrolabe-actions-used.test.ts`) fails a pane that adds an `exec` outside
  the parts. It counts calls per file, so it can't see `hc()` or a call added through a helper: look for
  those in review.
  A command nobody waits for, or one that answers at once, ends its line with `// raw-exec: why`.
- Native views (chat, approval cards) can't use the file. They follow the same rules by hand.
  In chat, Stop says "Stopping" at once and comes back as "Stop now" after 5 s. Messages
  not sent yet go back in the message box, before anything already written there.
  An approval's button says "Denying" or "Approving" while its answer is on the way. A failure says
  which answer wasn't confirmed, with the relay's own words under it.

## A new mod

A mod gets the same parts with `import { action, headRow, rows } from "astrolabe"`, with nothing to copy. The kit is
`defaults/mods/astrolabe-kit/`, and `defaults/mods/astrolabe-starter/` is a small pane made of it, to clone
("The Astrolabe kit" in `defaults/AGENTS.md`). The panes from before it keep their copies. A change to a shared part
is copied to the kit too, and one that adds or renames an export changes `defaults/astrolabe.d.ts` with it. Tests hold all three.

## How it looks

Check a new screen against this list on its screenshots, not in the code. `tokens.js` holds the sizes and colors.

What is on it:

- Take out every line the screen works without. Read it again, then take out more.
- Plain words. A button names what it does: "Close space", never "Confirm" or "OK".
- One solid button per pane. The rest are quiet.
- A badge marks an exception. Nothing unusual, no badge. A state nobody knows is not shown as a fact.
- Never show a number nobody measured, and never a "Live" mark that is always on.
- No small label above a title that says the same thing.
- An icon is an SVG: no emoji, no typed `✕` or arrow standing in for one, no sparkle.
- Never open a dialog from a dialog.

How it is drawn:

- Gold means "needs you", and nothing else. Other colors name a state or a project.
- No colored bar down the left of a card, no glow, no gradient. Home's sky is the one picture.
- Sizes come from `TEXT` in `tokens.js`. Ages come from `times.js`: `4m`, `2h`, `3d`, then a date. A clock reads `1:02 PM`.
- Space before a border, and a border before a box in a box.
- Things in a column share an edge. Panes of one kind share a width and the same two rows at the top.
- Reuse the shared parts before drawing one, and look at how a good app does the same thing first.

How it answers the mouse:

- A row that opens something is clickable over its whole width and lights up under the pointer.
- Nothing moves when a value loads, a row is hovered or a button changes its word. Keep the room.
- A button that asks first in its own place puts the yes where it stood, so the pointer stays. The second click of a double click is not that yes.
- Scrollbars are the app's (`src/fork/scrollbar.rs`): thin, round, beside the text and never over it.

What moves:

- Only the thing that changed, and only when moving explains the change. A card doesn't lift under the pointer.
- Small things are quick and large ones slower: `MOTION.quick`, `base` and `slow` in `tokens.js`. Start fast and settle: ease out.
- Move and fade. Don't animate a size that pushes its neighbors.
- A menu or a popover grows from what opened it. A bounce belongs to something you dragged.
- Rows that arrive together don't queue: the whole list is there within a quarter second.
- A quick load shows no spinner (see The clock). A pane's first load keeps the shape of what is coming.
- With Reduce Motion on, things appear in place.

## Toolbars

A pane has two rows at the top, the same in every one. `toolbar.js` draws them; copy it unchanged from
`defaults/mods/astrolabe-doc/` and add the mod to `OWN_HEAD` in `src/window/fork_browser.rs`, so the app
draws no header of its own over them. A mod that imports `headRow` from the kit needs neither step. A web pane's rows are drawn by `sheet-pane` and look the same.

- **The corner**: the window draws the button that makes the pane fill its tab there, the same on every pane (`src/window/fork_fill.rs`). `headRow` keeps the room; put nothing in it.
- **First row** (`headRow`): what is open. Tabs (`topTab`) and a + when it can hold several, or its name and which one (`paneName`).
- **Second row** (`toolRow`), left: how you see it. A choice of a few is one group of `segments`.
- **Second row**, right: what you can do. Quiet buttons (`toolButton`), then at most one solid one
  (`mainButton`, or an action's `button` with `primary`): the thing the pane is for.
- A narrow pane keeps the buttons on the right in reach. The segments scroll, or the rest goes under ⋯.
- News and errors go in a strip under the rows, never in them.

## The clock

| When | What shows |
|---|---|
| 0 s | The button holds down and locks. |
| 0.3 s | A spinner and the "-ing" word. On a button, Stop too, if it could run past 5 s. |
| 5 s | The time it has run. Stop, on a pane that is loading. |
| The limit | It stops itself, says so, and offers Try again. |

## Names

The name of a pane, a button or a palette row says what you find there or what it does, in a word a new person knows.

- Name the thing or the job: "Results", "Diagram", "Guard test". No made-up names, and no theme (a studio, a shelf, a scene).
- If the name needs a line to explain it, use the words from that line.
- Look for the word on screen first. "Helper" is an agent's own sub-agent and "layout" is the whole window's look, so neither can name something else.
- Use the same name everywhere it shows: tab row, pane header, palette, Settings, messages and this folder's pages.
- A rename changes what is read, not what is stored: folders, command ids, option keys, saved files and MCP server names stay. The old word goes in the `words` of the palette row, so typing it still finds the pane.

## Words

- **Failed:** one plain sentence. The raw output goes behind Details, never in the sentence.
- **Stopped:** say what a stop leaves behind.
- **Not available:** write the reason beside the button. Never just "Busy".
- **Done:** a tick for two seconds. No toast when the result is on screen.
- An action locks only itself.

## Loading

- A quick load shows nothing extra.
- Empty says why, and gives one next step (`quiet` in `tokens.js`).
- When a filter hides everything, say so and offer to show all.
- A pane that reads on a timer calls `tick(cx)`, not `start(cx)`, so a failure doesn't blink.
- A refresh shows nothing until it has run 5 s. A failed one keeps the old rows and says how old they are.

## Writing

- What a person typed stays in the box until it has arrived. A failure keeps it, with Try again.
- Closing a box halfway keeps a draft. The next open says how old it is and offers "Start over".
- If a send never answered, say it may have arrived and where to look, before Try again.

## Taking things away

- If it can be put back, do it at once and offer Undo on its notice for 20 seconds. Don't ask first.
  Then the sidebar's foot keeps the last one for 10 minutes: "Removed lab · Undo". A mod offers its own
  with `setShared("astrolabe.undo", { label, action, until })`, and adds its command to `UNDOES` in
  `astrolabe-agents/undo.js`. That command checks its own argument.
- If there is nothing to put back (a terminal nobody typed in), just do it with no notice.
- If it tells someone else (clearing a review item tells its session), wait 8 seconds before
  sending. Keep the wait in a background copy, so closing the pane doesn't lose it. Never delay an approval.
- If it can't be put back, ask in place, name the thing, and put the verb on both buttons
  ("End it", "Keep it"). Never "Confirm".

## Notices

- A finished one leaves in 3.6 seconds. Skip it when the result is on screen.
- A failed one stays, with Try again: `notify({ title, body, level: "error", timeout: 86_400_000,
  verb: "Try again", action: { name } })`. `verb` puts a button for `action` on the notice, and a ✕.
  A click anywhere on the notice runs `action` too, so the body says what a click does when that isn't plain.

## Stop

- Stop ends the command itself, not only the wait for it.
- After `go.commit()` there is no Stop and no limit but the app's own 10 minutes for one command.
  Closing the pane lets that command finish and runs nothing after it, so make a save one step.
- A command on another machine can't be ended from here, so it shows no Stop.
- ⌘. (`ctrl-shift-.` off a Mac) is Stop for the focused pane, or for the dialog over it. It presses every
  Stop button on screen there, in Chat too. In a terminal, and while an approval's review is open, it
  does nothing.
  `actions.js` listens for it. A pane with commands of its own reads them with `commands(cx, handler)`,
  never `nextCommand()`: a copy has one queue, and two readers would each miss half of it.

## Right-click menus

- One menu, drawn the same everywhere. Over text it is there already (`src/fork/text_menu.rs`): don't draw
  another. A pane adds its own items with `"text_menu": [{ "label", "command" }]` in `mod.json` and reads
  the command with `commands(cx, handler)`.
- Order: open first, then copy, then the rest. What ends or closes something is last, in red, after a line.
- The empty space of a pane has the pane's own menu (Split, Zoom, Close), so a pane draws none. One that uses the
  right button there itself says `"pane_menu": false` in `mod.json`.
- Say the verb and the thing ("Copy link", not "Link"). Show the key beside an item that has one.
- An item that can't work right now is dim. One that never applies there is left out.
- A menu never holds Approve or Deny. It can open the review.
- A row in a list gets its menu and its keys from `rowkeys.js` (canonical in `astrolabe-guide`, a byte-for-byte
  copy in each mod that uses it). A pane lists what a row can do once, and both follow: Return is the item
  marked `open`, ⌘C the one marked `copy`, ⌥⌘C the longer `copy`. Put the reading in `commands(cx, handler)`,
  and call `start(what they are rows of)` first in every render, also one that draws no rows.
  Return never starts new work, ends or sends anything; those are in the menu alone. (Bringing a parked agent
  back is no new work.) A Return on a row or a menu that goes to a terminal is never typed there, held or doubled.
- The menu is a second way in, so nothing is only there. Web pages keep the Mac's own menu, and a terminal
  program that asked for right-clicks still gets them.

## Several rows at once

- A list whose rows can be worked on together gives `rowkeys.js` a `group`. ⌘-click takes a row in or out, ⇧-click
  and ⇧↑ ⇧↓ take all between, ⌘A takes the list. A plain click, an arrow key or new filter words let go of them, and so does
  Escape, before it does anything else. Picked rows have the selected color; the outline stays on the one the keys are on.
  A row that is no longer drawn (its folder closed) is let go too.
- The menu then holds only what works for every picked row, with their number in the words ("Copy 3 paths"). The keys
  follow it. A right-click on a row beside them picks that one alone.
- Picks stay in one list, and in what is on screen. A row that must be answered by itself is never picked with others, and says so.
- What ends or puts away several at once has one Undo for all of them.
- Dragging a picked row drags all of them, up to 50.

## Find

- ⌘F opens Find in the focused pane, and so does "Find…" in the menu over its text. The bar is `find.js`'s
  (canonical in `astrolabe-doc`, a byte-for-byte copy in each other mod that uses it): don't draw another. Having the
  file is what makes a pane take ⌘F, so a mod that doesn't use it doesn't ship it.
- It sits at the top right of the text it searches, over it, so nothing moves. It says which place it is at and
  how many there are ("2 / 7"), or "No matches".
- Typing goes to the first place on screen or below. Return goes to the next, ⇧Return to the one before, round the
  ends. Escape closes it and the keyboard goes back to the pane. ⌘F again picks the words, to type others.
- What is found is what is drawn: a link's address or a heading's `#` is not. Case never matters.
- In a pane that shows one file of many, such as Files and Diff, it searches the open one. Typing filters the list.
- In a Chat it searches your messages and the agent's, not its steps. The app draws that bar itself
  (`astrolabe_session/view/find.rs`): keep the two alike. With nothing on screen or below, it goes to the nearest above.
- A pane whose mod has neither `find.js` nor `rowfilter.js` doesn't take ⌘F.

## Filter

- Typing on a pane's list filters it, with nothing to press first; so does ⌘F where there is no open text to find
  words in. The box is `rowfilter.js`'s (canonical in `files`, a byte-for-byte copy in each other mod that uses it):
  don't draw another. Having the file is what makes a pane take letters, so a list with one-letter keys of its own can't use it.
- The box stands over the rows and says how many are left ("3 of 12"). The words are marked in each row. Case never matters.
- New words pick the first row. ↑, ↓ and Return go on working the rows from the box. Opening one keeps the filter. Return waits for the rows of the words typed, and never reaches a terminal it opens.
- Escape or ✕ brings every row back, and the keyboard goes to the pane. Another folder turns it off. It is never saved.
- It opens in a pane of a tab only. A box that goes away while someone types hands the next letter to the focused pane, and beside
  a side panel that can be a terminal.
- It hides rows only. Counts and buttons that are about all of them (Diff's Merge, Queue's Start next) don't change.
- Files looks in every folder, opened or not, for names git doesn't ignore; a match in the name goes before one in its folder.

## Drag

- A row that is a file or a folder on disk can be dragged: `drag_paths([full path], { on })` on it. Files and Diff do.
- Every pane that takes files says so while they are held, in words that name what will happen ("Mention it in your
  message"), and the one under the pointer stands out. A native pane draws that with `src/fork/drop_hint.rs`.
- A drop types an `@` mention at the cursor in Chat, a quoted path in a terminal. No message is sent, and Return is never pressed.
  A terminal on another machine gets a copy of the file first, and its hint says so.
- Where a menu offers the same ("Mention in Chat", "Put path in the terminal"), `rowplaces.js` says which pane: the last one used in this tab, or the only one.
- A pane that can't take them says nothing: Chat with another machine's files, or a name with a quote mark or a character that hides.

## The keyboard

- In a pane with a filter, a letter starts it (Filter, above).
- In a pane with rows, ↑ and ↓ move an outline over them, Return opens one, ⌘C copies it and ⌃Return opens its
  menu. ⇧↑, ⇧↓ and ⌘A pick several where the list allows it (Several rows at once, above). They work once the pane is focused, with nothing to click first. A text box keeps every key while it is
  typed in, and Return is the button's while Tab's ring is on one.
- Tab and Shift-Tab move a ring over the focused pane's buttons, in the order they are drawn, round
  and round. Return or Space presses the one with the ring. The ring is the text color; gold only ever
  means "needs you".
- Only the button with the ring can take the keyboard, and only a Tab in its own pane puts the ring
  there. Nothing outside a tab's panes gets one.
- Call `commands(cx)` in `init`, so Tab works before anything has run (a test checks). Build a button
  only where it is shown: Tab counts every one that is built.
- `button()`, `view()`, `line()` and `plain()` in `actions.js` do this. A clickable `div` of your own is
  not reached, so draw buttons with those. For one that isn't a pill, like a tab, use `reach()`. It adds a
  border and side padding for the ring, so give the element that much padding, or put it on an inner one that fills its cell.
- An input keeps its own Tab. Terminals, Chat, the sidebar and dialogs don't change.
- The pane doesn't scroll to the ring yet: put what matters where it can be seen.
