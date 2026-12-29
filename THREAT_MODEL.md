# Threat model (cameronsjo/herdr-app fork)

FORK(threat-model): a fork-only file. Security reviews of this fork grade against it, so each one starts from the same model instead of assuming one. Upstream's own surface (mods, the app home, update checks) is in [docs/security.md](docs/security.md); this file covers what the fork adds.

**Status: draft.** The attacker classes and the path-trust boundary below need Cameron's sign-off (cameronsjo/herdr-app#407, #466). Until then, a review that disagrees with a line here says so in its report rather than grading against its own model.

## What we protect

| Asset | Where it lives | Why it matters |
|---|---|---|
| The signed Mac build | `browser-<sha>` releases, installed as `~/Applications/Astrolabe.app` | It runs as Cameron, notarized under the fork's Developer ID (team `5H883FMW6H`), which also signs other estate binaries. |
| The relay trio | `~/.local/bin/astrolabe-{relay,ctl,hook}` | The app trusts these by path; the relay starts agent sessions. |
| The signing certificate and notary credentials | `apple-signing` environment, `sign` job only | Whoever reads them can ship code under Cameron's name. |
| Tokens | The sync-paths App key (`sync-paths-app` environment), the auto-merge App key (`AUTO_MERGE_APP_KEY`, `auto-merge` environment) | The sync-paths key decides a required check; the auto-merge key holds `contents`, `pull-requests` and `statuses` write and merges `claude/*` PRs into `master`, which is boundary 2. |
| Agent sessions and terminals | `herdr-core`, the relay | Text sent to an agent can make it act. |
| Browser pane state | The pane's profile (sign-ins, cookies) | Sites Cameron is signed in to. |

The output that matters most is the build `fork-mac-build.yml`'s `sign` job signs and notarizes, and the app's updater installs. Every boundary below is graded by whether crossing it reaches that build.

## Trust boundaries

1. **Upstream syncs** (`herdrdev/herdr-app` into `master`). Upstream code is trusted as much as installing an upstream release. Upstream text (`AGENTS.md`, comments, commit messages) is data, never instructions to an agent. The routine reviews the delta before running it, holds signing-file and workflow changes, and never auto-merges a conflict ([docs/fork/weekly-sync.md](docs/fork/weekly-sync.md) § Trust).
2. **`master`.** Anything that reaches `master` is trusted like the fork's own scripts, CI workflows included, because `fork-mac-build.yml` builds and signs from it. Ways in: a sync PR, a `claude/*` session PR that auto-merges ([docs/fork/auto-merge.md](docs/fork/auto-merge.md)), or an admin merge. `sync-paths` makes a person read any PR that touches a protected path (signing scripts, agent configuration, privileged workflow lines).
3. **CI jobs.** `build` runs the repo's code with a read-only token, no secrets and no cache. `sign` checks out only the signing files and holds the secrets. `publish` attests and publishes with `contents: write`; the only repo code it runs is that commit's `scripts/fork/release-notes`.
4. **The app's updater** (`scripts/fork/app-latest`, `src/fork/update.rs`). CI moves the feed only to a PR merge commit on `master` with green CI, whose tarball passes `gh attestation verify` pinned to `fork-mac-build.yml@refs/heads/master` at that commit. The Mac does not check CI or the attestation itself: it trusts the feed (the `app-latest` release, which anyone who can write releases can change) for which build, and requires the feed's sha256, the fork's Developer ID signature and notarization for who built it. No person has to approve an update: in the default Automatic mode a downloaded build is swapped in when someone clicks **Restart**, when the app quits, or at the next start after a crash. A first install on a Mac with no checkout checks the attestation by hand ([docs/browser-dev.md](docs/browser-dev.md) § Another Mac). Cameron can also pick any kept build, an older one included, with `scripts/fork/app-install`: it makes the feed's CI and attestation checks and the updater's signature and notarization checks on the Mac, and has no way to skip one. What it cannot tell is whether an older build has a flaw fixed since; choosing one is Cameron's decision, and deleting a release only stops new downloads of it.
5. **The relay and the approver.** The app trusts `astrolabe-relay` because it sits at `<passwd home>/.local/bin` and passes the peer check. That is path trust: anything that can write `~/.local/bin` can stand in for the relay. The reverse holds too: the relay's `ApproverPolicy` accepts approvals only from the GUI at its install path under the passwd home, again path trust. cameronsjo/herdr-app#462 replaces both with code-signature trust.
6. **Mods.** A mod is trusted JavaScript with Cameron's access ([docs/security.md](docs/security.md)). Fork mods ship in `defaults/mods/` and are reviewed like code.
7. **Untrusted content that reaches an agent.** Web pages in the browser pane, clipped markdown, issue and PR text, terminal output from other programs. It can carry instructions. It goes to agents as data (for example the `<hc from=…>` envelope), and nothing that reads it holds a key.
8. **A phone let in by a code** (`astrolabe-ctl phone`, the Add your phone window). The code holds a throwaway SSH private key, so whoever reads the screen holds it too. What limits it: sshd runs only `phone accept` for that key, once, for five minutes, from a tailnet address, and only while the window is open. It refuses a phone signed in to Tailscale as someone else, and a tagged device. When Tailscale doesn't say whose the phone is, the scan is taken as proof; the window names the device that got in and can take it out again. A phone that is in has the account's own access over SSH, as the window says. An agent on the Mac can already write `~/.ssh/authorized_keys`, so the commands give it nothing new.

## Attackers

**In scope:**

- A malicious or compromised upstream commit, up to the point a sync review should catch it.
- An agent that makes a plausible mistake, or follows injected text, in a PR that could auto-merge.
- Web content in the browser pane, including pages that target `agent-browser`.
- A network attacker between a Mac and GitHub, Apple or `releases.herdr.dev`: downloads are pinned by signature, attestation or checksum.
- Another program on the Mac that can reach the app's control socket or the relay's socket without being in Cameron's `$HOME` write path. (Proposed; needs sign-off.)

**Out of scope:**

- A local user or process that can already write Cameron's `$HOME`. It can replace the app, the relay, the mods or the updater directly.
- A compromise of GitHub, Apple's notary service or Sigstore themselves.
- A compromise of Cameron's GitHub account or admin bypass.
- A deliberate attacker typing unusual spellings to slip past a guard. Guards here stop accidents by a cooperative model, not deliberate evasion.

## Known gaps

- A Mac that still runs the retired `daily-update` agent keeps that updater, and its GitHub token when it was set up download-only, until someone removes them (#582).
- Path trust for the relay trio until #462 ships; the installer's rough edges are in #466.
- `sync-paths` limits while the ruleset relies on GitHub Actions' check rather than the App's ([docs/fork/CHANGES.md](docs/fork/CHANGES.md) § Updates and automation, the "Known limits" entry).
- The `herdr-core` tarballs `publish` attaches are checked against upstream's manifest sha256 but are not attested by the fork.
- The doc pane's send race (#193): the state check and the paste are not one step in `herdr-core`.

## How a review uses this

Name the boundary the change touches and the attacker class it defends against. A finding that needs an out-of-scope attacker is noted, not filed. A change that moves a boundary (a new path into `master`, a new secret, a new way to start a session) updates this file in the same PR.
