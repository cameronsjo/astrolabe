# Browser panes (prototype, macOS)

A browser pane shows a real Chromium page in a block: CEF (the Chromium
Embedded Framework) in windowed mode, one native view per page over the
window. It's behind the Cargo feature `browser`, off by default; other
builds show a placeholder where a browser block is. The same pane can run
on the system's WKWebView instead, with no Chromium in the app:
[the WebKit engine](#the-webkit-engine-no-chromium).

What the prototype is for, what it asks of the core, its measured size and
signing, and its main gaps: [browser-prototype.md](browser-prototype.md).

## Build and run

```sh
just browser-build   # target/browser-dev/Herdr Dev.app: the app, CEF's framework, 5 helper apps
just browser-dev     # the same, then runs it on its own home and core (/tmp/hbd.dev)
just browser-relaunch  # rebuild, then quit the running one and run the new build in the background
just browser-stop    # quit it and stop its core
```

A build never replaces a bundle a running app uses: CEF starts helper
processes from it on demand, so deleting it can kill that app.
`browser-build` refuses while an app runs from `target/browser-dev`;
`browser-dev` and `browser-relaunch` build beside it (`Herdr Dev.next.app`)
and swap the new bundle in once the old app has quit. A `FRESH=1` run builds
its own bundle inside its scratch home. `BROWSER_DEV_APP=<absolute path>.app`
sends `scripts/browser-dev-bundle` anywhere else.

Both need `cmake` and `ninja` (`brew install cmake ninja`). CEF on macOS only
starts from such a bundle, so `cargo run` can't show a page.

`CEF_PATH` is where CEF's binary distribution is downloaded once and kept
(about 135 MB to download, about 470 MB once unpacked). It must be outside the repo; the recipes default to
`~/.cache/herdr-app/cef`. A bare `cargo build --features browser` without it
is refused: `build.rs` says why, and `.cargo/config.toml` points CEF's
download at an address that doesn't resolve, so nothing lands in `target/`.
To build by hand:

```sh
CEF_PATH=~/.cache/herdr-app/cef CEF_DOWNLOAD_URL=https://cef-builds.spotifycdn.com \
  cargo build --features browser --bin herdr-helper --bin herdr-app
```

### The WebKit engine (no Chromium)

The `browser-webkit` feature builds the same pane, bar, commands, consent,
token proxy and agent provider on the system's WKWebView instead of CEF
(`src/browser/webkit.rs`). WebKit is part of macOS, so there is nothing to
download, no `CEF_PATH`, no helper apps, and the bundle is the app alone.
Each engine feature turns on `browser-pane`, the engine-neutral rest; build
with one of them, not both.

```sh
just browser-build --webkit   # target/browser-dev-webkit/Herdr Dev.app
just browser-dev --webkit     # the same, run on its own home (FRESH=1 for a scratch one)
cargo build --features browser-webkit --bin herdr-app   # `cargo run` works too
```

Agents drive it through the same proxy: the token, the dialog, the
allowlist and revocation are unchanged. Behind the proxy, a translator
(`src/browser/translate.rs`, `src/browser/webkit.js`) answers the CDP calls
agent-browser makes from WebKit: script in an isolated content world for
the DOM and the accessibility tree, `NSEvent`s sent to the view for trusted
clicks and keys, `takeSnapshot` for screenshots. A method it doesn't map
answers "wasn't found". An agent's script is never evaluated from a
string: it goes into the script WebKit runs, so a page whose
Content-Security-Policy forbids `eval` (github.com,
`scripts/browser-csp-fixture.html`) still answers `eval`, `get title` and
`back`. A statement list runs as a script and returns its last value by
value only. WebKit hands a key the page didn't handle back to the app;
for an agent's key, the window's event monitor drops it, so it never
reaches a terminal, a keys.json action or a menu. Gaps against CEF:

- **No network events for agents.** WebKit has no per-request API, so
  `network requests`, HAR and `route` see nothing.
- **Viewport is size only.** `browser.viewport` lays the page out at the
  preset's or the given size in CSS pixels; pixel ratio, mobile and touch
  emulation are CEF-only (WebKit has no public API for them).
- **Zoom is per pane** (WebKit's `pageZoom`), not per site.
- **DevTools are Safari's.** `browser.devtools` makes the page inspectable
  and a toast says where: Safari's Develop menu, with "Show features for web
  developers" on. Nothing opens in Herdr, and no port opens.
- **The accessibility tree is built in script**: common HTML roles and a
  subset of the ARIA name rules. Frames aren't expanded and closed shadow
  roots aren't seen; real sites may get thinner snapshots than on CEF.
- **JavaScript dialogs, downloads, file pickers, media permissions, and
  fullscreen are person-profile only.** On the person profile, `alert`,
  `confirm` and `prompt` show origin-attributed macOS sheets (with dialog-spam
  suppression on repeat dialogs), `<input type="file">` opens `NSOpenPanel`,
  downloads save with sanitized, non-clobbering filenames into
  `<passwd_home>/Downloads` with toast feedback, camera/microphone requests
  prompt with Deny as default, and HTML element fullscreen is enabled. On the
  agent profile, every one of those fails closed immediately with zero UI.
- **Profiles.** The agent profile is in memory: its cookies and storage
  last until the app quits. The person's profile is WebKit's default store
  for the app's bundle id, so every Herdr home of that bundle shares it
  (CEF keeps one per home). WebKit's window-occlusion detection is off for
  agent-profile pages (`keep_visible_when_covered`): a covered window doesn't
  make the page report `document.hidden`, so a site doesn't freeze its
  controls while an agent drives it. A page whose block isn't shown is
  still hidden.
- **Popups from a cross-origin frame** open only from a clicked link:
  WebKit reports no gesture flag.
- **Console relay.** Console calls and uncaught errors reach agents through
  a small script in the page's own world, which a page can see and post to.

### As your everyday Herdr

`bash scripts/browser-daily on` copies the built bundle to
`~/Applications/Herdr Browser.app`, quits Herdr (your terminals keep
running in the core, as across an update), opens the copy on your real home
and core, and runs `browser.agent_browser_setup`. `off` quits it and opens
`/Applications/Herdr.app`; `status` says which runs. `on --cef` takes the
CEF bundle. This is the one path here that runs a prototype on your real
home: never run it and stock Herdr at once, and while it's off, stock
Herdr shows browser panes as a mod that didn't load. `DRY_RUN=1` prints
the steps. Moving to Herdr's own browser later: [browser-transition.md](browser-transition.md).

### Keeping it current (`scripts/fork/daily-update`)

`bash scripts/fork/daily-update install` adds a launchd agent that runs a
copy of the script (`~/.local/share/herdr-fork/daily-update`) every 15
minutes (`HERDR_DAILY_INTERVAL=<seconds>` at install sets another interval,
60 to 9999999; `status` prints the one in effect); it installs each new `fork/master` that passed CI (setup and trust:
[fork/weekly-sync.md](fork/weekly-sync.md)). `daily-update status` shows what
is built and installed, and the agent script's sha256 with where it came
from (`fork/master <sha>` or `install from <checkout> at <sha>`).

When Herdr Browser is running, a check installs the new build into it once
the Mac has had no keyboard or mouse input for 5 minutes
(`HERDR_DAILY_IDLE=<seconds>` sets another wait; an idle time it cannot read
never counts). It quits the app, installs, and opens it again; terminals and
agents keep running in `herdr-core`. An app that does not quit within 30
seconds is left alone until the next check. It restarts the app at most once
per build, so a build it holds back doesn't restart it again. To go back to waiting for you to
quit it, `touch ~/.local/share/herdr-fork/no-auto-apply`; `status` says which
is in effect. Download-only mode (below) does the same, except
that it asks a build's app to quit only once: when the app stays open, it
notifies you and installs after you quit it.

The agent updates its own copy only from a commit that passed the CI check,
right after checking it out and before any download or build. So when the
check itself is broken, the agent cannot fix itself: every run logs `check
failed` (`~/Library/Logs/herdr-fork-daily.log`) and the copy stays put.
Recover by hand from `fork/master`, in a throwaway worktree so no checkout
moves:

```sh
git fetch fork && git worktree add --detach /tmp/herdr-recover fork/master
bash /tmp/herdr-recover/scripts/fork/daily-update install   # replaces the agent's copy, reloads the agent
git worktree remove /tmp/herdr-recover
bash ~/.local/share/herdr-fork/daily-update check
bash ~/.local/share/herdr-fork/daily-update status
```

Test a change to the script with `bun test scripts/fork/daily-update.test.ts
scripts/fork/daily-update-download-only.test.ts`; on macOS (and in
`fork-mods.yml`'s `macos-latest` leg) they run under `/bin/bash` 3.2, as
launchd does.

### Another Mac (download-only)

A Mac with no checkout runs the same agent in download-only mode. It never
builds and never re-signs. Of the `browser-<sha>` releases whose commit is an
ancestor of `master`, it takes the one closest to `master`'s head, not the last
published, so a re-run of an old commit can neither roll it back nor stall it.
It installs that release only when the tag points at `<sha>`, `<sha>` is ahead
of what is installed (a first install has its own bound), its CI passed,
`gh attestation verify` passes with every pin, and the app is the fork's
notarized Developer ID build. A first install takes a release at most 5
commits behind `master`; a release further back is taken only when it is at
most 5 merges (first-parent commits) behind, so a release that reached
`master` through a merge's second parent is refused only once it is more than
5 commits behind. On a network that blocks Apple's CloudKit, `stapler validate`
cannot check the ticket (exit 68 with the CloudKit error); the build is then
installed on `spctl`'s notarization result, with a log line saying so (the
Signing paragraph under § Agents drive a page has the trade-off).
Anything else is refused, logged, and notified once; a GitHub API that does
not answer is logged and tried again at the next check. Like the main Mac,
it installs into a running Herdr Browser once the Mac has been idle for 5
minutes: it quits the app only after the download verified, and only if nobody
came back meanwhile, then installs and opens it again. `apply` (below) does it
right away.

It does not update its own script on its own. A newer `daily-update` from a
release is verified, staged and announced; `bash
~/.local/share/herdr-fork/daily-update adopt <sha>` verifies the staged bytes
again and puts them in place.

`gh` reads a token from the Keychain item `herdr-fork-gh-token`, or an exported
`GH_TOKEN` when someone runs the script by hand; never `gh`'s own login. Make a
fine-grained token for `cameronsjo/herdr-app` only with Contents: read,
Metadata: read and Attestations: read (`GET /repos/{owner}/{repo}/attestations/{digest}`
needs the last one), and an expiry date. Renew it before then. A token
problem shows up in `~/Library/Logs/herdr-fork-daily.log` in one of two ways:

- When GitHub refuses the token on the release or compare calls (HTTP 401,
  or a 403 that is not a rate limit: expired, revoked, or not for this repo),
  every check exits 2 and logs `setup error: GitHub refused the token (<gh's
  own error>)`, and you get one notification until a check gets an answer
  again.
- A token that works for those calls but lacks Attestations: read gets a 403
  from `gh attestation verify` itself. That reads as a verification refusal,
  not a setup error: the log says `refused: herdr-browser-webkit.zip did not
  verify …` after a `gh attestation verify …` line carrying gh's own text,
  with one notification per release, and the check exits 0. When every
  release "did not verify", check Attestations: read first.

Set up, once: get `scripts/fork/bootstrap-download-only` at a commit you have
read, read it, and run it with `bash`. It is this Mac's trust root, so take it
from a commit, not a branch:

```sh
sha=<a master commit you have read>
d=$(mktemp -d)
curl -fsSLo "$d/bootstrap-download-only" \
  "https://raw.githubusercontent.com/cameronsjo/herdr-app/$sha/scripts/fork/bootstrap-download-only"
less "$d/bootstrap-download-only"
bash "$d/bootstrap-download-only"
```

It asks for the token (into the Keychain; `--new-token` replaces it), picks
the release by the agent's rule (and, like a first install, refuses one more
than 5 merges behind `master`), downloads its `daily-update`, verifies it with
`gh attestation verify` pinned to this repo,
`fork-mac-build.yml@refs/heads/master`, GitHub's OIDC issuer,
`refs/heads/master`, that commit as source and signer digest, SLSA provenance
v1 and a GitHub-hosted runner for `publish`, checks that the attestation names
that file and its sha256, renames those same bytes into
`~/.local/share/herdr-fork/daily-update`, and runs `install --download-only
<sha>` (which verifies its copy again), `check` and `status`. It runs as its own
process and exports nothing, so the token never lands in your shell.

Behind an intercepting proxy, seen on one network on 2026-11-30:
`release-assets.githubusercontent.com` answered 403 through the proxy, while
`tuf-repo-cdn.sigstore.dev` (which `gh attestation verify` needs) was
reachable only through it. Clearing the proxy breaks the attestation check, so
exempt only the asset host, in both spellings: `gh` reads `NO_PROXY` first
and ignores `no_proxy` when `NO_PROXY` is set.

```sh
NO_PROXY="${NO_PROXY:+$NO_PROXY,}release-assets.githubusercontent.com" \
no_proxy="${no_proxy:+$no_proxy,}release-assets.githubusercontent.com" \
  bash ~/.local/share/herdr-fork/daily-update check
```

The same prefix works for `bootstrap-download-only` and for `install`. launchd
starts the agent with none of your shell's environment, so `install` (with or
without `--download-only`) copies `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY` and
their lowercase forms, each only when set and non-empty, from the shell that
runs it into the plist's `EnvironmentVariables`, and nothing else from that
environment. Without them the agent refuses every release as "did not verify"
on such a network (herdr-app#87). Because the plist can then hold a proxy's
user and password, `install` makes it readable by you only. `install` names
the variables it copied, and `daily-update status` shows the ones the agent
carries, with any `user:password@` shown as `***@`. The agent keeps the values
from the last install: after changing your proxy settings, re-run `install`
from a shell that has the new ones (with the `no_proxy` prefix above), or the
agent goes on using the old ones.

```sh
NO_PROXY="${NO_PROXY:+$NO_PROXY,}release-assets.githubusercontent.com" \
no_proxy="${no_proxy:+$no_proxy,}release-assets.githubusercontent.com" \
  bash ~/.local/share/herdr-fork/daily-update install --download-only
```

To install a waiting release without waiting for Herdr Browser to be quit,
run `bash ~/.local/share/herdr-fork/daily-update apply`. It first makes the
same release choice and checks (tag, downgrade floor, CI) as `check`, without
downloading; when nothing would install, it says so and leaves Herdr Browser
alone. Otherwise it asks Herdr Browser to quit (terminals keep running in
`herdr-core`; the request does not wait for a reply), waits up to 30 seconds
for it to go (`HERDR_DAILY_QUIT_WAIT=<seconds>` sets another wait), downloads
and installs the release it chose (no second round of checks, so an agent
terminal that starts the app again has only the install to fall into),
updates the relay, and opens Herdr Browser again whether or not the install
worked. If Herdr Browser was started again during the install, it may be the
old build, so `apply` quits it once more before opening it. When it does not
quit in time (a dialog is open, say), `apply` installs nothing and exits 1;
it also exits 1 when it quit the app and installed nothing.

`daily-update verify <file> <sha>` checks any file against the same pins.
Remove the agent with `daily-update uninstall`; the Keychain item stays until
`security delete-generic-password -s herdr-fork-gh-token`.

#### The app's own update check behind a proxy

The app checks `releases.herdr.dev` with `/usr/bin/curl`, which ignores the
system proxy. When no proxy variable is set (`https_proxy`, `HTTPS_PROXY`,
`all_proxy`, `ALL_PROXY`), it now asks the system which proxy that URL takes:
the PAC file in System Settings > Network > Proxies (evaluated by CFNetwork,
as Safari does), else the Secure Web Proxy (HTTPS) for an `https://` URL or
the Web Proxy (HTTP) for an `http://` one, and the bypass list. `localhost`,
127.0.0.0/8 and `::1` always go direct. With
a proxy it calls curl with `-x http://<proxy> --proxy-negotiate -U :`, so a
proxy that wants Kerberos takes the login's ticket; otherwise the request
goes direct as before. Proxy auto-discovery (WPAD) is not followed. A PAC
file that will not load, evaluate, or answer within 10 seconds is logged, and
the request uses the static HTTPS proxy when one is set, else goes direct.

#### herdr-core from a fork release

Each `browser-<sha>` release also carries upstream's `herdr-core` for macOS
(`herdr-core-macos-aarch64.tar.gz`, `herdr-core-macos-x86_64.tar.gz`, each with
a `.sha256`), the version `releases.herdr.dev/core/latest.json` named when it
was published, checked against that manifest's sha256 (the release notes name
the version). It is there for a network that resets downloads from
`releases.herdr.dev` but lets GitHub release assets through. The fork does
not attest it, since it did not build it, and the `.sha256` beside it only
shows the file arrived whole; what shows it is upstream's is upstream's own
Developer ID signature on `herdr-core` (team `2W9652Q7QR`, identifier
`dev.herdr.core`), which the recipe checks with the same form of requirement
`fork-mac-build.yml` uses for the fork's own build. When `releases.herdr.dev`
failed during a publish, that release has no core files; take an older
`browser-<sha>` release. Install it with `hc update --from` (terminals keep
running); each step runs only when the one before it succeeded:

