# Sync from upstream

## Use this when

You want this fork updated from upstream Herdr. A weekly job does it and opens a pull request, so look for a waiting one first.

## Before you start

- Stand in a terminal, in your `herdr-app` checkout on a Mac, with `gh` signed in and `just preflight` passing.
- See whether a sync is waiting:

  ```sh
  gh pr list -R cameronsjo/herdr-app --search "head:sync/upstream"
  ```

  A line means use the first section. Nothing means use the second.

## Steps: a sync is waiting

1. Open it: `gh pr view <number> -R cameronsjo/herdr-app --web`.
2. **Decide:** read the reason it was held, at the top, then the supply-chain review and the conflict table. Close the pull request if you do not want the change.
3. Test it on this Mac, in its own folder:

   ```sh
   git fetch origin
   git worktree add --detach .claude/worktrees/sync-review origin/<branch>
   cd .claude/worktrees/sync-review && just bootstrap
   bash scripts/fork/with-toolchain cargo test --locked --features browser-webkit
   ```

4. **Cameron runs this:** mark it ready, then merge it with a merge commit once its checks pass:

   ```sh
   gh pr ready <number> -R cameronsjo/herdr-app
   gh pr merge <number> -R cameronsjo/herdr-app --merge
   ```

   If `sync-paths` is red, the change touches a protected file. Having read it in step 2, add `--admin` to the merge.

5. Go back to your checkout and remove the test folder:

   ```sh
   cd ../../.. && git worktree remove --force .claude/worktrees/sync-review
   ```

## Steps: sync by hand

1. **Decide:** review what upstream changed before running any of it, by the rules in step 1 of [the routine's prompt](../weekly-sync.md#routine-prompt). A security hold stops here.
2. Run the sync, as often as it takes:

   ```sh
   scripts/fork/sync-upstream; echo "exit $?"
   ```

   - `exit 0` with `already current`: finished, nothing to do.
   - `exit 0` with a `Next:` list: do that list. It ends with a draft pull request. Then use the section above.
   - `exit 1`: resolve the conflicts it lists ([how](../../../CLAUDE.md#syncing-upstream)), `git add` them, and run it again.
   - `exit 2`: stop and read the `error:` line.

## It worked if

The pull request shows as merged. The app offers the new build once CI passes on `master`: see [Install or roll back the app](install-or-roll-back-the-app.md).

## If it fails

- **A test fails only on the sync branch**: do not merge. Leave the pull request a draft and say what failed in a comment.
- **`gh` talks about `herdrdev/herdr-app`**: the `-R cameronsjo/herdr-app` is missing. Nothing may be posted there.

## Undo

Before the merge, close the pull request. After it, revert the merge commit in a new pull request.

The commands here are from the scripts' source and this repo's rules, not run.
