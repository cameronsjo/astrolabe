#!/usr/bin/env bash
# Regression test for the LaunchAgent step of scripts/install.sh: the plist is rendered from
# distribution/*.plist.in with the installing user's $HOME (no path from the template's author
# survives), bootstrapped idempotently (bootout, then bootstrap gui/<uid>), and skipped under
# --no-launchd or when the bin/state dir is overridden. Runs in scratch
# homes with stub cargo/pgrep/launchctl; it never touches the real LaunchAgents or the installed
# relay. Usage: install-launchd.test.sh [install.sh]
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC="${1:-$HERE/install.sh}"
T=$(mktemp -d "${TMPDIR:-/tmp}/astlaunchd.XXXXXX"); trap 'rm -rf "$T"' EXIT
mkdir -p "$T/root/scripts" "$T/root/distribution" "$T/root/target/release" "$T/stubs"
cp "$SRC" "$T/root/scripts/install.sh"; : > "$T/root/Cargo.toml"
cp "$HERE/../distribution/"*.plist.in "$T/root/distribution/"
printf '#!/bin/sh\nexit 0\n' > "$T/stubs/cargo"
printf '#!/bin/sh\nexit 1\n' > "$T/stubs/pgrep"
printf '#!/bin/sh\necho "$@" >> "%s/launchctl.log"\nexit 0\n' "$T" > "$T/stubs/launchctl"
chmod +x "$T/stubs/"*
printf '#!/bin/sh\nexit 0\n' > "$T/root/target/release/astrolabe-relay"
printf '#!/bin/sh\nexit 0\n' > "$T/root/target/release/astrolabe-hook"
printf '#!/bin/sh\necho "ctl $*" >> "%s/ctl.log"\necho ok\n' "$T" > "$T/root/target/release/astrolabe-ctl"
chmod +x "$T/root/target/release/"*
export PATH="$T/stubs:/usr/bin:/bin:/usr/sbin"
unset ASTROLABE_BIN_DIR ASTROLABE_STATE_DIR ASTROLABE_LAUNCH_AGENTS_DIR
export ASTROLABE_SOCKET_WAIT_SECS=0   # no relay runs here; do not wait for its socket

uid="$(id -u)"
fail() { echo "FAIL: $*"; exit 1; }
run() { bash "$T/root/scripts/install.sh" "$@" >/dev/null 2>"$T/err" || { echo "FAIL: install.sh $* exited non-zero"; cat "$T/err"; exit 1; }; }
# Each case gets a fresh scratch home. The names hold a space and are not the template author's home.
N=0
new_home() {
  N=$((N + 1))
  HOME="$T/scratch home $N"; export HOME
  mkdir -p "$HOME"
  PLIST="$HOME/Library/LaunchAgents/com.cameronsjo.astrolabe-relay.plist"
  : > "$T/launchctl.log"; : > "$T/ctl.log"
}

# Positive control: the stub records what it is called with, so an empty log below means "not called".
launchctl probe; [ "$(cat "$T/launchctl.log")" = "probe" ] || fail "launchctl stub does not record its calls"

new_home
run install
[ -f "$PLIST" ] || fail "install did not render $PLIST"
if command grep -q '/Users/olduser' "$PLIST"; then fail "rendered plist still holds the template author's home"; fi
if command grep -q '@[A-Z_]*@' "$PLIST"; then fail "rendered plist has an unrendered placeholder"; fi
command grep -qF "<string>$HOME/.local/bin/astrolabe-relay</string>" "$PLIST" || fail "ProgramArguments is not \$HOME/.local/bin/astrolabe-relay"
command grep -qF "$HOME/.local/state/astrolabe/relay.stdout.log" "$PLIST" || fail "stdout log is not under \$HOME"
command grep -qF "$HOME/.local/state/astrolabe/relay.stderr.log" "$PLIST" || fail "stderr log is not under \$HOME"
command grep -qF "$HOME/.local/share/mise/shims" "$PLIST" || fail "PATH has no \$HOME mise shims"
if command -v plutil >/dev/null; then plutil -lint "$PLIST" >/dev/null || fail "rendered plist fails plutil -lint"; fi
command grep -qF "<key>SuccessfulExit</key>" "$PLIST" || fail "KeepAlive has no SuccessfulExit condition"
if command grep -A1 '<key>KeepAlive</key>' "$PLIST" | command grep -q '<true/>'; then fail "KeepAlive is a bare true: launchd would restart the relay after astrolabe-ctl stop"; fi
if command -v plutil >/dev/null; then
  [ "$(plutil -extract KeepAlive.SuccessfulExit raw "$PLIST")" = false ] || fail "KeepAlive.SuccessfulExit is not false"
fi
command grep -q 'launchd=1 plist=' "$HOME/.local/state/astrolabe/installed" || fail "the install record does not name the agent"

