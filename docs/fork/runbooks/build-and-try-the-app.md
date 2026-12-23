# Build and try the app

## Use this when

You want to see a version you or Claude has been working on, before it is merged. It runs beside your everyday Astrolabe, with its own settings and its own terminals.

## Before you start

- Stand in a terminal, in the `herdr-app` checkout or worktree that holds the change.
- The first build in a checkout compiles everything: allow 20 minutes or more. Later ones are much shorter.
- Chat, starting a relay session, and approvals do not work in this window: the relay answers only the installed app. It may still list your real sessions.

## Steps: try it

1. Check the build tools:

   ```sh
   just preflight
   ```

   If it ends in `not ready`, run `just bootstrap`, then this step again.

2. Build the app and open it:

   ```sh
   just browser-dev --background --webkit
   ```

3. Try the change in the window that opens.
4. After editing the code, rebuild and reopen it:

   ```sh
   just browser-relaunch --webkit
   ```

5. When you are done, close it:

   ```sh
   just browser-stop
   ```

Claude may run these steps: none of them quits or changes the everyday app.

## Steps: use my own build every day

1. **Cameron runs this:** turn updates off in Astrolabe, under Settings → Updates.
2. Build it. `--release` matters: a debug build stops the whole app on a failed debug check.

   ```sh
   just browser-build --webkit --release
   ```

3. **Cameron runs this**, from Ghostty or Terminal. Astrolabe closes and opens again as your build:

   ```sh
   bash scripts/browser-daily on
   ```

## It worked if

Step 2 ends with these lines (from the script's source, not run), and a second Herdr window opens:

```text
home: /tmp/hbd.dev (log: /tmp/hbd.dev/app.log; drive it: /tmp/hbd.dev/herdr-app do …)
running in the background (pid 12345)
```

Step 5 prints:

```text
stopped the dev app and its core (/tmp/hbd.dev)
```

## If it fails

- **`not ready: run just bootstrap`**: a tool or the `vendor/ghostty` submodule is missing. Run `just bootstrap`.
- **`a dev app is already running on /tmp/hbd.dev`**: one is open from before. Use step 4 to replace it, or step 5 to close it.
- **The window never opens**: read `/tmp/hbd.dev/app.log`.

## Undo

**Your own everyday build:** **Cameron runs this:** `scripts/fork/app-install` puts the published build back. Then turn updates on again. Turning them on is not enough by itself: your build counts as newer than every published one.

**The dev app:** step 5 closes it. The dev app's settings and spaces stay in `/tmp/hbd.dev` for next time.

More: [how the dev app is built and isolated](../../browser-dev.md#build-and-run).