```sh
tag=$(gh release list --repo=cameronsjo/herdr-app --exclude-drafts --limit 30 --json tagName \
  --jq '[.[] | select(.tagName | startswith("browser-"))][0].tagName') &&
d=$(mktemp -d) &&
gh release download "$tag" --repo=cameronsjo/herdr-app -p 'herdr-core-macos-aarch64.tar.gz*' -D "$d" &&
(cd "$d" && shasum -a 256 -c herdr-core-macos-aarch64.tar.gz.sha256) &&
tar -xzf "$d/herdr-core-macos-aarch64.tar.gz" -C "$d" &&
codesign --verify --strict -R '=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = "2W9652Q7QR" and identifier "dev.herdr.core"' "$d/herdr-core" &&
hc update --from "$d/herdr-core"
```

On an Intel Mac use `macos-x86_64`. `hc update --from` refuses an older
version than the running one unless given `--force`.

## Try it

`just browser-dev` runs the app on its own home, `/tmp/hbd.dev`, kept
between runs: spaces, pages and the browser profile survive a rebuild
(`FRESH=1 just browser-dev` uses a new scratch home instead). A new home
skips the welcome and opens a space with a terminal and the test page. While
the app runs, `scripts/` is served on `http://127.0.0.1:8765` (pages open
over http, https or `about:blank` only, no `file:`). `/tmp/hbd.dev/herdr-app`
talks to that window only; run the commands below through it, not your
installed `herdr-app`:

