# Install or roll back the app

## Use this when

You want the latest build of Astrolabe on this Mac.

## Before you start

- Stand in any terminal. You do not need a checkout.
- Your terminals and agents keep running through an update.
- It takes about a minute once the new build has downloaded.
- No Astrolabe on this Mac yet? Follow [Another Mac](../../browser-dev.md#another-mac-no-checkout) instead.

## Steps

1. See what is installed and what is ready:

   ```sh
   astrolabe-ctl stack status
   ```

   `current` on the Astrolabe row means you have the latest build: stop here.

2. **Cameron runs this:** click **Restart** in Astrolabe. If there is no Restart button yet, open Settings → Updates and choose **Check now** first.

## It worked if

Step 1 shows the same version in both columns of the Astrolabe row, and `current`. Before the update it looks like this:

```text
name           installed           latest              state
Astrolabe      0.1.21-fork-000411  0.1.21-fork-000418  update ready
```

## If it fails

- **`astrolabe-ctl: command not found`**: the relay is not installed. Open Astrolabe once: it installs its own.
- **`check the network; the app's update feed could not be read`**: GitHub did not answer. Try again later.
- **A merged change is not in the latest build**: builds appear only after CI passes on `master`. Run step 1 again later.
- **Astrolabe will not open, or is unusable:** **Cameron runs this**, from Ghostty or Terminal, in the `herdr-app` checkout: `bash scripts/browser-daily off`. It opens stock Herdr with the same terminals. Relay approvals do not work there. To come back: `open -n ~/Applications/Astrolabe.app`, after quitting stock Herdr.

## Undo

There is no one-step way back to an older build yet.

More: [how the app updates itself](../../browser-dev.md#keeping-it-current-the-apps-updater).
