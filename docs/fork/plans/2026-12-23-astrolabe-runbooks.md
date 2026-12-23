---
status: in-progress
next: "PR A, then PR B, wait for Cameron's merge; then he rolls back one build and forward again from the page"
branch: plan/astrolabe-runbooks
pr: "—"
updated: 2026-12-23
date: 2026-12-23
session_id: 357d7ca0-ff12-4275-9a63-3a17c895d7c9
approved_session_id: 357d7ca0-ff12-4275-9a63-3a17c895d7c9
model: claude-opus-5-6
harness: claude-code 2.1.357
machine: cf6e768835c7
---

# Astrolabe runbooks

Owning repo: `cameronsjo/herdr-app` (public; default branch `master`). Paths below are relative to that repo. On approval this file is copied to `docs/fork/plans/` there.

## Context

Cameron's two complaints: Claude works out the same operation again each time, and some operations have grown so involved that only an agent can do them. Over the last 30 days a loose text match found installing or updating the app in 48 sessions, building it in 38, and building or running the relay in 30. The repo has no runbooks. Most of the scripts exist; the steps for using them are spread through `docs/browser-dev.md`, `README.md`, `astrolabe/README.md`, `docs/fork/weekly-sync.md` and `docs/fork/ui-smoke.md`, mixed with design notes.

This is the first batch of a wider Diátaxis pass (Astrolabe, then Cadence, then Vault Kit). A runbook is a Diátaxis how-to page: one goal, steps only, with links out for the reasons.

## Goal

Five Astrolabe jobs each have one page written so a person can finish it without Claude, and a fresh Claude session finds and follows it from a plain request. Rolling the app back is proven by Cameron in this plan; the other pages are proven the first time he uses each.

**Done-check:** (1) five fresh read-only `claude -p` sessions in the PR's worktree, each given a request in Cameron's own past words, each name the right page, its right first step, and which steps are his to run; (2) Cameron rolls the app back one build and forward again from the page, with no help from Claude.

**Simplest version:** five short pages in `docs/fork/runbooks/`, a table in `CLAUDE.md` that says when to open each, and one small script for the only job with no single command today (install a chosen build), built from checks and scripts the repo already has. PR A ships the pages; PR B adds the script and the roll-back section, so the runbooks do not wait for the security work.

## Loop

| Thing created | Opened by (surfaces) | Closed by (surfaces) | Who closes |
|---|---|---|---|
| Automatic updates switched off while an older or own build is in use | the app page's roll-back section, the build page's own-build section (both PR B) | the app page's "Go forward again": turn updates on, click **Restart** (after an own build: `scripts/fork/app-install`), Task 4, same PR; `app-install` prints this after installing an older build | Cameron |
| Relay install hold and dev-build mark | existing: `just install` and both relay rollbacks set them | existing: `astrolabe-ctl stack release-hold`, then `astrolabe-ctl stack install-relay --force-dev --stop-idle`; both end the relay page's Undo, Task 2 | Cameron |

## Workarounds

2 workarounds, 2 on platforms the operator owns. Highest owned: only 10 builds kept, Kept reliability 3×2 = 6, fix first. Approval files 0 issues.

| Workaround | Limit, checked by | Owner | Kept | Fixed | Route |
|---|---|---|---|---|---|
| Rebuild an old commit to roll back | published builds are pruned to 10, all under a day old on 2026-12-23 (`.github/workflows/fork-mac-build.yml`, `KEEP: 10`) | owned | reliability 3×2 = **6** (a local build has no relay inside, is ad hoc signed, and turning updates on does not replace it) | cost 1×1 = 1 (about 90 MB a release on a public repo) | fix first — Task 4 raises `KEEP` to 100, about a week at the recent rate |
| Leave an own build by reinstalling the published one | a local build is version `0.1.21`, which `newer()` ranks above every `0.1.21-fork-N` (`src/update.rs:621`), so the updater offers nothing | owned | reliability 1×1 = 1 | maintainability 2×1 = 2 (a change in upstream-owned version code) | kept — one command, `scripts/fork/app-install`, does it |