```sh
herdr-app do browser.open --url http://127.0.0.1:8765/browser-test-page.html
herdr-app do browser.open --url example.com --place tab
herdr-app ls
herdr-app do browser.navigate --browser b1 --url https://example.com/
herdr-app do browser.devtools --browser b1
herdr-app do browser.zoom --browser b1 --step in
herdr-app do browser.viewport --browser b1 --preset phone
herdr-app do browser.open_external --browser b1
herdr-app do browser.close --browser b2
```

An agent's batch run (hundreds of pages) can pass `--quiet true` to
`browser.markdown`, `browser.devtools` and `browser.navigate` so the actions
it started don't each post a toast: it skips only the success toast (the
markdown word count, WebKit's Web Inspector note), and the reply still says
what happened. Errors, permission dialogs and the agent-access prompt always
show. `browser.navigate` shows no toast; it takes `quiet` so a loop can pass
the same flags to every browser command.

```sh
herdr-app do browser.navigate --browser b1 --url https://example.com/ --quiet true
herdr-app do browser.markdown --browser b1 --to file --quiet true
```

`scripts/browser-test-page.html` has what to try by hand: typing with dead
keys and an IME, a `<select>`, a long list to scroll, a right-click menu and
a new-window link.

`bash scripts/browser-live-checks`, run in a terminal inside the dev app,
walks the agent checks that need a person at the window: the consent
dialog's keys, an agent's drag, right-click and typing (the keyboard must
stay where you left it), Stop agent, and that an iframe can't post lines
into the agent's console. It writes your answers to a results file.

