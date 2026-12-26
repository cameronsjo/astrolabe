# Auto-merge for Claude PRs

Cloud Claude sessions can't merge or turn on auto-merge themselves. The `auto-merge` job in `.github/workflows/fork-sync-paths.yml` does it for them, acting as the fork's auto-merge GitHub App, so a reviewed Claude PR merges itself once CI passes.

## How a session uses it

1. Open the PR from a `claude/*` branch as a draft.
2. Review it at its head.
3. Mark it ready for review. The job sets commit status `auto-merge` on that head and turns on auto-merge (a merge commit) for that exact head. GitHub merges once the required checks pass. If they already passed, the job merges at once, also when a check the ruleset doesn't require is red or cancelled (GitHub calls that "unstable"; a merge of master cancels some of this job's own runs, which does it). A later event (an edit, say) turns auto-merge on again only for a head the App already marked, which finishes a run cancelled after the mark.
4. A push after that, a fix or a merge of master, gives the PR a head without the `auto-merge` status, so the job turns it back into a draft, which turns auto-merge off. Review the new head, then mark it ready again.

A PR opened ready, not as a draft, or reopened, gets auto-merge at once. Open drafts. To stop a Claude PR from merging, make it a draft.

The `auto-merge` status means "the session marked this head ready", not that anyone reviewed it: the session's own code and security review is the review. Only the App's own status counts.

A PR that touches protected paths (the guard workflow, this file, the runbooks, `docs/browser-dev.md`, agent configuration, the key-holding scripts in `scripts/fork/`, or a secrets, token, permissions or trigger line in a workflow; see `docs/fork/weekly-sync.md` § Trust) fails `sync-paths`, so this job never runs for it. Cameron merges those with the admin bypass.

On a `claude/*` PR, don't turn auto-merge on by hand: its head has no `auto-merge` status, so the job drafts it. Mark it ready instead, or merge it yourself.

## Known limits

- The draft-on-push runs after `sync-paths` passes on the new head. If `test` and `browser-webkit` pass first, GitHub can merge the pushed head before the job drafts it. CI takes minutes and the job about one, so this is unlikely, not impossible.
- If `sync-paths` fails on a pushed head, the job is skipped and auto-merge stays on, but the failed required check blocks the merge.
- If the run that should turn auto-merge on is cancelled before it marks the head (another event on the PR, such as an edit, arrives within seconds), auto-merge stays off with no error. Mark the PR draft and ready again.
- A person who turns auto-merge off on a marked head and then edits the PR turns it back on. To stop a Claude PR, make it a draft.

## Why an App

- Not the workflow's job token: GitHub starts no workflows from a merge made under it, so master's CI and the Mac build would not run.
- Not a personal token: it would act as Cameron, who can bypass ruleset 27338965's required checks.
- The App has no bypass (never add it to ruleset 27338965's bypass list: the job merges a PR GitHub calls "unstable" directly, and only the ruleset holds that merge to the required checks), shows up under its own name, and its key never expires. Its key lives in an environment only `master` may deploy to, and the job runs from `pull_request_target` (master's copy, nothing checked out), so no PR branch can read it. It is a second App: the `sync-paths` App keeps `checks: write` alone.

## Setting it up (Cameron, once)

1. **Create the App.** GitHub → Settings → Developer settings → GitHub Apps → New GitHub App.
   - Name: `herdr-app auto-merge` (any unused name works). Homepage URL: `https://github.com/cameronsjo/astrolabe`.
   - Webhook: untick Active.
   - Repository permissions: Contents read and write, Pull requests read and write, Commit statuses read and write. Leave every other permission at No access, Workflows included.
   - Where can this App be installed: Only on this account.
   - Create it, and note its Client ID.
2. **Make a private key** on the App's page (Generate a private key, downloads a `.pem`).
3. **Install it** on `cameronsjo/astrolabe` only.
4. **Set up the environment first, then the secret.** The first `claude/*` PR event after this job reaches master may already have created `auto-merge` with no rule, so set the rule even if it exists. Never add the secret before the rule.

   ```bash
   gh api -X PUT repos/cameronsjo/astrolabe/environments/auto-merge --input - <<'JSON'
   {"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
   JSON
   gh api -X POST repos/cameronsjo/astrolabe/environments/auto-merge/deployment-branch-policies -f name=master -f type=branch
   gh api repos/cameronsjo/astrolabe/environments/auto-merge/deployment-branch-policies --jq '.branch_policies[].name'   # must print only: master
   gh secret set AUTO_MERGE_APP_KEY --env auto-merge -R cameronsjo/astrolabe < path/to/the-key.pem
   ```

   Then delete the `.pem`. Never put the key in a repository secret: any same-repo PR's workflow can read those.
5. **Turn it on:** `gh variable set AUTO_MERGE_APP_CLIENT_ID -R cameronsjo/astrolabe --body <Client ID>`.
6. **Check it.** The next Claude PR marked ready shows "auto-merge on" in the `auto-merge` job's log and auto-merge enabled on the PR.
