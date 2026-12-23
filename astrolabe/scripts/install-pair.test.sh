#!/usr/bin/env bash
# Regression test for scripts/install.sh: .prev is kept as a trio, so rollback never restores
# a relay, ctl and hook that never ran together; every install and rollback writes a dev-build
# record line (actor=install.sh) and the hold marker. Runs in a temp dir with stub cargo/pgrep and fake
# binaries; it never touches the installed relay. Usage: install-pair.test.sh [install.sh]
set -uo pipefail
SRC="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/install.sh}"
T=$(mktemp -d "${TMPDIR:-/tmp}/astinst.XXXXXX"); trap 'rm -rf "$T"' EXIT
mkdir -p "$T/root/scripts" "$T/root/distribution" "$T/root/target/release" "$T/bin" "$T/state" "$T/stubs" "$T/home"
cp "$SRC" "$T/root/scripts/install.sh"; : > "$T/root/Cargo.toml"
cp "$(dirname "$SRC")/../distribution/"*.plist.in "$T/root/distribution/"
printf '#!/bin/sh\nexit 0\n' > "$T/stubs/cargo"; printf '#!/bin/sh\nexit 1\n' > "$T/stubs/pgrep"
printf '#!/bin/sh\nexit 0\n' > "$T/stubs/launchctl"; chmod +x "$T/stubs/"*
# HOME and the stub launchctl keep the default launchd path off the real LaunchAgents.
export PATH="$T/stubs:/usr/bin:/bin:/usr/sbin" HOME="$T/home" ASTROLABE_BIN_DIR="$T/bin" ASTROLABE_STATE_DIR="$T/state"
unset ASTROLABE_LAUNCH_AGENTS_DIR
mk() { # $1=relay tag $2=ctl tag [$3=hook tag]
  printf '#!/bin/sh\n# relay %s\nexit 0\n' "$1" > "$T/root/target/release/astrolabe-relay"
  printf '#!/bin/sh\n# ctl %s\necho ok\n' "$2" > "$T/root/target/release/astrolabe-ctl"
  printf '#!/bin/sh\n# hook %s\nexit 0\n' "${3:-h1}" > "$T/root/target/release/astrolabe-hook"
  chmod +x "$T/root/target/release/"*
}
tag() { sed -n 's/^# //p' "$1"; }
run() { bash "$T/root/scripts/install.sh" "$@" >/dev/null 2>"$T/err" || { echo "FAIL: install.sh $* exited non-zero"; cat "$T/err"; exit 1; }; }
mk r1 c1 h1; run install
last="$(tail -1 "$T/state/installed")"
case "$last" in
  *" installed actor=install.sh version=unknown rev="*" relay="*" ctl="*" hook="*" app=- reason=dev install"*) ;;
  *) echo "FAIL: install record line has the wrong shape: $last"; exit 1 ;;
esac
[ -f "$T/state/install-hold" ] || { echo "FAIL: install did not set the hold marker"; exit 1; }
rm -f "$T/state/install-hold"
mk r2 c2 h2; run install
mk r2 c3 h3; run install
pair="$(tag "$T/bin/astrolabe-relay.prev")+$(tag "$T/bin/astrolabe-ctl.prev")+$(tag "$T/bin/astrolabe-hook.prev")"
echo "prev after C: $pair (want relay r2+ctl c2+hook h2)"
rm -f "$T/state/install-hold"
run rollback
got="$(tag "$T/bin/astrolabe-relay")+$(tag "$T/bin/astrolabe-ctl")+$(tag "$T/bin/astrolabe-hook")"
echo "after rollback: $got"
case "$(tail -1 "$T/state/installed")" in
  *" rollback actor=install.sh version=unknown "*) ;;
  *) echo "FAIL: rollback record line has the wrong shape: $(tail -1 "$T/state/installed")"; exit 1 ;;
esac
[ -f "$T/state/install-hold" ] || { echo "FAIL: rollback did not set the hold marker"; exit 1; }
mk r2 c3 h3; run install; run install   # same build twice keeps .prev
pair2="$(tag "$T/bin/astrolabe-relay.prev")+$(tag "$T/bin/astrolabe-ctl.prev")+$(tag "$T/bin/astrolabe-hook.prev")"
echo "prev after same-build reinstall: $pair2"
left="$(find "$T/bin" -name '.astrolabe-*.new.*' -o -name '.astrolabe-*.old.*' | wc -l | tr -d ' ')"
if [ "$left" != 0 ]; then echo "FAIL: $left staging files left in the bin dir"; exit 1; fi
if [ "$got" != "relay r2+ctl c2+hook h2" ]; then echo "FAIL: rollback gave a never-run trio"; exit 1; fi
if [ "$pair2" != "relay r2+ctl c2+hook h2" ]; then echo "FAIL: a same-build reinstall replaced .prev"; exit 1; fi
# The live-session guard, with a relay "running": only a running session, or a list the
# script can't read, refuses. $T/ps is what the installed ctl's `ps` answers.
printf '#!/bin/sh\nexit 0\n' > "$T/stubs/pgrep"
printf '#!/bin/sh\n# ctl ps\n[ "$1" = ps ] && exec cat "%s/ps"\necho ok\n' "$T" > "$T/bin/astrolabe-ctl"
chmod +x "$T/bin/astrolabe-ctl"
sed '$d' "$SRC" > "$T/guard.sh"   # every function, without the last line's main call
[ "$(tail -1 "$SRC")" = 'main "$@"' ] || { echo "FAIL: install.sh no longer ends in main; fix this test"; exit 1; }
guard() { # $1=want (allow|refuse) $2=what $3=ps answer
  local rc=0 out
  printf '%s\n' "$3" > "$T/ps"
  out="$(bash -c '. "$1"; guard_live_sessions ""' _ "$T/guard.sh" 2>&1)" || rc=$?
  case "$1:$rc" in
    allow:0) ;;
    refuse:1) case "$out" in *"refusing; finish them"*) ;; *) echo "FAIL: guard ($2) failed for another reason: $out"; exit 1 ;; esac ;;
    *) echo "FAIL: guard ($2): want $1, got rc=$rc: $out"; exit 1 ;;
  esac
}
guard allow "no sessions" '{"ok":true,"data":{"sessions":[]}}'
guard allow "only ended ones" '{"ok":true,"data":{"sessions":[{"sessionId":"a","live":false,"pid":null},{"sessionId":"b","live":false}]}}'
guard refuse "one running among ended" '{"ok":true,"data":{"sessions":[{"sessionId":"a","live":false},{"sessionId":"b","live":true,"pid":7}]}}'
guard refuse "no live marks" '{"ok":true,"data":{"sessions":[{"sessionId":"a"}]}}'
guard refuse "not a session list" 'something else'
echo PASS
