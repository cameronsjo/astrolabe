# Install the relay

## Use this when

You changed the Astrolabe relay (the background service behind the Chat pane and approvals) and want your own build of it running.

Otherwise you do not need this page: the published app installs the relay it carries by itself.

## Before you start

- Stand in a terminal, in the `astrolabe/` folder of your `herdr-app` checkout.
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

   `"sessions":[]` means none. Otherwise finish or close each one in Astrolabe first.

3. **Cameron runs this:** build, install and restart the relay:

   ```sh
   just install --no-launchd
   ```

## It worked if

Step 3 prints an `installed` line for each of the three programs and ends with a line that starts `{"ok":true`. Then `astrolabe-ctl stack status` shows `dev` as the relay's installed version (from the script's source, not run).

## If it fails

- **`Could not resolve: "@codemirror/state"`**: the web packages are missing. Run step 1 whole, including `bun install`.
- **`refusing; finish them or pass --force`**: sessions are still live. Close them and run step 3 again. Do not pass `--force`: it kills them.
- **`required tool not found on PATH: cargo`**: run `export PATH="$HOME/.cargo/bin:$PATH"`, then step 3 again.

## Undo

Your build stays until you replace it: the app will not install over it.

- **To go back to the relay the app carries** (needs the published app installed), **Cameron runs this:**

  ```sh
  astrolabe-ctl stack release-hold && astrolabe-ctl stack install-relay --force-dev --stop-idle
  ```

  It must end with `installed: installed the bundled relay` (from the program's source, not run).

- **To go back to the build you had before**, **Cameron runs this** in `astrolabe/`: `just rollback --no-launchd`. The app still will not install over that one, so run the command above when you are finished.

More: [what the relay is and how it ships](../../../astrolabe/README.md).
