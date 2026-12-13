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
| `run` | string | `[A-Za-z0-9_-]`, 1 to 64; a fresh nonce per raise |
| `title` | string | 1 to 200 characters, none of them hidden (below) |
| `file` | string | absolute path, no `..`, none hidden, at most 4096 bytes |
| `sha` | string | SHA-256 of `file` when raised, lowercase hex |
| `urgency` | string | `blocking`, `soon`, `fyi` |
| `raised_ms` | int | ms since the Unix epoch |
| `expires_ms` | int or null | when the session stops waiting; after `raised_ms` |
| `cwd` | string or null | same rule as `file`; the folder the session works in, for display |

Numbers are written as integers (`1`, never `1.0`). Hidden characters are controls, format and bidi marks, line separators, fillers (U+115F, U+1160, U+3164, U+FFA0), variation selectors and tag characters: the list is `hidden` in `src/fork/review.rs`.

The kind decides the pane and its buttons. Everything the pane shows comes from `file` (a plan's markdown, a slate's `slate.json`). The app hashes the same bytes it draws, from one read, and offers an answer only while that hash equals `sha`.

A folder is raised once. To ask again, the session writes a new folder with a new `id`; the old one becomes superseded or is closed.

## Answers

```json
{ "v": 1, "run": "r_8f2c", "sha": "<item sha>", "choice": "approve_notes",
  "notes": [{ "quote": "three times", "text": "Once." }] }
```

- `response.json` and `closed.json` are created once and never replaced, as the Decisions pane does today. The app writes a temporary file and links it into place, so a half-written answer never appears.
- An answer counts only when its `run` and `sha` match the item. An answer given on an older version of the file never approves a newer one.
- `closed.json` is `{ "v": 1, "run": ..., "reason": "dismissed" }`. `delivered.json` is `{ "v": 1, "run": ... }`. These two need only the matching `run`.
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

Checked in this order: closed, delivered, orphaned, superseded, answered, expired, open. An answer that lands after `expires_ms` still counts. Only `open` takes an answer. Whether the app has drawn an item yet is the app's own state, not the folder's.

## Limits for readers

Labels and folders are written by other processes, so a reader:

- opens `item.json`, the answer files and `file` only as regular files, without blocking (a FIFO or device is refused), and follows no symlinked item folder;
- reads at most 64 KiB of `item.json` or an answer file, and 1 MiB of `file`;
- lists at most 64 items per `review_dir`.

## Changing the contract

Bump `v`, add cases, and change the writer in the same week. A case is a folder in `cases/` with `item.json`, any answer files, and `case.json`:

```json
{ "expect": "open", "now_ms": 5000, "waiting": true, "file_sha": "<hash now, or null>" }
```

`expect` is a state or `refused`. An optional `folder` names the item's folder when it differs from its `id`.
