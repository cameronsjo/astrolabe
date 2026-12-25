# Astrolabe

Bespoke single-pane-of-glass cockpit for **Pi** and **Claude Code** running inside [`cameronsjo/astrolabe`](https://github.com/cameronsjo/astrolabe). This folder is the relay side: its own Cargo workspace inside the app repo, built and tested by `.github/workflows/fork-astrolabe.yml`.

## Layout
- `crates/astrolabe-protocol` — Shared wire contracts (`RelayEvent`, `ClientCommand`, `OperatorRequest`, `EgressRequest`, `StateSnapshot`, `ChannelConfig`).
- `crates/astrolabe-relay` — Persistent `launchd` daemon (`127.0.0.1`, `operator.sock` with macOS `LOCAL_PEERPID` ancestry verification, `egress.sock`, warm process pool, session leases, awake-clock approval queue, JSONL `probe()` tailer).
- `crates/astrolabe-ctl` — Fast (~2 ms) CLI invoked by `herdr-app` GPUI mods (`herdr.exec`) over `operator.sock`.
- `web/` — Local WebKit SPAs (Rich Session & Diff View, CodeMirror 6 + `textfold` Markdown Editor) — Phase 3–4.

## Development
```sh
just test
just build
```

The relay serves the web pages from `web/dist` beside the source it was built from (build it with `bun run build` in `web/`). Set `ASTROLABE_WEB_DIR` to serve them from elsewhere.

## Release and notices

`.github/workflows/fork-mac-build.yml` builds the three programs for Apple silicon from each master commit. That build has no web pages: its relay serves the web chat only when `ASTROLABE_WEB_DIR` names a built `web/dist`.

They ship inside the everyday app, Developer ID signed, in `Astrolabe.app/Contents/Helpers/`. The app copies them into `~/.local/bin` with `astrolabe-ctl stack install-relay` before it starts the relay. `astrolabe-ctl stack status` shows what is installed against what is available, and `stack upgrade`, `stack rollback` and `stack release-hold` act on it. `scripts/install.sh` remains the dev install, and it sets a hold so the app does not replace a dev build. The steps, and the way back: [Install the relay](../docs/fork/runbooks/install-the-relay.md).

`THIRD-PARTY-NOTICES` lists the licenses of every crate the workspace pulls in and ships in the app as `Contents/Resources/astrolabe-THIRD-PARTY-NOTICES`. After a dependency change, run `just notices` (needs `cargo install --locked cargo-about --version 0.9.3 --features cli`) and commit the file; CI fails while it is stale.
