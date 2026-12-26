# forgectl desk answers

What `forgectl desk status` really prints, for the script detail in the Asks panel
(`defaults/mods/astrolabe-asks`). Captured 2026-12-22 from forgectl `v0.72.0` and main `fb13276`,
with only the home folder and the session id changed.

| File | Command |
|---|---|
| `status-script.json` | main: `desk status 01-s --json --script` |
| `status-0.72.0.json` | 0.72.0: `desk status 01-s --json` |
| `no-script-flag-0.72.0.stderr` | 0.72.0: `desk status 01-s --json --script`, exit 2 |
| `no-such-item.stderr` | main: `desk status 77-nope --json --script`, exit 1 |

Capture them again when forgectl's shape changes; don't write one by hand. A hand-written one said
`"state": "pending"` where forgectl says `"waiting"`, and Skip never worked.
