# Review your own draft

Open something you are writing in a Doc pane and press **Review**, between Read and Edit. It reads your draft back to you: it points things out, holds your notes, and lets you take or refuse each edit an agent made.

## What it points out

| Switch | What it marks |
|---|---|
| **Stock phrases** | Wording readers have seen too often, underlined. The list is `phrases.js`, one phrase a line. |
| **Long sentences** | A sentence of more than 35 words, tinted. |

A draft of more than about 17,000 words isn't checked; open it a chapter at a time. Each switch says how many there are. Press it to hide them; the choice holds for every draft. `↑` and `↓` go from one to the next. New words since you last read the draft are tinted as in Read, and word colors stay in the Aa menu.

## Notes

- Select words to pin a note to them, or type one on the whole draft.
- A note follows its words when the draft changes. If the words are gone, it says so.
- Notes you haven't saved are still there after you close the pane.
- **Save notes** writes one new markdown file: the line, the words and your note, for each. It goes in the nearest `notes/inbox` folder above the draft, up to the top of the project or vault. With none, it makes one beside the draft.
- When the draft's agent waits for a message, **Save and tell** also sends it the file's path.

Your draft isn't touched by any of this.

## Edits

When an agent changes the draft, press **Show changes**. Each change has two buttons:

- **Keep** counts it as read.
- **Put back** writes your old words back. Nothing else in the draft moves.

Both have Undo. If the draft was saved by something else meanwhile, Put back changes nothing and says so.

## Read aloud

On a Mac, **Read aloud** says the draft with the Mac's own voice, a paragraph at a time, and tints the one it is on. It starts at the words you picked, else where you stopped, else at the top of what is on screen. The text never leaves your Mac. `⌘.` stops it.

## Where it works

Markdown files on this computer. Not a book or a PDF, a plan waiting for your answer (that has [its own review](review-items.md)), the session journal, a Folio piece, or a file on another machine.

## How it works

- `defaults/mods/astrolabe-doc/proof.js` has the rules: what is pointed out, one change kept or put back, the notes file, what is read aloud. No host calls.
- `draft.js` is the view. It is a plan's `Review` (`review.js`) with the notes' storage and note box, without the item that raised it.
- "As last read" is the Doc pane's own `docs-read.json` (`marks.js`), so Keep in Review and Mark read in Read agree.