### Scratch homes: starting, stopping, confirming they are gone

`scripts/browser-dev-run` clears `HC_SOCKET`, `HC_TERMINAL_ID`,
`HC_TERMINAL_SOCKET`, `HC_SCOPE` and `HC_SESSION` before it builds, starts or
stops anything. A terminal inside Herdr carries the real core's, and `hc`
picks the core it stops from them, so a scratch run's exit step (`hc server
stop`) could otherwise stop the core every pane runs in. After the clearing,
the stop names only the scratch session (`hbd-` plus the root's suffix) and the
scratch state folder. `scripts/sandbox` and `scripts/default-layout-upgrade.ts`
clear the first four too. A `socket` key in `herdr-core/config.toml` (under
`$XDG_CONFIG_HOME`, or `~/.config` when that is unset) can also point `hc` at a
core; the script leaves `XDG_CONFIG_HOME` alone (the app's settings live under
it), so keep that key out of the file while you run a scratch home. Both
paths must be absolute.

A `FRESH=1` root is made under `HBD_TMPDIR` (default `/tmp`), not `TMPDIR`:
`hc`'s socket path inside a root is the root plus 60 bytes
(`/state/herdr-core/hbd-XXXXXX/hbd-XXXXXX.holder.<8 hex>.sock`) and the limit
is 103 bytes, so a root over 43 bytes (a parent folder over 32 bytes) may keep
`hc` from starting. macOS's `TMPDIR` is already 49 bytes. The script warns and
carries on when the root is too long. `/var/tmp` fits; a worktree path does
not.

Terminals' holders outlive `server stop`, so kill a scratch root's terminals
first, before any stop below, from the scratch environment (assuming
`hc kill` picks its core the way `hc server stop` does; `<suffix>` is the
root's `hbd.<suffix>`). Never type a bare `hc kill` or `hc server stop`:
`hc` picks its core from your terminal's variables.

```sh
env -u HC_SOCKET -u HC_TERMINAL_ID -u HC_TERMINAL_SOCKET -u HC_SCOPE \
  HC_SESSION=hbd-<suffix> XDG_STATE_HOME=<root>/state hc kill <terminal>
```

Stop a scratch root with `<root>/herdr-app do app.quit` (the exit step of a
`FRESH=1` run then stops the core and appends the stop's output to
`<root>/app.log`; confirm with the steps below, since no live scratch core has
been run against this yet), or from any terminal with
`HBD_ROOT=<root> bash scripts/browser-dev-run --stop`. `--stop` alone stops
only the kept `/tmp/hbd.dev` home, and it exits 1 when `hc server stop`
fails. With `HBD_ROOT` it runs `<root>/herdr-app`, so it exits 2 and runs
nothing when that file is missing or is not the wrapper a `FRESH=1` run wrote
(byte for byte, with the app it names still in the root). The wrapper may
spell the root differently (`/var/tmp//hbd.X` from `HBD_TMPDIR=/var/tmp/`,
`/tmp` for `/private/tmp`); any path to the same folder is accepted. A refused
root's core is still running: quit its app from its window, then stop the core
from the scratch environment, the command the refusal prints, and confirm it
is gone with the steps below:

```sh
env -u HC_SOCKET -u HC_TERMINAL_ID -u HC_TERMINAL_SOCKET -u HC_SCOPE \
  HC_SESSION=hbd-<suffix> XDG_STATE_HOME=<root>/state hc server stop
```

Confirm the core is gone with its socket and the process list, never with
`hc server status`, which restarts a stopped core:

```sh
cat <root>/state/herdr-core/hbd-<suffix>/core.lock   # must exist; names the core's socket
lsof -t "$(cat <root>/state/herdr-core/hbd-<suffix>/core.lock)"   # every pid holding the socket (the core, and any client connected to it); nothing once stopped
pgrep -f -- "<root>/"   # the app, and a core's terminal holder; ignore your own shell
```

A stopped core removes its socket and keeps `core.lock`, so a missing
`core.lock` means a wrong root, not a stopped core. WebKit's helper processes
and the test-page server on port 8765 carry no root in their command line:
`lsof -iTCP:8765 -sTCP:LISTEN` shows the server. The socket's `lsof` lists
every process that holds the socket open, not just the core, so a client
connected to it can show there too; tell the core from the rest with
`ps -p <pid> -o command=`; an empty answer means the core stopped.

## How it behaves

- A browser block is `{ "mod": "browser-prototype", "props": { "browser": "b1", "url": "..." } }`,
  as a pane in a tab (saved with the tab, so it reopens at its last page
  after a restart) or as a block in a layout. It is saved as a mod block so
  a herdr-app without this prototype, sharing the same core, shows that one
  pane as a mod that didn't load instead of failing to read the whole
  layout. In this build it is an ordinary mod: the shipped
  `browser-prototype` mod draws the placeholder and says where the page goes
  with `nativeView` (`src/browser/element.rs`); Herdr draws the agent header
  above it and shows the page in a `gpui::NativeView` each frame. The name isn't `browser`, which Herdr's own browser mod will
  likely use: neither reads the other's blocks. In a floating block it
  never opens: browsers open only from blocks in the tree.
- Each frame the page shows where the block's `nativeView` says (GPUI places
  and clips it); a block that isn't painted (another tab, a zoomed pane, a
  hidden column) hides its page.
- GPUI composites the page beneath its own drawing, so everything Herdr draws
  after it draws over the live page: a dialog and its dimmed backdrop, a
  popup (the palette, a menu), a toast, a mod window, the update pill, a
  floating block, the pane grip and the drop preview, and a mod's own popups
  and tooltips. A dialog or popup still takes the keyboard while it's open;
  a toast or float drawn over part of a page leaves the page the keyboard.
  For a frame or two after a block moves, the page can lag behind it; the
  gap shows the theme's `surface`.
