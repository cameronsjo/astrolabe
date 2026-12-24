# Install the relay

## Use this when

You changed the Astrolabe relay (the background service behind the Chat pane and approvals) and want your own build of it running.

Otherwise you do not need this page: the published app installs the relay it carries by itself.

## Before you start

- Stand in a terminal, in the `astrolabe/` folder of a checkout you will keep: the relay serves its web pages from there.
- Installing restarts the relay, which ends any session running in it.
- The first build takes about 15 minutes.

## Steps

1. Build the relay's web pages:

   ```sh
   (cd web && bun install --frozen-lockfile) && just web-build
   ```

2. List the relay's sessions:

   ```sh
   astrolabe-ctl ps
   ```

   Answer any approval that is waiting in Astrolabe: the restart drops it, so step 3 refuses while one waits. No `"live":true` in the list: go on. Rows with `"live":false` are not running inside the relay: they ended, or were handed to a terminal, and a restart does not stop them. If any row says `"live":true`, stop: **Cameron** finishes or closes that session in Astrolabe. Claude never closes one, and nobody uses `astrolabe-ctl kill` for this.

3. **Cameron runs this:** build, install and restart the relay:

   ```sh
   just install --no-launchd
   ```

## It worked if

Step 3 prints an `installed` line for each of the three programs and ends with a line that starts `{"ok":true`. Then `astrolabe-ctl stack status` shows `dev` as the relay's installed version (from the script's source, not run).

## If it fails

- **`Could not resolve: "@codemirror/state"`**: the web packages are missing. Run step 1 whole, including `bun install`.
- **`refusing; finish them or pass --force`**: sessions are still live. Go back to step 2. Do not pass `--force`: it kills them.
- **`refusing; answer them in Astrolabe or pass --force`**: an approval is waiting. Answer it in Astrolabe, then run step 3 again. Do not pass `--force`: it drops the request. If none is waiting, the relay gave a status the script can't read, which is printed above that line: show it to Cameron.
- **`another install is running`**: the app or `astrolabe-ctl stack` is installing right now. Nothing was changed. Wait a few seconds and run step 3 again.
- **`required tool not found on PATH: cargo`**: run `export PATH="$HOME/.cargo/bin:$PATH"`, then step 3 again.

## Undo

Your build stays until you replace it: the app will not install over it. Check step 2 again first: both ways back restart the relay.

- **To go back to the relay the app carries** (needs the published app installed), **Cameron runs this:**

  ```sh
  astrolabe-ctl stack release-hold && astrolabe-ctl stack install-relay --force-dev --stop-idle
  ```

  From the program's source, not run, it ends with one of these:

  - `installed: installed the bundled relay`, or `unchanged`: done.
  - `deferred: relay has … live session(s) or pending approval(s)`: do step 2, answer any waiting approval, then run it again.
  - `deferred: downgrade`: your build is newer than the app's relay. It stays until an app update carries a newer one.

- **To go back to the build you had before**, **Cameron runs this** in `astrolabe/`: `just rollback --no-launchd`. The app still will not install over that one, so run the command above when you are finished.

More: [what the relay is and how it ships](../../../astrolabe/README.md).
