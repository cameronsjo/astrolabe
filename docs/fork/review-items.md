# Review items

A review item is how an agent session asks the person to look at something and answer: a plan to approve, questions to pick from, findings to keep or drop, a risk call, a handoff. The session writes a folder; the app shows it in Needs you and writes the answer back into the same folder. One shape for every kind, one way back.

This page is the contract (v1). `src/fork/review.rs` reads it, and the cases in `tests/fixtures/review-items/` pin it. A writer on the session side tests against the same cases and `item.schema.json`, so the two sides can't drift apart quietly.

## Where items live

The session picks a folder it owns and sets its terminal's label:

```sh
hc label "$HC_TERMINAL_ID" review_dir=/abs/path/to/review
```

Each item is one folder inside it, named by the item's `id`. The app follows the label, the same way it follows `transcript_path`. There is no global inbox folder and no scanning. Any process can set a label, so the app takes only an absolute path with no `..`.

```text
<review_dir>/
  retry-plan/
    item.json        written by the session, once
    response.json    written by the app, create-only
    closed.json      written by the app, create-only
    delivered.json   written by the session after it hands the answer over
```

## item.json

| Field | Type | Rule |
|---|---|---|
| `v` | int | `1` |
| `id` | string | `[a-z0-9-]`, 1 to 64; equals the folder name |
| `kind` | string | `plan`, `slate`, `findings`, `risk`, `handoff` |
| `ask` | string or null | `approval`, `taste`, `hands`: which of the person's three questions this is. Absent or null: plan and risk ask `approval`, slate and findings `taste`, handoff `hands`. Any other value refuses the item. Needs you will group by it |
| `run` | string | `[A-Za-z0-9_-]`, 1 to 64; a fresh nonce for each item |
| `title` | string | 1 to 200 characters, not blank, none of them hidden (below); shown trimmed |
| `file` | string | absolute path starting with `/`, validated as text; no `..` segment, split on `/` or `\`; no second separator right after the first (a network share on Windows); none hidden, at most 4096 bytes |
| `sha` | string | SHA-256 of `file` when raised, lowercase hex |
| `urgency` | string | `blocking`, `soon`, `fyi` |
| `raised_ms` | int | ms since the Unix epoch |
| `expires_ms` | int or null | when the session stops waiting; after `raised_ms` |
| `cwd` | string or null | same rule as `file`; the folder the session works in, for display |

Numbers are written as integers (`1`, never `1.0`), below 2^64. Hidden characters are controls, format and bidi marks, line separators, fillers and blanks (U+115F, U+1160, U+2800, U+3164, U+FFA0), variation selectors and tag characters: the list is `hidden` in `src/fork/review.rs`. It is a blocklist of the common invisible characters, not every one Unicode has.

The kind decides the pane and its buttons. Everything the pane shows comes from `file` (a plan's markdown, a slate's `slate.json`). `reviewFile` returns the text and the hash of the same bytes, from one read, and the app takes an answer only while that hash equals `sha`. Markdown from an item is drawn with images and raw HTML off, so nothing outside those bytes is fetched. The Doc pane reads an item with `reviewFile` too, once, and answers with that hash (see In the Doc pane).

A folder is raised once: `item.json` is never rewritten. To ask again, the session writes a new folder with a new `id` and removes the old one.

## Answers

```json
{ "v": 1, "run": "r_8f2c", "sha": "<item sha>", "answered_ms": 1765650000000,
  "choice": "approve_notes", "notes": [{ "quote": "three times", "text": "Once." }] }