- Clicking a page gives it the keyboard and makes its pane the focused one.
  A layout block's page keeps the keyboard until a click elsewhere in Herdr
  or a focus change. A dialog or popup (the palette, a menu, a rename
  prompt) takes the keyboard while it's open. So does a control you click
  (the Changes panel's commit box, a floating terminal), until it loses
  focus, the focused pane changes, or you click a page. A page that asks for
  focus on its own (CEF does when it creates one, and on loads) is refused
  unless it's the page that should have the keyboard. Closing the page that
  has the keyboard gives it back to Herdr.
  While a page has the keyboard, `ctrl-alt-shift-escape` and the keys bound in
  keys.json's `browser` section, then the shown layout's, then `global`, still
  go to Herdr, from the last keys.json that loaded. `browser` applies only
  there: the macOS defaults bind `cmd-=` and `cmd-+` to `browser.zoom:in`,
  `cmd--` to `browser.zoom:out` and `cmd-0` to `browser.zoom:reset`, so they
  zoom the page instead of Herdr (outside a page they still zoom Herdr;
  `cmd-1`…`cmd-9` still switch tabs). A key bound to `terminal` there goes to
  the page instead of Herdr. A keys.json written before this build has no
  `browser` section: add it. `send:` keys stay with the page; `app.hide` and
  friends hide the app as usual. A key the page leaves (doesn't use) goes on
  to Herdr's own key bindings, as GPUI dispatches it from the page's block.
- **Zoom.** `browser.zoom {step: "in" | "out" | "reset"}` walks Chromium's
  own steps (25, 33, 50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250,
  300, 400, 500 %); `{level: 125}` (or the shorthand `browser.zoom:125`)
  sets a percent from 25 to 500. Chromium keeps one zoom per host name in
  each profile, as Chrome does: every port on that host shares it
  (`127.0.0.1:8765` and `127.0.0.1:8799` zoom together, `localhost` is
  another host), every open page there follows, a page that moves to another
  host takes that host's zoom, and the profile saves it, so it outlasts a
  restart. The person's and the agent profile keep separate zooms.
  `browsers()` and `herdr-app ls` show it as `zoom` (percent).
- **Responsive size.** `browser.viewport {preset: "phone"}` lays the page out
  at 390x844 (pixel ratio 3), `"tablet"` at 820x1180 (ratio 2), both as
  mobile pages with touch (`navigator.maxTouchPoints` 5, `pointer: coarse`);
  `{width, height, mobile?}` sets any size (1 to 10000); `"fit"` goes back to
  the pane's own size. It is Chromium's device emulation
  (`Emulation.setDeviceMetricsOverride`, `setTouchEmulationEnabled`, sent over
  the page's own DevTools session), not a user agent change. What the person
  sees: Chromium lays the page out at the emulated size at the pane's top
  left; a size bigger than the pane is shrunk (`scale`) until all of it fits,
  and it is fitted again whenever the pane changes size. This is read from
  Chromium's emulation and the log (`b1 viewport 390x844 mobile scale 0.83`);
  how it looks in the pane has not been checked by a person. An agent uses the
  same DevTools session, so its own `agent-browser set viewport` or `set device`
  replaces the person's size and the other way round: the last one set wins,
  and `viewport` in `browsers()` shows only what `browser.viewport` set. Two
  exceptions. The person's touch emulation (from phone or tablet) stays on
  under an agent's size until the person picks fit. And when the pane
  changes size while the person's viewport is shrunk to fit, Herdr sends the
  person's viewport again, over any agent override, without telling the
  agent. When an agent's connection ends the page reopens without any
  override. A page
  without a `<meta name="viewport">` lays out 980 px wide as a mobile page,
  as it would on a phone.
- **The whole address.** The bar's field shows the host, and to its right
  Herdr paints the page's whole address (without any `user:password@`; the
  host bright, the rest dim, cut with `…` when it doesn't fit). The bar mod
  only places the slot (`nativeView("address", id)`); the window paints the
  text after the mod, so no mod API, `herdr-app ls`, `status` or log line
  hands the address out. `herdr-app shot` paints the host only, by design:
  agents attach shots to transcripts, and a path token there is the leak
  this rule closes. A shot for which some address on screen did not repaint
  writes no file. Accessibility clients get the host only: the slot
  carries a label node built by `a11y_host_label`, never the path.
- **Copy the address.** `browser.copy_url` (`cmd-shift-c` while a page has
  the keyboard, or the palette) puts the focused page's whole url on the
  clipboard, from Herdr's own record. It takes no browser argument; the
  control socket is refused, and so is a mod's `run`, except the shipped
  palette's: its files in the app home are compared with the binary's copy
  at every open, so an edited palette loses the copy. This is a guard
  against accidents by cooperative mods. Still open: a mod that
  replaces a builtin the palette calls and then opens the palette can run the
  copy in the palette's frame (all mods share one script context; see
  `browser-prototype.md`, the copy's R3). To change the palette, edit
  `defaults/frame/palette/` and rebuild: Herdr rewrites the frame folder
  from the binary at every start. A copy edited in the app home loads and
  runs, but its `run("browser.copy_url")` throws "granted only to the
  palette as shipped, and this copy is not it", and the log says which
  file differs. The copy is the url as
  the page has it, `user:password@` included, though the header never shows
  that part. To give `cmd-shift-c` back to the page, bind it to `terminal`
  in keys.json's `browser` section. After a copy the url is on the system
  clipboard like any other: every mod and process can read it, a clipboard
  manager may keep it, and Universal Clipboard can carry it to your other
  Apple devices.
- Herdr never gives out a browser id (`b1`, `b2`, ...) twice while the app
  runs. A layout block can still open a page under any id, a closed
  browser's included.
- A popup or a `target="_blank"` link opens in the same pane.
- No remote-debugging port is opened. `browser.devtools` opens CEF's own
  DevTools window.
- The profile (cookies, cache) is `<app home>/browser/profile`; delete it
  while the app is closed to start fresh. Don't sign into real accounts in
  it: it uses a mock keychain. The app home, `browser/` and both profiles
  are created `0700`; the control socket is `0600` and drops a peer running
  as another user.
- One URL gate covers `browser.open`, `browser.navigate`, a restored
  block's url, popups and an agent's `Page.navigate`: `http`, `https` and
  `about:blank` only. A popup from a frame of another origin needs a click.
  Logs keep a url's scheme and host only; the pane header's painted address (above) is
  the one place the whole url shows.

## Agents drive a page (agent access)

An agent in a Herdr terminal can drive a browser pane with
[`agent-browser`](https://github.com/vercel-labs/agent-browser), once the
person allows it for that pane:

1. `herdr-app do browser.open --profile agent --url http://127.0.0.1:8765/browser-fixture.html`.
   `profile: "agent"` is a separate Chromium profile
   (`<app home>/browser/agent-profile`); only such a browser can be driven.
   Its header says "Test profile: don't sign into real accounts." Downloads
   are refused in it.
2. Click **Allow agent…** in that header. It turns nothing on. It opens a
   macOS dialog, "Let agents drive this browser?", naming the browser, its
   profile and its site (scheme and host only). The header shows the same
   browser id ("Agent access off · b1"), so you can match the dialog to the
   pane. An agent-profile browser's id must have the shape of the ids
   Herdr gives out: `b` and 1 to 9 digits, no leading zero
   (`registry::herdr_id`). A layout block on the agent profile with any
   other id never opens, so an agent can't put words of its own into the
   dialog through a layout. The check is the shape only: an agent that
   writes a layout block can still open an agent-profile browser under
   any such id, including one Herdr never gave out or a closed browser's
   id. The site is the page's host, which the page's owner chose.
   Access turns on only when
   you click **Allow** in that dialog; the log says
   `agent access on browser=b1 by=native confirm`. **Cancel** is the
   default button, so Return and Esc cancel; **Allow** has no key, and it
   stays disabled for half a second after the dialog shows, so a double
   click whose first click opened the dialog can't land on it. The dialog
   doesn't open while Herdr isn't the active app or while another such
   dialog is open, and an answer counts only if Herdr is still the active
   app and Herdr's record of the browser still has it open at the site the
   dialog named. That record is checked as the dialog closes, before Herdr
   handles any page event from while it was open, so a page that
   went to another site while the dialog was open isn't caught: access
   turns on for that browser at its new site. The
   dialog is app-modal and AppKit draws it in its own window, above every
   view in Herdr's window (GPUI's drawing and the pages): no layout, mod,
   theme, page or Herdr command can draw over it, move it or answer it.
   The header and the strip below are status markers Herdr draws, not the
   control: a mod or a page can still cover or recolor them, which can
   mislead you about the state but can't turn access on.
   Nothing else turns agent access on:
   `herdr-app do browser.agent_access --on true` and a mod's `run()` are
   refused, because an agent can reach both. Turning it off works from
   anywhere (the header's **Stop agent**, or
   `herdr-app do browser.agent_access --browser b1 --on false`). Access is
   never saved; closing the browser or quitting turns it off. While any
   browser has access on, a strip along the bottom of the window names it,
   with its own **Stop agent**. Herdr draws the header and the strip from the
   open browser, not the layout, so hiding or editing a block, or switching
   tab or space, doesn't hide them.
3. In a terminal Herdr started (any agent pane), `agent-browser snapshot -i`,
   `agent-browser click @e5`, `agent-browser fill @e2 "Ada"`. The header
   names the terminal that last attached, as it claimed itself.

Terminals that started before this Herdr (from another Herdr build, before
you switched to this one) have none of these variables, and a running
program's environment can't be changed from outside. Run
`herdr-app do browser.agent_browser_setup` once: it adds Herdr's provider to
`~/.agent-browser/config.json`, keeping the file's other plugins and
settings, and sets no default provider, so agent-browser outside Herdr is
unchanged. An agent in such a terminal then names the provider and a
session of its terminal's own:
`agent-browser -p herdr --session herdr-$HC_TERMINAL_ID snapshot -i`. Any
other session name is refused there, because agent-browser runs the
provider in the environment of whichever terminal started that session's
daemon. Such a terminal doesn't get `AGENT_BROWSER_IDLE_TIMEOUT_MS`, so its
daemon idles for agent-browser's own default (60 minutes) before exiting.
Terminal ids are per core, so the provider also reads the caller's core id
(`hc` from the caller's environment), and the window attaches only a
terminal of its own core.

Which app the provider asks: the one that holds the caller's terminal now.
Each app with browser panes labels its local terminals
`herdr-app-fork.socket=<its control socket>`, once per terminal per run,
so the app started last holds the terminals it shows. The provider reads
that label from the core (`terminal.get`) and tries it first, but only if
the socket and its folder are this user's and nobody else may write to the
folder. Then it tries the socket pinned in the terminal's
`AGENT_BROWSER_PLUGINS` when it started, then the default app home's. It
skips a socket whose listener runs as another user (`getpeereid`, which a
swapped symlink can't fake). An app that doesn't hold the terminal (it
doesn't know it, has it parked, or is on another core) passes it on; the
first app that holds it answers, and its refusal (agent access off, no
browser, two browsers) is the answer. So a terminal started by one build
keeps working after you switch to another build on another app home
(cameronsjo/herdr-app#6).

An app takes its terminals back when the app that labeled them quit: the
labeled socket file is gone, or it is this user's private socket and
refuses connections. On macOS a live app whose listen backlog is full
refuses too, so its terminals move to the other app until the live app's
next listing labels them again. That costs availability only, not access
(`socket_gone` in `src/browser/agent.rs`; cameronsjo/herdr-app#59).

How it works: Herdr gives its local terminals `AGENT_BROWSER_PROVIDER=herdr`,
`AGENT_BROWSER_PLUGINS` (Herdr's own provider, `herdr-app
__agent-browser-provider`, first) and an `AGENT_BROWSER_SESSION` of their
own. The provider asks the window over the control socket for the caller's
browser (`HERDR_BROWSER=<id>` picks one in the caller's space; else the
browser in its tab, else the one in its space the person focused last) and
gets `ws://127.0.0.1:<port>/<token>`: a 256-bit token for that one page.
Herdr's proxy passes CDP messages from that socket to the page's in-process
DevTools session through an allowlist (`src/browser/agent.rs`): no
`Target.attachToBrowserTarget`, no CDP cookie methods, no file inputs, no
downloads; `Cookie`, `Set-Cookie`, `Authorization` and
`Proxy-Authorization` headers are stripped from network events. Script in
the page is allowed, so it still reads the page's non-HttpOnly cookies
(`document.cookie`), and `Page.navigate` takes the pane to any http or
https site. Page-scoped emulation is allowed (`Emulation.setDeviceMetricsOverride`,
`setUserAgentOverride`, touch, media, locale, timezone): agent-browser 0.39.1–0.45.1's
`set viewport 390 844` and `set device "iPhone 16 Pro"` work. Both also ask
for `Browser.getWindowForTarget` (the native window's bounds), which stays
refused; agent-browser carries on without it. `DOM.getContentQuads` and
`DOM.getNodeForLocation` are translated for WebKit. (0.39.1 has no "iPhone 15 Pro"
device; it says so itself.) The proxy refuses any upgrade with an `Origin` header or a
`Host` other than `127.0.0.1:<port>` or `localhost:<port>`, and answers
anything but an upgrade with a bare 404. Turning access off, a
new attach for the same page, closing the browser and quitting end the
token and the connection: Herdr shuts the socket itself, so an agent that
stopped reading can't hold it open. A connection's own end (the agent
closed it, a write it didn't take in 5 s, or more than 1024 messages or
32 MiB waiting for it) ends its token too; agent-browser asks the provider
for a new one. Whenever a connection ends, the page reopens at its url so
nothing the agent set (headers, overrides) stays. The reopen keeps the
profile's storage (cookies, local storage).
Every on, off and attach is a line in the app's log (closing or quitting
logs the off even if no agent attached), never the token or port. The log
is the app's stderr: `just browser-dev` keeps it in `/tmp/hbd.dev/app.log`, a
file any process running as you can edit, and an app opened from Finder
keeps none.

agent-browser's own stream server: while an agent-browser session is
attached to a pane, its daemon also runs a websocket server on
`127.0.0.1` with no token. This was checked against agent-browser 0.39.1
(source and a live run); later versions may differ. 0.39.1 starts it for
every session, with no setting to keep it from starting, and writes its port to
`~/.agent-browser/<session>.stream` (`agent-browser stream disable`, run
in that session, shuts it down until the daemon exits; the next daemon
starts it again). It accepts connections with no
`Origin` header, from `file://` pages, and from any `localhost`,
`127.0.0.1` or `::1` origin, and it relays mouse, keyboard and touch input
and screencast frames through the daemon's connection to Herdr. So while a
session is attached, any process on this machine, under any user, and
any page served from `localhost` or opened from a file, in any browser,
can watch the pane and click and type in it. Herdr can't change that code.
Herdr's terminals set `AGENT_BROWSER_IDLE_TIMEOUT_MS=300000`, so a daemon
whose agent stopped sending commands exits after 5 minutes (agent-browser's
default is 60), which ends its connection and its token; input sent
through the stream server also counts as activity and keeps the daemon
alive. Turning access off ends the connection at once.

agent-browser hides a provider's error text (`Plugin 'herdr' returned
success=false`); `agent-browser plugin run herdr herdr.check` says why
(for example `agent access is off for b1: ask the person to turn on agent
access for b1`), and warns if a newer `agent-browser` version than the
tested `0.45.1` is installed. Terminals started before this build, or by `hc run`, don't
have the environment; `AGENT_BROWSER_PROVIDER=` opts a terminal out.
agent-browser's daemon reads the provider's environment once, when its
session starts, so to pick another browser run
`export HERDR_BROWSER=<id> AGENT_BROWSER_SESSION=$AGENT_BROWSER_SESSION-<id>`
before the next agent-browser command.

What this does and doesn't protect (state this wherever the prototype is
shown):

> Agent access is a consent switch for a cooperating agent, not a security
> boundary against software running as you. Only a person answering
> **Allow** in a native macOS dialog turns it on. A process running as you
> could still answer that dialog if it has macOS Accessibility permission
> (or runs under an app that has it), and any app can open its own window
> over the dialog without any permission, to relabel its buttons. While
> access is on, any process running as your user can get the page's CDP
> token through Herdr's control socket and act as you on any http or https
> site it points that pane at: run script in the page (which reads its
> non-HttpOnly cookies), click, type, and read what the page shows. Any
> process running as you can also read this profile's cookies from disk,
> because the prototype encrypts them with Chromium's public test key
> (`--use-mock-keychain`). It can also hide or recolor the in-window access
> marker (the pane header and the bottom strip) with a mod, a theme or a
> layout; those are information, not the control. Herdr's own agent
> connection needs a 256-bit token and accepts only loopback connections
> without an `Origin` header. But while an agent-browser session is
> attached, agent-browser's own stream server (a loopback websocket with no
> token, in agent-browser's code, not Herdr's) lets any user on this
> machine, and any page served from `localhost` or opened from a file in
> any browser, watch the pane and click and type in it. Every local Herdr
> terminal points agent-browser at Herdr, so any agent-browser run there (a
> project's test suite included) can drive a pane with access on;
> `AGENT_BROWSER_PROVIDER=` opts a terminal out. Turning access off,
> closing the browser, or quitting ends both. Use this browser only with
> test accounts, never your own.

Signing: the dev bundle is ad hoc signed without the hardened runtime, so
library validation is off (`DYLD_INSERT_LIBRARIES` works on the browser
process at its next launch, same user only), and Chromium logs a failed
signature check of its own process (`process_requirement.cc … -67030`);
whether Chromium then skips checks between its processes is unverified.
Local dev bundles of either engine stay ad hoc signed. The everyday WebKit
build that `fork-mac-build.yml` publishes is Developer ID signed with the
hardened runtime (the four entitlements in
`scripts/fork/macos-entitlements.plist`), notarized and stapled, with the
bundle id `dev.herdr.app.browser-daily`; `scripts/fork/daily-update` and
`scripts/browser-daily on` install it without re-signing once
`codesign` passes, `spctl` accepts it as a notarized Developer ID app, and
`stapler validate` passes. When `stapler validate` fails only because it
cannot reach Apple's CloudKit (herdr-app#84; stapler exits 68 and prints
`CloudKit's response is inconsistent with expections`), the build is
installed on `spctl`'s result and the log says so; a ticket Apple revoked
after stapling is then not detected, and the build stays installed until a
newer one replaces it (herdr-app#88 tracks whether that text can also mean a
revoked ticket). A
build with the fork's signature that fails `spctl`, or `stapler` for any
other reason, is held: `daily-update` leaves the installed app and tries
again at its next check, while `browser-daily on` (which has already quit
the app) re-signs it ad hoc.
Anything else is re-signed ad hoc, except in `daily-update`'s download-only
mode, which refuses it and never re-signs (§ Another Mac).

### Dev-only switch (automated tests only)

A build with the switch drops the consent property: an agent that can
relaunch the app (`herdr-app do app.quit`, then the app with the variable
set) can turn its own access on. So only an explicit test build has it:
`scripts/browser-dev-bundle --dev-agent-access` builds a debug bundle with
the `dev-agent-access` Cargo feature. `just browser-dev` and
`just browser-build` leave it out, and release builds ignore it (the code is
behind `debug_assertions` and the feature; the test
`builds_without_the_dev_feature_have_no_dev_switch` pins it).

Started with `HERDR_DEV_AGENT_ACCESS=1` in its own environment, such a
build lets `herdr-app do browser.agent_access --on true` turn access on, so
an agent can test the whole path without a person's click. It is read once
at launch and removed from the environment (terminals never inherit it),
logged as `DEV SWITCH ON` at startup and on every use, and every agent
header and the window's agent strip say "DEV SWITCH: the control socket can
turn agent access on". Show the prototype on a bundle without it
(`just browser-dev --release`).

## Known gaps

The main ones are in [browser-prototype.md](browser-prototype.md#known-gaps).
Smaller ones:

- **An edited `browser-prototype` is detected from `installed.json`.** The
  window stops drawing the mod over pages when the mod's files differ from
  the fingerprints Herdr recorded in `installed.json`, read when the window
  opens and again only when the mod folder changes. That guards against a
  broken edit, not against someone who can also rewrite `installed.json`:
  they can already run code as you, which is outside the threat model
  (cameronsjo/herdr-app#59).
- **Takeover's first call fails.** When a second agent attaches to the same
  page, the first agent's connection ends and the page reopens; the new
  agent's first request gets `herdr: the page isn't there right now (opening
  or reopening): try again`. A retry half a second later works.
- **CEF logs "Timeout of new browser info response"** about 2 s after a
  page fails to load (seen in two test runs' logs). Its effect was not
  investigated.
- **A frame of lag while resizing.** The view follows its block every frame;
  GPUI has no layout-change event or hosted native view.
- **`herdr-app shot` can't see pages.** It renders GPUI only, so a shot shows
  the placeholder where a page is, and a header's whole address as its host
  (see The whole address); a demo needs a screen recording. While the
  window isn't frontmost, `shot` can return a stale frame (the same image
  across changes); raise the window first (`{"raise": true}` on the socket).
- **The bar's width is known only after the pointer crosses it.** Mods get
  no layout size, so the bar measures itself on mouse move. Until then it
  draws its narrow form (no `-`/`+`, a bare zoom number, the viewport icon
  without its name). The painted whole address gives up its width first; the
  field keeps at least 64 px (168 px at most while not editing); in a pane under about
  220 pt what's right of it (zoom, viewport, DevTools) clips instead.
- **No passkeys or security keys yet.** macOS lets an app run WebAuthn for
  any site only with an Apple-managed entitlement
  (`com.apple.developer.web-browser.public-key-credential`) that Herdr's
  team would request. Without it, both engines refuse at once; measured on
  macOS 27.2 with dev builds, `http://127.0.0.1` pages, person and agent
  profiles (`scripts/browser-passkey-probe.html` writes them into its title;
  `?get` adds a timed `get`):
  - **WebKit** reports `isUserVerifyingPlatformAuthenticatorAvailable()` and
    `isConditionalMediationAvailable()` as `false`, and
    `navigator.credentials.get` rejects in 0 ms (`NotAllowedError` on the
    person's profile, `SecurityError` on the agent profile), with no sheet.
    Its `getClientCapabilities()` still says `passkeyPlatformAuthenticator`
    and `hybridTransport` are true, so a site that trusts that call alone
    offers a passkey button that then fails. WebKit has no public API to turn
    WebAuthn off.
  - **CEF** starts with `--disable-blink-features=WebAuth`
    (`LIST_SWITCHES` in `src/browser/runtime.rs`): pages have no
    `PublicKeyCredential`, so sites offer passwords, and
    `navigator.credentials.get` rejects in under 25 ms. Without the switch
    CEF said conditional mediation was available, and a passkey request
    would run with no dialog (CEF in a native parent view has no dialog
    host) until the site's timeout. The switch is process-wide, so it covers
    agent-profile pages too.

  `browser.open_external` (the bar's open-in-browser button, shown on
  hover) opens the page in the default browser, where passkeys work. It
  takes the url from Herdr's record of the page, http or https only. Agents
  can call it too; that gives them nothing new, since a Herdr terminal can
  already run `open <url>`.

  Refusing passkeys on agent-profile pages, once they work, belongs in a
  native WebAuthn bridge, where Herdr's own code decides before any sheet
  shows. A script in the page can't do it: an agent's `eval` runs in that
  page and could undo it. Until the bridge exists, nothing can raise a
  passkey sheet on either engine (above).
- **WebKit interactive capabilities are person-profile only.** On the WebKit
  engine, file upload pickers (`NSOpenPanel`), downloads (sanitized,
  non-clobbering into `<passwd_home>/Downloads` with toast feedback),
  JavaScript dialogs (`alert`, `confirm`, `prompt`), camera/microphone
  permission prompts, HTML element fullscreen, OAuth/SSO popup windows (native
  `NSWindow` hosting a child `WKWebView` created with WebKit's passed-in
  configuration so `window.opener`, `postMessage`, cookies, and session state
  are preserved), external app deep-link prompts (`mailto:`, `slack:`,
  `linear:`, `zoommtg:`, `vscode:`, `1password:`, `tel:`, etc., with Cancel as
  default), HTTP Basic/Digest auth dialogs, homelab self-signed TLS certificate
  prompts (valid HTTPS certificates are evaluated with `SecTrustEvaluateWithError`
  first and never prompt; trusted hosts persist for the session), the inline
  `Cmd+F` find bar, the clickable `"Ext"` toolbar button, and native printing
  (`browser.print` / `Cmd+P`) are enabled on person-profile pages and fail
  closed with zero UI on agent-profile pages. `browser.find` uses `WKWebView`'s
  native find-in-page API on WebKit (not implemented on CEF).
- **WebKit WebExtensions and password manager autofill + passkeys (macOS 15.4+,
  person profile only).** On `browser-webkit`, Herdr hosts a persistent
  `WKWebExtensionController` (`src/browser/webkit_extensions.rs`) strictly for
  person-profile panes; agent-profile `WKWebView`s keep
  `webExtensionController = nil` and are never exposed as extension tabs or
  windows. Unpacked WebExtension directories (containing `manifest.json`) are
  discovered from `~/.config/herdr/extensions/*/` and `settings.json`'s
  `browser.extensions` (`[{ "path": "...", "native_origin": "..." }]`). Native
  messaging is restricted to an explicit host allowlist
  (`com.1password.browser-support` → `1Password-BrowserSupport` and
  `com.apple.passwordmanager` → `PasswordManagerBrowserExtensionHelper` over
  4-byte LE framed stdio); unknown hosts or missing binaries fail closed.
  - **1Password / iCloud Passwords setup:** unpack the Chrome WebExtension into
    `~/.config/herdr/extensions/<name>` (or point `browser.extensions` at it),
    then authorize your Developer ID–signed `Herdr Browser.app` (in
    `/Applications` or `~/Applications`, non-symlinked; ad-hoc dev bundles are
    rejected by 1Password) in **1Password → Settings → Browser → Add Browser**.
    Invoke the extension's native `NSPopover` toolbar popup via the `"Ext"`
    button in the person-profile pane bar or `herdr-app do browser.extension_action`.
  - **Opting into Apple's native WebAuthn/passkey managed entitlement:**
    macOS WebKit still exposes no public API to disable WebAuthn per-`WKWebView`
    or per-data-store, so Herdr's default signing entitlements omit
    `com.apple.developer.web-browser.public-key-credential` (keeping default
    ad-hoc and Developer ID signing working without a managed provisioning
    profile, and preventing agent-profile pages from raising native passkey
    sheets). If you have Apple's approval for the
    `com.apple.developer.web-browser.public-key-credential` managed entitlement
    on your own Developer ID bundle identifier, embed the matching provisioning
    profile at `Herdr Browser.app/Contents/embedded.provisionprofile` and sign
    with a local entitlements override that adds
    `<key>com.apple.developer.web-browser.public-key-credential</key><true/>`
    before notarization; default builds remain untouched.
