# The sync-paths App

`sync-paths` (`.github/workflows/fork-sync-paths.yml`) is the required check that stops a PR from merging without a person when it changes protected paths (`docs/fork/weekly-sync.md` § Trust). While GitHub Actions reports it, a workflow added in a same-repo PR can report a passing job with the same name. Pinning the check to GitHub Actions (`integration_id` 15368) doesn't help, because the fake reports through Actions too (cameronsjo/herdr-app#62).

The fix is a GitHub App that only this repo installs. The workflow posts the rules' result as that App's `sync-paths` check run, and the ruleset requires `sync-paths` from that App. A PR's workflow can't post as the App, because the App's key lives in an environment that only `master` may deploy to.

## How it fits together

- The `sync-paths` job runs from `pull_request_target`, so it is always master's copy of the workflow, and it checks out nothing from the PR.
- It runs only for PRs based on `master` (`branches: [master]`). The ruleset requires the check on `master` alone, and the environment deploys to `master` alone, so a stacked PR (based on another branch) would only be refused the environment and fail with no reason given; it now shows no `sync-paths` check. Retargeting a PR to `master` is an `edited` event, so the check runs then. If it doesn't appear after a retarget, edit the PR's description once.
- The job uses the environment `sync-paths-app`. Its deployment branches are `master` only, so a `pull_request` workflow from a PR branch is refused the environment and never sees its secret.
- Before the rules run, the step "Mark sync-paths in progress as the App" signs a JWT with the App's key, asks for an installation token scoped to this repo with `checks: write` alone, and posts an `in_progress` `sync-paths` check run on the PR's head commit, so an earlier App result on that commit stops counting once the post lands, near the start of the run. Its API calls retry 3 times. If the post fails, the job fails, but once the ruleset requires the App's check a failed Actions job blocks nothing: a run that can't mint the token (an API outage, a bad key) posts nothing, and an earlier App result on that commit still stands. Before the post lands, a new PR at a head another PR already passed reads green. Both gaps are known limit (3) in `docs/fork/CHANGES.md`. It is the only step that reads the key; it leaves the token and the check run's id in the runner's temp directory for the last step. Both App steps run only when the repo variable `SYNC_PATHS_APP_ID_V2` is set.
- After the rules run, the step "Post the result as the sync-paths App" completes that same check run (PATCH by id) with the result. If the first step got a token but has no check-run id (its post failed, or the run was cancelled before it finished), it posts a new completed failure instead. Without a token it posts nothing: whatever App check that commit already had stands, a previous run's pass included. A cancelled run completes its check run as a failure, because posting nothing would leave it in progress. A run superseded by `cancel-in-progress` completes its own, older check run, so its failure no longer replaces the newer run's result. (Only if the superseded run's `in_progress` post reaches GitHub after the newer run's does its failure become the newest check, which blocks a good PR until its next event: the safe way to be wrong.) The summary's code fence is longer than any run of backticks in the rules' output, so a branch name with backticks can't close it.
- A check run belongs to a commit, not a PR, so a passing PR would also pass every other PR whose head is the same commit. Before posting a pass, the step lists the open PRs at that head; if there is any other, it posts a failure for all of them, and Cameron merges with the admin bypass. This narrows the shared-head case without closing it: see `docs/fork/CHANGES.md` § Known limits.
- The Actions job keeps failing on its own when the rules fail, so the check means the same thing before the App is set up as after.

## The Actions policy that lets it run

Since 2026-12-02, GitHub blocks `pull_request_target` by default in public repos. Without an exception, every `sync-paths` run ends in `startup_failure` ("workflow file issue"), and every PR waits on the required check (cameronsjo/herdr-app#111).

- Repo Actions policy 21211 is the exception that lets the job run. It is a `restrict_action_events` policy with `allowed_events: [pull_request_target]`, scoped by `conditions.workflow_path.include: [.github/workflows/fork-sync-paths.yml]`.
- The policy list shows `conditions: null`. To see the scope, read the policy itself: `gh api -H 'X-GitHub-Api-Version: 2026-03-10' repos/cameronsjo/astrolabe/actions/policies/21211`.
- If you rename the workflow file, update the policy's `workflow_path` in the same change. Otherwise `sync-paths` stops running and every PR is blocked.
- A `startup_failure` run can't be retried. A new PR event runs it again: edit the PR's description once, or push. Make one change, not an edit and its undo: two quick events start a run only to cancel it. Don't toggle draft to do it: turning a PR back into a draft turns its auto-merge off.

## Setting it up (Cameron, once)

1. **Create the App.** Go to GitHub → Settings → Developer settings → GitHub Apps → New GitHub App.
   - Name: `herdr-app sync-paths` (any unused name works).
   - Homepage URL: `https://github.com/cameronsjo/astrolabe`.
   - Webhook: untick Active.
   - Repository permissions: Checks, Read and write. Leave every other permission at No access.
   - Where can this App be installed: Only on this account.
   - Create it, and note the App ID shown at the top of its page.
2. **Make a private key.** On the App's page, choose Generate a private key, which downloads a `.pem` file.
3. **Install it** on `cameronsjo/astrolabe` only (Install App → Only select repositories).
4. **Set up the environment.** In the repo, go to Settings → Environments and open `sync-paths-app`, or create it with New environment if it isn't listed. The first `sync-paths` run after this workflow reached master created it with no deployment rule, so check the rule even when it already exists. Under Deployment branches and tags, pick Selected branches and tags and add a branch rule `master`. Add no tag rule: a tag named `master` would get the key. Add an environment secret `SYNC_PATHS_APP_KEY` holding the whole `.pem` file. Put this secret on the environment only, never as a repository secret: a repository secret is readable by any same-repo PR's workflow. Then delete the downloaded `.pem`.
5. **Turn it on.** Add a repository variable `SYNC_PATHS_APP_ID_V2` set to the App ID (Settings → Secrets and variables → Actions → Variables).
6. **Check it.** Push any change to an open PR. The PR should now show two `sync-paths` checks, one from GitHub Actions and one from the App, with the same result.
7. **Require the App's check.** In ruleset 27338965, change the required `sync-paths` check's source from GitHub Actions (or any source) to the new App. Leave `test` and `browser-webkit` as they are.
8. **Stage a fake once.** Open a throwaway same-repo PR that adds a workflow whose job is named `sync-paths` and passes, on a `claude/*` branch that touches `scripts/fork/mac-sign`. It must stay blocked: the App's check fails, and the fake Actions job doesn't count. Then open a second PR from a branch outside `claude/*` and `sync/*` at the same commit and edit its title: both must stay blocked. Then close both PRs and delete their branches.

## Rotating or removing it

- Rotate the key by generating a new one on the App's page, replacing `SYNC_PATHS_APP_KEY`, and deleting the old key on the App's page.
- Before removing the App, switch the ruleset's `sync-paths` source back to GitHub Actions; otherwise every PR waits forever on a check that no longer comes. Then unset `SYNC_PATHS_APP_ID_V2`.
