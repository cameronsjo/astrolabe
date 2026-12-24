# Sync from upstream

## Use this when

You want this fork updated from upstream Herdr. A weekly job does it and opens a pull request, so look for a waiting one first.

## Before you start

- Stand in a terminal, in your `herdr-app` checkout on a Mac, with `gh` signed in and `just preflight` passing.
- See what is waiting:

  ```sh
  gh pr list -R cameronsjo/herdr-app --search "head:sync/upstream" --json number,title,headRefName,isCrossRepository
  gh issue list -R cameronsjo/herdr-app --search "sync in:title"
  ```

  An open issue about a security hold stops everything until Cameron has read it. A pull request with `"isCrossRepository":false` means use the first section. Nothing means use the second.

## Steps: a sync is waiting

1. Read it, and note the commit on the first line, which is the one you are reading. One call gets both, so a push can't come between them:

   ```sh
   gh pr view <number> -R cameronsjo/herdr-app --json headRefOid,title,body --jq '.headRefOid, .title, .body'
   ```

   If its supply-chain review is missing, or it merges a later upstream commit than its review names, do steps 1 and 2 of the second section first.
2. **Cameron decides this:** whether to take the change, from the reason it was held, the review and the conflict table. Claude sums it up and waits: the next step runs the new code on this Mac.
3. Test exactly that commit, in its own folder:

   ```sh
   git fetch origin && git worktree add --detach .claude/worktrees/sync-review <commit> &&
     cd .claude/worktrees/sync-review && just bootstrap &&
     bash scripts/fork/with-toolchain cargo test --locked --features browser-webkit
   ```

   Pass or fail, clean up after: `cd ../../.. && git worktree remove --force .claude/worktrees/sync-review`.

4. **Cameron runs this:** `gh pr ready <number> -R cameronsjo/herdr-app`
5. Wait for its checks: `gh pr checks <number> -R cameronsjo/herdr-app --watch`
6. **Cameron runs this**, with the same commit:

   ```sh
   gh pr merge <number> -R cameronsjo/herdr-app --merge --match-head-commit <commit>
   ```

   If it says the head changed, go back to step 1. If `sync-paths` is the only red check, it lists protected files. Cameron reads the changes to those files (`gh pr diff`), then adds `--admin`. Never add it while `test` or `browser-webkit` is red or unfinished.

## Steps: sync by hand

1. See what upstream changed, running none of it:

   ```sh
   git fetch upstream && git fetch origin && git rev-parse upstream/master
   git log --stat origin/master..upstream/master
   git diff origin/master...upstream/master
   ```

   If there is no `upstream` remote: `git remote add upstream https://github.com/herdrdev/herdr-app.git`.

2. **Decide:** is it safe to run? Step 1 of [the routine's prompt](../weekly-sync.md#routine-prompt) says what to read and what counts as HELD. A security hold stops here. Keep the review for the pull request.
3. Merge exactly the commit you reviewed (needs `bun` and `cargo-about` 0.9.3):

   ```sh
   REVIEWED_UPSTREAM=<commit from step 1> scripts/fork/sync-upstream; echo "exit $?"
   ```

   - `exit 0` and a `Next:` list: stop running it and do that list. Put your review in the draft pull request it ends with, then use the section above.
   - `exit 0` and `already current … (origin/master has it)`: finished. Without the part in brackets, the merge is done but not pushed: go to the `sync-upstream-<date>` folder in `../herdr-app-worktrees` and do the `Next:` list, which is at the end of `scripts/fork/sync-upstream`.
   - `exit 1`: resolve the conflicts [by these rules](../../../CLAUDE.md#syncing-upstream) in the folder on the `Worktree:` line, `git add` them there, and run it again.
   - `exit 2`: read the `error:` line. `upstream moved` means go back to step 1. `an unfinished sync` means an earlier one stopped half-way: the line says how to finish or drop it.

## It worked if

The pull request shows as merged. The app offers the new build once CI passes on `master`: see [Install or roll back the app](install-or-roll-back-the-app.md).

## If it fails

- **`already exists` in step 3**: an old test folder is in the way. Run the clean-up command from the checkout, without its `cd`, then step 3 again.
- **A test fails**: do not merge. Leave the pull request a draft and say what failed in a comment.
- **`gh` talks about `herdrdev/herdr-app`**: the `-R cameronsjo/herdr-app` is missing. Nothing may be posted there.

## Undo

Before the merge, close the pull request. After it, revert the merge commit in a new pull request.

The commands here are from the scripts' source and this repo's rules, not run.