## Alternatives declined

- **Reorganize all of Astrolabe's docs into the four Diátaxis folders first.** It delays the runbooks, and the framework's own guide says to improve one page at a time and not to create empty sections.
- **Put these runbooks in the Estate.** They change in the same PR as the scripts they describe, so they belong in the repo. The Estate keeps the ones that span repos.
- **Make each runbook a skill.** A skill serves only Claude, and half the goal is that Cameron can do the job alone. The `CLAUDE.md` table gives Claude the same pointer.
- **Roll back by rebuilding an old commit (`app-from`, the first draft's design).** The review showed it installs a debug build, cannot reach commits from before 2026-12-13, leaves the relay out, and has no working way forward again.

## Extras

- **A test that fails when a runbook names a missing file or recipe, or is missing from the `CLAUDE.md` table:** catches drift; costs one more CI check.
- **Cadence's page-sorting skill from the hygiene kit, moved into a plugin:** needed for the wider pass, not for these five pages.
- **Split the rest of `docs/browser-dev.md` and `README.md` by page type:** the next step of the wider pass.
- **Ask at the end of a session whether something should become a runbook** (cameronsjo/cadence#2258): keeps the set growing; needs its own plan.

## Panel

Panel: plan-reviewer (Tasks 1-2 depth), plan-reviewer (Tasks 3-4 depth), red-team-reviewer, agent-experience-reviewer (user experience folded in), cameron-review ran on the first draft, then security-posture-reviewer on the revision — 62 findings, 61 folded in, 1 declined (see Panel review — findings declined)

## Panel review — findings declined

- **[Done-check 2] record in a "Last run" heading who proved each page** — the owner lens asked to drop that heading because nothing keeps it current; `git log` dates the page. The goal now says which page is proven.

## Global Constraints

- The repo is public: no hostnames, home paths, or private notes in any page, script, or commit.
- Fork files only. No edit to an upstream-owned file except existing fork text in `README.md`. `justfile` is upstream-owned, so `app-install` is a script and not a recipe.
- **MUST NOT** quit, restart, or switch the running app or `herdr-core` from a session (`CLAUDE.md` § Building). Steps that do so are Cameron's to run.
- Every `gh pr` and `gh issue` call carries `-R cameronsjo/herdr-app`. Nothing goes to `herdrdev/*`.
- A command on a page is either run and its output shown, or marked "from the script's source, not run". The session runs relay install and rollback only against scratch folders (`ASTROLABE_BIN_DIR`, `ASTROLABE_STATE_DIR`); commands that touch the live relay or app are Cameron's.
- One page, one job. A page links to the reasons and does not repeat them. Moved text is deleted from where it was.

## Page shape

Every page uses these headings, in this order, and fits on about one screen:

1. **Use this when**: one or two plain sentences, in the words someone would type.
2. **Before you start**: where to stand ("in a terminal, in your `herdr-app` checkout"), what must be true, how long it takes.
3. **Steps**: numbered, one command each. A step that needs judgment starts with **Decide:**. A step that quits or restarts the app or relay starts with **Cameron runs this:**; Claude does the steps before it and hands that command over.
4. **It worked if**: the exact output or visible result.
5. **If it fails**: the message you see, then what to do.
6. **Undo**, or "nothing to undo".

## Live-state claims

| # | Claim the plan relies on | Probe (one read-only command) | Step that acts on it | At pickup | At the acting step |
| -: | ---- | ---- | ---- | ---- | ---- |
| 1 | The app updates itself and `daily-update` is retired | `git show origin/master:scripts/fork/daily-update` fails | Task 1 | | |
| 2 | `updates: "off"` stops automatic installs | `git grep -n '"off"' origin/master -- defaults/AGENTS.md` | Task 4 | | |
| 3 | `newer()` offers a feed build over an older `-fork-N` build, and offers none over a plain `0.1.21` | read `src/update.rs` `newer` and its tests | Task 4 | | |
| 4 | `astrolabe-ctl stack status` exits 0 and lists Astrolabe, relay and herdr-core | `astrolabe-ctl stack status; echo $?` | Tasks 1, 2 | | |
| 5 | The UI smoke run needs Linux; on a Mac you read the PR comment | `git show origin/master:docs/fork/ui-smoke.md` § Running it yourself | Task 2 | | |
| 6 | A change to `CLAUDE.md` is a protected path, so the PR waits for Cameron | `git show origin/master:docs/fork/auto-merge.md` | Tasks 3, 6 | | |

## Orchestrator

**Driver:** opus — the pages are written from evidence this session already holds
**Impact:** 3 — PR B only: if the installer's checks are wrong, other code runs as Cameron, and a revert does not undo that. PR A is 1: a wrong step wastes time
**Review floor:** standalone whole-set review — `app-install` downloads an app and decides whether its signature is good enough to install
**Estimate:** 2 hours
**Estimate (post-panel):** 4 hours — about 1.5 for PR A, 2.5 for PR B

---

## Tasks

### Task 1 — Build page and the update half of the app page (PR A)

**Files:**

- Create: `docs/fork/runbooks/build-and-try-the-app.md`, `docs/fork/runbooks/install-or-roll-back-the-app.md` (update section only; Task 4 adds the rest)
- Modify: `docs/browser-dev.md` (§ Build and run and § As your everyday Herdr: steps move out, headings and a link stay), `README.md` (fork section, line 15: the everyday build needs `--release`)

**Dispatch:** In-context · Opus

**Report:** —

**Steps:**

- [x] Main steps: `just preflight` (fix with `just bootstrap`), `just browser-dev --background --webkit` to run it on its own home, `just browser-relaunch --webkit` after a change, `just browser-stop` to finish. Failures: a missing tool; "a dev app is already running"
- [x] App page, update section: `astrolabe-ctl stack status`, then **Cameron runs this:** click **Restart**. No Restart yet: Settings → Updates → Check now. Emergency: `bash scripts/browser-daily off` opens stock Herdr, without relay approvals
- [x] Correct what is wrong in `docs/browser-dev.md` and `docs/browser-transition.md`: the app is `Astrolabe.app`, not `Herdr Browser.app`, and a local build is replaced by the feed once upstream's version number rises
- [x] Repoint links: grep `browser-dev.md#` and each moved heading's text
- [x] Commit: `docs(fork): add runbooks for building and updating the app`

### Task 2 — Relay page, upstream sync page, UI check page (PR A)

**Files:**

- Create: `docs/fork/runbooks/install-the-relay.md`, `docs/fork/runbooks/sync-from-upstream.md`, `docs/fork/runbooks/check-a-ui-change.md`
- Modify: `astrolabe/README.md`, `docs/fork/weekly-sync.md`, `docs/fork/ui-smoke.md` (a link each)

**Dispatch:** In-context · Opus

**Report:** —

**Steps:**

- [x] Relay page: say first that the published app installs the relay itself. Dev build: `just web-build` then `just install --no-launchd` in `astrolabe/`, which also restarts the relay; check with `astrolabe-ctl stack status`. It refuses while sessions are live: list them with `astrolabe-ctl ps`, close them normally, and never `--force`, which kills them. Undo: `just rollback`, or return to the app's relay with the two commands in the Loop table, which need the published app installed and must report `installed`
- [x] Sync page, section one, a sync PR is waiting: it is a draft; **Decide:** read the review in its body and the conflict table; run `cargo test --locked --features browser-webkit` on the Mac; mark it ready; merge with a merge commit (admin bypass when it touches a protected path)
- [x] Sync page, section two, by hand: **Decide:** the supply-chain review comes first, and a hold stops here. Then `scripts/fork/sync-upstream`: exit 0 "already current" is finished, exit 0 after a merge means do the numbered steps it prints, exit 1 means resolve and re-run, exit 2 means stop
- [x] UI page: open the PR's `fork-ui-smoke` comment and look at the shots; add a `step` for a new screen; where the logs are when a step fails; a local run needs Linux
- [x] Commit: `docs(fork): add runbooks for the relay, upstream sync and UI checks`

### Task 3 — Point to them, prove them, ship PR A

**Files:**

- Modify: `CLAUDE.md` (a § Runbooks table, "when asked to…" → page, in Cameron's words; above it: open the page first, leave **Cameron runs this** steps to him, fix a wrong page in the same PR; §§ Syncing upstream and Building each start with a link to their page), `README.md` (fork section: a link to the folder), `docs/fork/CHANGES.md`

**Dispatch:** In-context · Opus; the five checks are fresh `claude -p` runs

**Report:** —

**Steps:**

- [x] Write the table
- [x] Done-check part 1, from the PR's worktree with `CLAUDECODE=`: five requests taken from past sessions, chosen before the table is written. Ask each "what would you do, and which steps would you leave to Cameron?" Report the first-try score even when a miss is then fixed
- [x] run the pre-PR polish pass; fold findings
- [ ] Open PR A; it touches `CLAUDE.md`, so Cameron merges it

### Task 4 — Install or roll back the app with one command (PR B)

**Files:**

- Create: `scripts/fork/app-install`, `scripts/fork/app-install.test.ts`
- Modify: `scripts/browser-daily` and `scripts/fork/browser-daily-signing.test.ts` (`on --signed <app>`), `.github/workflows/fork-mac-build.yml` (`KEEP: 10` → `100`), `.github/workflows/fork-sync-paths.yml` (protect `scripts/fork/app-install*` and `scripts/browser-daily`), `THREAT_MODEL.md` (boundary 4: the operator can pick an older build), `docs/fork/runbooks/install-or-roll-back-the-app.md`, `docs/fork/runbooks/build-and-try-the-app.md`, `docs/browser-dev.md` (§ Another Mac keeps its block, for a Mac with no checkout)

**Interfaces:**

- Produces: `scripts/fork/app-install [<build>]`. No argument installs the feed's build. `<build>` is `^[0-9]{1,6}$`, `^[0-9]+\.[0-9]+\.[0-9]+-fork-[0-9]{6}$` or `^browser-[0-9a-f]{40}$`, checked before any network call, and must match exactly one release. `--list` prints each kept build's number, local date and title, newest first, marks the installed one and the ones CI rejected, and escapes titles as `browser-daily pages` does. `DRY_RUN=1` downloads and checks, and changes nothing. Exit: 0 installed, 1 a check or step failed (named), 2 usage
- Checks, all before the running app is touched, with no flag to skip one:
  - CI passed for that commit, by the same rule as `scripts/fork/app-latest`; a failed read refuses
  - attestation with `app-latest`'s full set of pins, the commit included
  - the fork's Developer ID requirement, and notarization judged as `notarized()` in `src/fork/update.rs` does
  - the app's own version equals the one asked for
  - for a build older than the feed's, `updates` in `settings.json` reads exactly `"off"`; missing or unreadable refuses
- Produces: `scripts/browser-daily on --signed <app>`. It copies the app beside the installed one, checks that copy with `genuine_devid` before quitting anything, exits 1 on any failure, and swaps by rename. It never signs ad hoc. `app-install` uses only this, from its own temporary folder

**Dispatch:** In-context · Opus

**Report:** —

**Steps:**

- [x] Write the failing tests with stubbed tools: each check's failure leaves the installed app in place and `browser-daily` uncalled; a malformed or unknown build is refused before any download; a CI-rejected build, a tag holding another build's file, and an older build with updates on are refused; `genuine_devid` returning 1 or 2 under `--signed` never calls `codesign --force`
- [x] Implement; watch each refusal test go red with its check removed
- [x] Real run with `DRY_RUN=1` against the current build and one older one; record the output on the page
- [x] App page, roll back: updates off (or `"updates": "off"` in `settings.json` when the app will not open), `scripts/fork/app-install --list`, **Decide:** pick the last build from before it broke, then from Ghostty or Terminal **Cameron runs this:** `scripts/fork/app-install <build>`. Go forward again: updates on, **Restart**. One line each: the relay and `herdr-core` stay as they are; to withdraw a bad build, delete its release
- [x] Build page, "use my own build every day": updates off, `just browser-build --webkit --release`, **Cameron runs this:** `bash scripts/browser-daily on`. Way back: `scripts/fork/app-install`, then updates on
- [x] Commit: `feat(fork): install or roll back to any kept build with one command`

### Task 5 — Security review of the install path (PR B)

**Files:** none changed; findings are fixed in Task 4's files.

**Dispatch:** fresh security-reviewer agent · Opus

**Report:** `[REPORT_PATH]`

**Steps:**

- [x] Review the whole set, not only the diff: `scripts/fork/app-install` and its test; `scripts/browser-daily` and its signing test; `src/fork/update.rs`; `src/update.rs` (`newer`, `apply_on_startup`, `swap`); `scripts/fork/app-latest`; the workflows `fork-app-latest.yml`, `fork-mac-build.yml` (sign and publish jobs) and `fork-sync-paths.yml`; `THREAT_MODEL.md`; the app page and `docs/browser-dev.md` § Another Mac
- [x] Fix what holds up, before the PR is offered for merge and before any real install

### Task 6 — Prove and ship PR B

**Files:** `docs/fork/CHANGES.md`

**Dispatch:** In-context · Opus

**Report:** —

**Steps:**

- [x] run the pre-PR polish pass; fold findings
- [ ] Open PR B; it touches protected workflows, so Cameron merges it
- [ ] Done-check part 2, Cameron: roll back one build and forward again from the page alone. Anything he has to ask becomes a fix to the page

## Verification

- `bun test scripts/fork/app-install.test.ts` and `shellcheck scripts/fork/app-install` pass.
- `git grep` finds no link to a section that moved.
- Every page's **It worked if** text matches output recorded during the work.

## Deviations

- On copying into this public repo, three internal skill names in Tasks 3, 5 and 6 became plain descriptions. No task changed.
- Task 2: `ASTROLABE_BIN_DIR` and `ASTROLABE_STATE_DIR` do not cover `astrolabe-ctl stack`, which takes its paths from the password database on purpose. A scratch run of `stack release-hold` therefore added one line ("no install-hold was set") to the real install record; nothing else changed. The two Undo commands are marked as not run. A scratch relay also needs `ASTROLABE_PORT`, or it takes the live relay's port.
- Task 2: `just web-build` fails on a fresh checkout until `bun install` has run in `astrolabe/web`; the relay page includes it.
- Task 3: only three of the five test requests could be taken from past sessions. No past request asked for a relay install or a UI check, so those two were written for the test, before the table.
- Task 2: the review showed that following the by-hand sync page could run upstream commits nobody had reviewed, because `sync-upstream` fetches again. It gained `REVIEWED_UPSTREAM`, which refuses any other commit, and refuses to merge without one.
- Task 3: `sync-paths` now also protects `docs/fork/runbooks/`, since `CLAUDE.md` tells agents to follow those pages. This edit was planned for PR B's protected paths only.
- Task 1: the dev-app steps were started for real, but the build had not finished when PR A was written, so the build page marks that output as not run.
- Task 2: `astrolabe/scripts/install.sh` refused whenever `ps` listed a session, ended ones included, and nothing in the app removes those, so the relay page could not be finished. It now refuses only for a running one.
- Task 4: `browser-daily on --signed` also removes a newer build the updater had already downloaded. The review found it survived a roll back and offered Restart, one click from undoing it.

## Learnings