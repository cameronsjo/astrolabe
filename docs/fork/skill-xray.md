# Skill editor

Open a skill and see, line by line, which other places rely on it. Change a line, and bring those places along before you save.

## Try it in five minutes

1. In a space whose project has skills, press the palette key (`⇧⌘P`) and type **Skill editor**.
2. Pick a skill. The number beside a line is how many other places rely on it. It opens on the line with the most.
3. Click a line and type. The places your edit leaves behind turn red on the right.
4. Settle each one:
   - **Update to match** puts your new sentence where the old one was, and leaves the text around it as it is.
   - **Reword with Claude** is for a file that says the rule its own way. You see what changed before you save.
   - **Edit it** opens that text for you to change by hand.
   - **Leave it** takes it off the count.
5. Press **Save**. Every file is written together. **Undo** drops it all; nothing is on disk until Save.

It needs Python 3. Rewording needs Claude Code signed in, and counts toward your usage like any message.

## The four kinds of place

| Shown as | What it is | After an edit |
|---|---|---|
| Same words | The same sentence, word for word | Update puts yours there |
| A check looks for this | A test or script holds these words as text | You decide: change the test, or the line |
| Says it too | Another file has the rule in its own words | Claude can reword it |
| Points here | A link to this skill, or to one of its headings | A renamed heading is updated |

An edit that doesn't touch the sentence a place relies on leaves that place alone. Any change to that sentence counts, so "do not" in front of it does too.

Update steps back when it would have to guess: a link that would point elsewhere, a table cell with a bar in it, one line that became two. Then **Reword with Claude** or **Edit it** does it.

What a change shows is the file's own text, links and marks included. A character that draws as nothing shows by its code, like `⟨U+200B⟩`.

## What it reads

- **Compared:** skills and their reference files, agents, commands, rules, hooks, `CLAUDE.md`, `AGENTS.md` and READMEs in the project, plus words that its tests and scripts hold.
- **Left out:** plans, research, archives, changelogs, and files that say at the top that a program generated them.
- **Not seen:** other repositories. A guard's message in another repository that repeats a rule won't show.

"Says it too" is a guess from shared words, with rare words counting most. It can miss a rule told in quite different words, and now and then it shows two lines that only sound alike.

## Where things are

| What | Where |
|---|---|
| The scan, a Python program with no packages | `defaults/mods/astrolabe-xray/scan.js` |
| How close two sentences must be | `NEAR` in `scan.js` |
| The rules for updating and saving | `defaults/mods/astrolabe-xray/xray.js` |
| Tests | `scripts/fork/astrolabe-xray.test.ts` |
