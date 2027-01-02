# Talk

Press `⌘E` and say what you want, or type it. A small bar at the bottom answers in one line and opens things beside your work. Press `Esc` to close it. The palette has it as **Talk to Astrolabe** on every platform.

## What you can say

| Say | What happens |
|---|---|
| "What needs me?" | A count, then who and why. "Show me the first one" opens it. |
| "Show me rate limits" | Goes to that agent. |
| "Open the diff for login fix" | Opens the diff beside that agent. Also doc, files, queue, timeline, browser and terminal. |
| "Switch to review" | Shows that [pane setup](scenes.md). |
| "Start an agent on web to fix the settings page" | Reads it back and waits for "go". |
| "Tell release notes to use main" | Waits 8 seconds, with **Take it back**, then sends it. |
| "Undo that" | Puts back what was up before. |
| "Read answers aloud", "Be quiet" | Turns the Mac's voice on or off. Off at first. |

A name it only half heard gets a question: "Which one did you mean?"

## What it won't do

- **Approve, deny, merge, end or close.** Say one and it opens the place where the button is. You press it.
- **Type into an agent that is showing choices.** Sending words presses Enter, which would pick one. It opens the agent instead. A working agent is left alone too.
- **Send words nobody could stop.** Closing the bar during the 8 seconds sends nothing.

## Your voice

macOS turns speech into words on your Mac. Nothing is sent anywhere to be recognized, and nothing you say is saved. The first time, macOS asks for the microphone and for speech recognition. If it says there is no speech recognition yet, turn on Dictation in System Settings, Keyboard.

It listens only after `⌘E`, stops at a pause, and stays on just for the answer to its own question.

## How it works

- `defaults/mods/astrolabe-say/say.js` turns a sentence into one of the things above, with no model and no network. `main.js` is the bar.
- `src/fork/voice.rs` is the microphone. `voice.listen` turns it on, and the words come to the bar as `<ear>:heard:<words>`. `<ear>` is a random number the bar makes up for each turn, so nothing else can put words in your mouth.
- `src/window/fork_say.rs` runs the command and stands the bar on the bottom of the window.