want="bootout gui/$uid/com.cameronsjo.astrolabe-relay
bootstrap gui/$uid $PLIST"
[ "$(cat "$T/launchctl.log")" = "$want" ] || { echo "FAIL: launchctl calls differ"; echo "want:"; echo "$want"; echo "got:"; cat "$T/launchctl.log"; exit 1; }

# Idempotent: a second install leaves one identical plist and repeats bootout then bootstrap.
before="$(shasum -a 256 "$PLIST")"; : > "$T/launchctl.log"
run install
[ "$(shasum -a 256 "$PLIST")" = "$before" ] || fail "second install changed the plist"
[ "$(cat "$T/launchctl.log")" = "$want" ] || fail "second install did not repeat bootout then bootstrap"
left="$(find "$HOME/Library/LaunchAgents" -type f | wc -l | tr -d ' ')"
[ "$left" = 1 ] || fail "LaunchAgents holds $left files, want only the plist"

# Rollback reloads the agent that is installed (a changed build first, so a .prev pair exists).
printf '#!/bin/sh\n# v2\nexit 0\n' > "$T/root/target/release/astrolabe-relay"
run install
: > "$T/launchctl.log"
run rollback
[ "$(cat "$T/launchctl.log")" = "$want" ] || fail "rollback did not reload the LaunchAgent"

# Rollback re-renders an agent copied from an old hardcoded template.
printf '<string>/Users/olduser/.local/bin/astrolabe-relay</string>\n' > "$PLIST"
run rollback
if command grep -q '/Users/olduser' "$PLIST"; then fail "rollback kept an old hardcoded plist"; fi

# --no-launchd: nothing rendered, nothing bootstrapped.
new_home
run install --no-launchd
[ ! -e "$PLIST" ] || fail "--no-launchd rendered a plist"
[ ! -s "$T/launchctl.log" ] || fail "--no-launchd called launchctl: $(cat "$T/launchctl.log")"
# Rollback with no installed agent bootstraps nothing.
printf '#!/bin/sh\n# v3\nexit 0\n' > "$T/root/target/release/astrolabe-relay"
run install --no-launchd
run rollback
[ ! -s "$T/launchctl.log" ] || fail "rollback without an installed agent called launchctl"

# The agent is left alone when the bin dir is overridden without a LaunchAgents dir, so a trial
# install cannot repoint the real agent.
new_home
ASTROLABE_BIN_DIR="$T/trial-bin" run install
[ ! -e "$PLIST" ] || fail "an overridden ASTROLABE_BIN_DIR rendered into the real LaunchAgents"
[ ! -s "$T/launchctl.log" ] || fail "an overridden ASTROLABE_BIN_DIR called launchctl"
ASTROLABE_BIN_DIR="$T/trial-bin" ASTROLABE_LAUNCH_AGENTS_DIR="$T/agents" run install
command grep -qF "$T/trial-bin/astrolabe-relay" "$T/agents/com.cameronsjo.astrolabe-relay.plist" || fail "ASTROLABE_LAUNCH_AGENTS_DIR with an overridden bin dir was not rendered"

# A home path the plist cannot carry skips only the launchd step: the pair still installs.
for hex in 26 3c 22 5c; do   # & < " backslash
  bad="$(printf '%b' "\\x$hex")"
  [ -n "$bad" ] || fail "could not build the character for 0x$hex"
  new_home
  HOME="$T/odd${bad}home"; export HOME; mkdir -p "$HOME"
  run install
  [ -x "$HOME/.local/bin/astrolabe-relay" ] || fail "a home with '$bad' stopped the binary install"
  [ ! -e "$HOME/Library/LaunchAgents" ] || fail "a home with '$bad' still rendered a plist"
  [ ! -s "$T/launchctl.log" ] || fail "a home with '$bad' still called launchctl"
  command grep -q 'launchd step skipped' "$T/err" || fail "a home with '$bad' skipped launchd without saying so"
  command grep -q '^ctl status' "$T/ctl.log" || fail "a home with '$bad' did not restart the relay"
done

# --help lists the whole header and stops at the code.
help="$(bash "$T/root/scripts/install.sh" --help)"
case "$help" in *"install-relay --force-dev --stop-idle"*) ;; *) fail "--help is cut short" ;; esac
case "$help" in *"set -e"*) fail "--help leaks past the header" ;; esac

# A failing bootstrap fails the install, names bootstrap, and still brings the relay up.
new_home
printf '#!/bin/sh\ncase "$1" in bootstrap) exit 5 ;; esac\nexit 0\n' > "$T/stubs/launchctl"
if bash "$T/root/scripts/install.sh" install >/dev/null 2>"$T/err"; then fail "install succeeded though launchctl bootstrap failed"; fi
command grep -q 'bootstrap' "$T/err" || fail "bootstrap failure not named in the error"
command grep -q '^ctl status' "$T/ctl.log" || fail "a failed bootstrap left the relay down (ctl status never ran)"
echo PASS
