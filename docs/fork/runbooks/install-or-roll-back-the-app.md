# Install or roll back the app

## Use this when

You want the latest build of Astrolabe on this Mac, or the latest one broke something and you want an older one back.

## Before you start

- To update, stand in any terminal. To roll back, stand in Ghostty or Terminal, in your `herdr-app` checkout.
- Your terminals and agents keep running through an update.
- It takes about a minute once the new build has downloaded.
- No Astrolabe on this Mac yet? Follow [Another Mac](../../browser-dev.md#another-mac-no-checkout) instead.

## Steps: update

1. See what is installed and what is ready:

   ```sh
   astrolabe-ctl stack status
   ```

   `current`, with the same `-fork-` version in both columns, means you have the latest build: stop here. An installed version with no `-fork-` in it is a build of your own. The updater leaves it alone until upstream's version number rises. **Cameron runs this** to put the published one back: `scripts/fork/app-install`, from your `herdr-app` checkout.

2. **Cameron runs this:** click **Restart** in Astrolabe. If there is no Restart button yet, open Settings → Updates and choose **Check now** first.

## Steps: roll back

A build from before browser profiles (2026-12-25) opens pages of a named profile in Personal. Close those panes first if that matters.

1. **Cameron runs this:** turn updates off, in Astrolabe under Settings → Updates. If the app will not open, edit `~/.config/astrolabe/settings.json` instead: change its `"updates"` line to `"updates": "off"`. If it has no such line, add `"updates": "off",` right after the first `{`. If it is missing, empty or only `{}`, make it `{"updates": "off"}`. Otherwise the app puts the newer build straight back.
2. List the builds you can go back to:

   ```sh
   scripts/fork/app-install --list
   ```

   ```text
      419  Wed Dec 23 11:43  perf(terminal): speed up Ghostty VT bridge, row cache, and grid scene layers  [latest]
      418  Wed Dec 23 11:05  chore(fork): retire the daily-update updater
      417  Wed Dec 23 10:55  feat(panel-bench): measure which Astrolabe panels lag  [CI failed]
      411  Tue Dec 22 21:43  feat(astrolabe): ship the relay inside the app, one stack status and upgrade  [installed]
   ```

3. **Decide:** pick the last build from before it broke. One marked `CI failed` or `CI not finished` cannot be installed.
4. **Cameron runs this**, with the number you picked. Astrolabe closes and opens again as that build:

   ```sh
   scripts/fork/app-install 418
   ```

## Steps: go forward again

1. **Cameron runs this:** set Settings → Updates to Automatic, choose **Check now**, then click **Restart**.

## It worked if

- **After a roll back**, the last lines say `installed` and the version, and `--list` marks that build `[installed]` (from the script's source; every check before the swap was run, the swap was not). The checks print these lines first. The download can take a few minutes:

  ```text
  checking browser-31f7da4139de7a5b80a90a018f133a486b42beb7
    CI passed
  downloading 0.1.21-fork-000419 (35 MB; nothing more shows until it is here)
    attestation verified
    signature and notarization verified
  ```
- **After an update**, `astrolabe-ctl stack status` shows the same version in both columns of the Astrolabe row, and `current`. Before it, the row looks like this:

  ```text
  name           installed           latest              state
  Astrolabe      0.1.21-fork-000411  0.1.21-fork-000418  update ready
  ```

## If it fails

- **`updates are not off`**: do step 1 of the roll back, then run the install again.
- **`the updater offers …, which is older than the installed …`**: nothing was installed. You have a newer build than the updater offers, so there is nothing to update. To go back to that older build on purpose, run the command the line ends with.
- **`GitHub did not answer`**: nothing was installed. Check the network and `gh auth status`.
- **`browser-daily did not finish`**: the build passed its checks, but the switch stopped. The `browser-daily:` line above it says what state the app is in. If it says Astrolabe is still running, force-quit it, then run the same command again. If it says the new app is installed but will not open or answer, pick another build.
- **`the download failed`**: nothing was installed. Run the same command again.
- **`CI has not finished`**: wait for it, or pick another build.
- **Any other `app-install:` line that names a build**: that build failed a check. Pick another one. No check can be skipped.
- **`command not found: astrolabe-ctl`**: the relay is not installed yet, or `~/.local/bin` is not on your `PATH`. Use the copy inside the app: `~/Applications/Astrolabe.app/Contents/Helpers/astrolabe-ctl stack status`.
- **`check the network; the app's update feed could not be read`**: GitHub did not answer. Try again later.
- **A merged change is not in the latest build**: builds appear only after CI passes on `master`. Run step 1 again later.
- **Astrolabe will not open, or is unusable:** **Cameron runs this**, from Ghostty or Terminal, in the `herdr-app` checkout: `bash scripts/browser-daily off`. It opens stock Herdr with the same terminals. If it says Astrolabe is still running, force-quit it, then `open /Applications/Herdr.app`. Relay approvals do not work there. To come back: `open -n ~/Applications/Astrolabe.app`, after quitting stock Herdr.

## Undo

A roll back undoes an update, and going forward undoes a roll back. The relay and `herdr-core` stay as they are both ways. Deleting a bad build's release on GitHub only stops new downloads: a Mac that already downloaded it still installs it. Ship a fixed build as well.

More: [how the app updates itself](../../browser-dev.md#keeping-it-current-the-apps-updater).