```

`choice` is one of `approve`, `approve_notes`, `feedback` (plans, findings, risk), `answer` (a slate, whose picks go in `slate` with the Decisions pane's response shape) or `resume` (a handoff: pick the work up; to drop it, close the item instead). The session checks `choice` before it acts; the folder rules above check only `run` and `sha`.

- `response.json` and `closed.json` are created once and never replaced, as the Decisions pane does today. The app writes a temporary file with an unpredictable name, created with `O_EXCL | O_NOFOLLOW` in the item folder, then links it into place and removes the temporary name; on any failure it removes the temporary file. It opens the item folder once (`O_DIRECTORY | O_NOFOLLOW`) and does the create, link and remove relative to that handle, so the folder can't be swapped for a symlink in between. A half-written answer never appears, and a planted symlink is never written through.
- An answer counts only when its `run` and `sha` match the item. An answer given on an older version of the file never approves a newer one.
- `closed.json` is `{ "v": 1, "run": ..., "closed_ms": ..., "reason": "dismissed" }`. `delivered.json` is `{ "v": 1, "run": ... }`. These two need only the matching `run`. Every answer file carries `"v": 1`; one without it is not this item's.
- `response.json` says what the folder holds, not who wrote it. No guard or gate may treat it as proof that a person decided.
- The session hands the answer to its agent as the next turn. Nothing blocks while the person reads.

## States

| State | Means | Decided by |
|---|---|---|
| `open` | waiting for the person | none of the below |
| `answered` | `response.json` matches; not yet taken | |
| `delivered` | `delivered.json` matches. Done | |
| `closed` | `closed.json` matches. Done | wins over an answer |
| `expired` | `expires_ms` passed, no answer | |
| `orphaned` | the terminal is gone or its label no longer names this folder | an answer here goes nowhere |
| `superseded` | `file`'s hash changed or the file is gone | also after an answer: the answer was for another version |
| `stuck` | a `response.json` or `closed.json` is there but isn't this item's (`v`, `run`, and for an answer `sha`) | the app can't write one; the session raises a new folder |

Checked in this order: closed, delivered, orphaned, superseded, answered, stuck, expired, open. An answer that lands after `expires_ms` still counts. Only `open` takes an answer. Whether the app has drawn an item yet is the app's own state, not the folder's.

## Limits for readers

Labels and folders are written by other processes, so a reader:

- opens `item.json`, the answer files and `file` only as regular files, without blocking (a FIFO or device is refused), and follows no symlinked item folder;
- reads at most 64 KiB of `item.json` or an answer file, and 1 MiB of `file`;
- lists at most 64 items per `review_dir`.

Mods read a folder with `reviewItems(dir, waiting)`, draw an item's file with `reviewFile(dir, id)` (text and hash from one read), and answer with `reviewAnswer(dir, id, "response" | "closed", fields, { waiting, sha })` (`src/fork/review_host.rs`). An answer needs the hash the pane drew; the app adds `v`, `run`, `sha` and the time. The writer links the answer into place, so the item folder must be on a file system with hard links. `src/fork/review_folder.rs` is the app's reader. It lists only folders named like an id and stops after 1024 entries. A `response.json` or `closed.json` that is there but can't be read (a FIFO, a symlink, too big, not UTF-8) counts as there and not this item's, so the item is `stuck`; an unreadable `delivered.json` counts as absent. A `file` that isn't a regular file or is longer than 1 MiB counts as gone, so the item is `superseded`. Paths in v1 are Unix paths. A Windows path (`C:\...`) is refused; a `/...` path on Windows resolves against the current drive. A later version names a Windows form.

## In Needs you

On the astrolabe layout, the Asks panel (titled Needs you) lists review items with everything else that waits on the person. The background `astrolabe-needs-you` copy reads every folder a terminal's `review_dir` label names, every 4 s, and publishes up to 64 rows, waiting ones first, as shared `astrolabe.reviews` (`defaults/mods/astrolabe-needs-you/reviews.js`). It reads only labels on this computer's terminals, at most 16 folders. A folder whose terminal is no longer live is read with `waiting` false, so its items show as ended. When two live terminals name one folder, its items name no agent.

- The panel has no tabs (since 2026-12-22). What something is stopped on is listed first: the relay's approvals and forms, a blocking review item, waiting agents and questions needed now. An item's `ask` stays in the contract, but the panel doesn't group by it. No review item folds away.
- A `blocking` item that is `open` is a card above the list. Its verb opens `file` in the Doc pane beside the session's agent, drawn with images, diagrams and raw HTML off (props `untrusted: true`, `review_dir`, `review_id`). A plan's card also has Approve, a fast path: it reads the file once more and answers `{ "choice": "approve" }` bound to that hash, so a file that changed since it was raised is refused. The person approves by the title; notes and feedback go from the Doc pane.
- Other open items are rows. A handoff's verb is Resume (`{ "choice": "resume" }`). A slate opens in the Decisions pane, on the item (props `review_dir`, `review_id`): it reads `slate.json` with `reviewFile`, Send answers `{ "choice": "answer", "slate": ... }` bound to the hash it drew, and Close without sending closes the item as `dismissed`. Closing that pane, or a slate it can't show, leaves the item open. Every other kind opens its file in the Doc pane.
- Under "Changed since you looked": `answered` and `delivered` rows say Sent (a delivered one for 5 minutes after this app first saw it, again after a restart), `superseded` says Changed and opens the new version, `expired`, `orphaned` and `stuck` say why. Clear writes `closed.json` after 8 s, and Undo takes it back until then (the row says Cleared, and no longer counts). The background copy holds the wait (`astrolabe-needs-you.clear:<key>`, `.keep:<key>`), so closing the panel changes nothing and quitting the app clears nothing. Clear isn't offered on Sent or `stuck` rows (an answer file is already there).
- A row this panel just answered shows as Sent until the next read says so.
- An open item raised as `blocking` counts once, in the same count as the Dock badge and the sidebar's Needs you row. A `soon` or `fyi` one is listed, and the row names it as `1 to look at`. On a layout without the Asks panel every open item counts.
- On a layout without the Asks panel (the main layout), the agents mod's Needs you pane and panel list the open items as a Review items group above the approvals (`reviewGroup` in `defaults/mods/agents/fork.js`), read back from `astrolabe.reviews` and checked again with the same rules the count uses. Review opens `file` in the Doc pane, untrusted, with props `review_dir` and `review_id` naming the item (a slate opens in the Decisions pane, as above); Jump to terminal focuses the session. This pane writes no answer.

## In the Doc pane

With props `review_dir` and `review_id`, the Doc pane (`defaults/mods/astrolabe-doc/review.js`) answers the item in the tab that shows its `file`. Links open in other tabs, as plain untrusted docs.

- A strip under the tabs says where the item stands, read with `reviewItems` every 4 s. A folder that is gone shows as no longer waiting.
- The text is read once with `reviewFile` and then holds still, in Read or Source; neither edits. Read draws what markdown would leave out: front matter shows as a code block, not as chips, and link definitions, footnotes, `$$` math and table cells past the last column show as written. It works by lines, so a rare form can slip by; Source shows every character. If the file changes, the item is `superseded` and can't be answered. A text too long to show whole can't be answered either.
- Notes collect in the foot. Each one is on the words last highlighted (✕ lets them go), or on the whole text; Enter adds one and sends nothing. A note still in the box when a button is pressed goes too. Unsent notes are kept, by item and hash, until they are sent; two panes on one item share them.
- Approve sends `approve`, or `approve_notes` with the notes. Send feedback sends `feedback` with them. On a plan with no notes that button reads Keep planning. A handoff has Resume only.
- A revised plan is compared with the plan read before it in the same `review_dir`. The pane keeps its own copy of what was read, with the answer and notes, in `<app home>/astrolabe/plans-read.json` (`versions.js`; 20 folders, two plans each), since the session removes a plan's folder when it raises the next. A plan after one approved in this pane, or about something else, is a new plan. The strip counts the changes, Read tints them, and Show changes lists them, with each note sent before marked "changed" or "still there".
- When a newer plan waits, the strip of the old one offers Show new plan. It opens in the same tab, with any unsent notes.
- An answer carries at most 50 notes of 2000 characters. Past that the pane says so and sends nothing.

## Changing the contract

Bump `v`, add cases, and change the writer in the same week. A case is a folder in `cases/` with `item.json`, any answer files, and `case.json`:

```json
{ "expect": "open", "now_ms": 5000, "waiting": true, "file_sha": "<hash now, or null>" }
```

`expect` is a state or `refused`. An optional `folder` names the item's folder when it differs from its `id`. An optional `expect_ask` names the `ask` the item must parse to.
