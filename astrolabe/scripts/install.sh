#!/usr/bin/env bash
# Build and install the relay trio (astrolabe-relay, astrolabe-ctl, astrolabe-hook) into
# ~/.local/bin, or roll back to the previous trio. This is the dev install; the app installs
# release builds itself (astrolabe-ctl stack install-relay).
#
#   scripts/install.sh install [--force] [--no-launchd]
#       build --release, back up the installed trio to <bin>.prev, install the trio, render
#       distribution/com.cameronsjo.astrolabe-relay.plist.in with $HOME into
#       ~/Library/LaunchAgents/, and (re)start the relay through launchd
#   scripts/install.sh rollback [--force] [--no-launchd]
#       put the .prev trio back and restart the relay (through launchd when its plist exists)
#
# Both refuse while the relay has live sessions (restarting it kills them) or approvals waiting
# (restarting it drops them) unless --force is given. A relay that is running but does not answer
# astrolabe-ctl is refused even with --force. --no-launchd leaves the LaunchAgent alone (nothing
# rendered, nothing bootstrapped); the relay then runs only when astrolabe-ctl autostarts it. The
# agent is also left alone when
# ASTROLABE_BIN_DIR or ASTROLABE_STATE_DIR is overridden without ASTROLABE_LAUNCH_AGENTS_DIR, so a
# trial install into a scratch dir never repoints the real agent, and when a path holds a character
# the plist cannot carry (the rest of the install still runs). The trio is replaced together: all
# three are staged first, and if a rename fails the ones already moved are restored, so a mixed
# trio is never left installed. Every install and rollback appends a line to
# ~/.local/state/astrolabe/installed in astrolabe-ctl's format (actor=install.sh, a dev build)
# and sets ~/.local/state/astrolabe/install-hold before the swap, so the app's installer never
# replaces a dev build. The swap, the hold and the record line happen under
# ~/.local/state/astrolabe/install.lock, which astrolabe-ctl's installer takes too. To replace one: `astrolabe-ctl stack release-hold`, then
# `astrolabe-ctl stack install-relay --force-dev --stop-idle`.
set -euo pipefail

BINS=(astrolabe-relay astrolabe-ctl astrolabe-hook)

usage() {
  sed -n '2,/^[^#]/{/^#/s/^# \{0,1\}//p;}' "${BASH_SOURCE[0]}"
}

repo_root() {
  local src="${BASH_SOURCE[0]}"
  while [ -L "$src" ]; do src="$(readlink "$src")"; done
  cd "$(dirname "$src")/.." && pwd
}

LABEL=com.cameronsjo.astrolabe-relay

bin_dir() { printf '%s\n' "${ASTROLABE_BIN_DIR:-$HOME/.local/bin}"; }
state_dir() { printf '%s\n' "${ASTROLABE_STATE_DIR:-$HOME/.local/state/astrolabe}"; }
agents_dir() { printf '%s\n' "${ASTROLABE_LAUNCH_AGENTS_DIR:-$HOME/Library/LaunchAgents}"; }
plist_path() { printf '%s/%s.plist\n' "$(agents_dir)" "$LABEL"; }

log() { printf '[astrolabe-install] %s\n' "$*" >&2; }
die() { log "$*"; exit 1; }

require_tools() {
  local t
  for t in "$@"; do
    command -v "$t" >/dev/null || die "required tool not found on PATH: $t"
  done
}

# Succeeds when a relay is running, fails when none is, and exits when that can't be told.
# astrolabe-ctl ps and status autostart a relay, so check for the process first.
relay_running() {
  local rc=0
  pgrep -x astrolabe-relay >/dev/null || rc=$?
  case "$rc" in
    0) return 0 ;;
    1) return 1 ;;
    *) die "pgrep failed (rc=$rc); cannot tell whether a relay is running" ;;
  esac
}

# Prints the relay's session list when a session in it is running, else nothing. `ps` also
# lists sessions that ended or were handed to a terminal ("live":false), which a restart
# does not stop. A list without either mark is one this script can't read, so it counts as running.
live_sessions() {
  local ctl="$1" out
  relay_running || return 0
  out="$("$ctl" ps)" || die "astrolabe-ctl ps failed; refusing to restart a relay whose state is unknown"
  case "$out" in
    *'"sessions":[]'*) return 0 ;;
    *'"live":true'*) printf '%s\n' "$out" ;;
    *'"live":false'*) return 0 ;;
    *) printf '%s\n' "$out" ;;
  esac
}

# Refuses (unless --force) when restarting the relay would kill live sessions.
guard_live_sessions() {
  local force="$1" ctl sessions
  ctl="$(bin_dir)/astrolabe-ctl"
  [ -x "$ctl" ] || return 0
  sessions="$(live_sessions "$ctl")"
  if [ -n "$sessions" ] && [ "$force" != "--force" ]; then
    log "live sessions would be killed by the restart:"
    printf '%s\n' "$sessions" >&2
    die "refusing; finish them or pass --force"
  fi
}

# Refuses (unless --force) when restarting the relay would drop an approval that is waiting. A
# status with no count this script can read counts as one waiting.
guard_pending_approvals() {
  local force="$1" ctl out
  ctl="$(bin_dir)/astrolabe-ctl"
  [ -x "$ctl" ] || return 0
  relay_running || return 0
  out="$("$ctl" status)" || die "astrolabe-ctl status failed; refusing to restart a relay whose state is unknown"
  case "$out" in
    *'"pendingApprovals":0'[,\}]*) return 0 ;;
  esac
  [ "$force" != "--force" ] || return 0
  log "approvals are waiting, or their count could not be read; the restart would drop them:"
  printf '%s\n' "$out" >&2
  die "refusing; answer them in Astrolabe or pass --force"
}

# Takes install.lock on fd 9, the flock astrolabe-ctl's installer takes, or refuses when it is
# held. perl, because macOS has no flock command (shasum is perl too). The lock belongs to the
# open file, so it outlives perl and ends with release_install_lock. That runs before the relay
# is started: a relay that inherited fd 9 would hold the lock for as long as it runs.
take_install_lock() {
  local dir rc=0
  dir="$(state_dir)"
  (umask 077 && mkdir -p "$dir" && : >>"$dir/install.lock") || die "cannot create $dir/install.lock"
  exec 9>>"$dir/install.lock"
  perl -e 'use Fcntl ":flock"; open(my $f, ">>&=", 9) or exit 2; flock($f, LOCK_EX | LOCK_NB) or exit($!{EWOULDBLOCK} ? 1 : 2)' || rc=$?
  case "$rc" in
    0) ;;
    1) die "another install is running (it holds $dir/install.lock); try again when it is done" ;;
    *) die "could not lock $dir/install.lock (perl rc=$rc)" ;;
  esac
}
release_install_lock() { exec 9>&-; }

# Sets the hold marker, so the app's installer leaves the trio alone. NEW_HOLD is 1 when there
# was none before, and drop_new_hold then takes it away again when nothing was installed.
NEW_HOLD=0
set_hold() {
  local marker
  marker="$(state_dir)/install-hold"
  [ -e "$marker" ] || NEW_HOLD=1
  (umask 077 && printf '%s %s actor=install.sh\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$1" >"$marker") ||
    die "cannot write $marker; nothing installed"
}
drop_new_hold() { if [ "$NEW_HOLD" = 1 ]; then rm -f "$(state_dir)/install-hold"; fi; }

sha() { shasum -a 256 "$1" | cut -c1-64; }

# The workspace version from Cargo.toml, or "unknown" when it is not x.y.z.
workspace_version() {
  local v
  v="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' "$(repo_root)/Cargo.toml" | head -1)"
  case "$v" in
    *[!0-9.]* | '' | .* | *. | *..*) printf 'unknown\n' ;;
    *.*.*.*) printf 'unknown\n' ;;
    *.*.*) printf '%s\n' "$v" ;;
    *) printf 'unknown\n' ;;
  esac
}

# Appends one line to the install record, in the format astrolabe-ctl's installer reads
# (crates/astrolabe-ctl/src/install.rs): actor=install.sh marks a dev build. The app leaves one
# alone, as it does while the hold (set_hold) is there, so replacing it takes
# `stack release-hold` and then `stack install-relay --force-dev --stop-idle`.
#   record <installed|rollback> <version> <reason>
record() {
  local outcome="$1" version="$2" reason="$3" dir rev line b
  dir="$(state_dir)"
  mkdir -p "$dir"
  rev="$(git -C "$(repo_root)" rev-parse --short=12 HEAD 2>/dev/null || printf 'unknown')"
  line="$(date -u +%Y-%m-%dT%H:%M:%SZ) $outcome actor=install.sh version=$version rev=$rev"
  for b in relay ctl hook; do
    line="$line $b=$(sha "$(bin_dir)/astrolabe-$b")"
  done
  line="$line app=- reason=$reason"
  (umask 077 && printf '%s\n' "$line" >>"$dir/installed")
  log "recorded: $line"
  log "set $dir/install-hold: the app will not replace this build; to replace it, run \`astrolabe-ctl stack release-hold\`, then \`astrolabe-ctl stack install-relay --force-dev --stop-idle\`"
}

# Prints 1 when this run manages the LaunchAgent, else 0 (and why, on stderr). It is off under
# --no-launchd, without launchctl, when a path cannot be written into the plist, and when
# ASTROLABE_BIN_DIR or ASTROLABE_STATE_DIR is overridden without ASTROLABE_LAUNCH_AGENTS_DIR: a trial
# install into a scratch dir must not repoint the real login agent at it.
launchd_mode() {
  if [ "$1" != 1 ]; then echo 0; return 0; fi
  if ! command -v launchctl >/dev/null; then
    log "launchctl not found; leaving the LaunchAgent alone"
    echo 0; return 0
  fi
  if [ -z "${ASTROLABE_LAUNCH_AGENTS_DIR:-}" ] && { [ -n "${ASTROLABE_BIN_DIR:-}" ] || [ -n "${ASTROLABE_STATE_DIR:-}" ]; }; then
    log "ASTROLABE_BIN_DIR/ASTROLABE_STATE_DIR is overridden; leaving the real LaunchAgent alone (set ASTROLABE_LAUNCH_AGENTS_DIR to manage one)"
    echo 0; return 0
  fi
  if ! plist_paths_ok; then echo 0; return 0; fi
  echo 1
}

# Succeeds when HOME, the bin dir and the state dir can be written into the plist: absolute, and
# free of the characters XML or the substitution would treat specially (refused, not escaped).
# On a refusal it logs why and fails, so only the launchd step is skipped, never the install.
plist_paths_ok() {
  local v
  for v in "$HOME" "$(bin_dir)" "$(state_dir)"; do
    case "$v" in
      /*) ;;
      *) log "launchd step skipped: path is not absolute: $v"; return 1 ;;
    esac
    case "$v" in
      *[\&\<\>\"\'\\]* | *$'\n'*)
        log "launchd step skipped: a path has a character the plist cannot hold (& < > quote backslash newline): $v"
        return 1
        ;;
    esac
  done
}

# Renders the plist template with this machine's paths; plist_paths_ok has already vetted them.
render_plist() {
  local root="$1" out="$2" tpl text tmp
  tpl="$root/distribution/$LABEL.plist.in"
  [ -f "$tpl" ] || die "plist template not found: $tpl"
  # Bash 5.2 reads & in a replacement as the matched text; plist_paths_ok refused any, but keep it off.
  shopt -u patsub_replacement 2>/dev/null || true
  text="$(cat "$tpl")"
  text="${text//@HOME@/$HOME}"
  text="${text//@BIN_DIR@/$(bin_dir)}"
  text="${text//@STATE_DIR@/$(state_dir)}"
  case "$text" in
    *@HOME@* | *@BIN_DIR@* | *@STATE_DIR@*) die "unrendered placeholder left in $tpl" ;;
  esac
  mkdir -p "$(dirname "$out")" "$(state_dir)"
  tmp="$(mktemp "$out.XXXXXX")" || die "cannot create a temp file beside $out"
  printf '%s\n' "$text" >"$tmp" || { rm -f "$tmp"; die "writing $out failed"; }
  if command -v plutil >/dev/null && ! plutil -lint "$tmp" >/dev/null; then
    rm -f "$tmp"
    die "rendered plist failed plutil -lint; nothing installed"
  fi
  mv -f "$tmp" "$out" || { rm -f "$tmp"; die "installing $out failed"; }
  log "rendered $out"
}

# Reloads the LaunchAgent: bootout (not-loaded is fine), then bootstrap. A bootstrap right after
# a bootout can fail while the old job is still tearing down, so it is retried briefly. Returns
# non-zero when it never took, so the caller can still bring the relay up before failing.
bootstrap_launchd() {
  local plist domain n
  plist="$(plist_path)"
  domain="gui/$(id -u)"
  launchctl bootout "$domain/$LABEL" >/dev/null 2>&1 || true
  for n in 1 2 3 4 5; do
    if launchctl bootstrap "$domain" "$plist"; then
      log "bootstrapped $domain/$LABEL"
      return 0
    fi
    sleep 1
  done
  log "launchctl bootstrap $domain $plist failed; the relay is not under launchd"
  return 1
}

# Waits for the relay launchd just started to accept on operator.sock. astrolabe-ctl autostarts a
# second relay when it cannot connect, so asking it for status before the socket is up would race
# launchd's. The relay removes its sockets on shutdown, so a socket that connects is the new one.
wait_for_relay_socket() {
  local sock tries="${ASTROLABE_SOCKET_WAIT_SECS:-5}" n=0
  sock="$(state_dir)/operator.sock"
  while [ "$n" -lt $((tries * 10)) ]; do
    if [ -S "$sock" ] && { ! command -v nc >/dev/null || nc -U -w 1 "$sock" </dev/null >/dev/null 2>&1; }; then
      return 0
    fi
    sleep 0.1
    n=$((n + 1))
  done
  log "operator.sock did not come up within ${tries}s; astrolabe-ctl will start the relay itself"
}

restart_relay() {
  local agent="$1" ctl rc=0
  ctl="$(bin_dir)/astrolabe-ctl"
  "$ctl" stop >/dev/null
  if [ "$agent" = 1 ] && [ -f "$(plist_path)" ]; then
    if bootstrap_launchd; then wait_for_relay_socket; else rc=1; fi
  fi
  "$ctl" status
  return "$rc"
}

# Replaces the trio together. $1 is the source directory and $2 a suffix on each source name
# (empty for a build, .prev for a rollback). Each is staged beside its target first; each rename
# is atomic, and if one fails the ones already moved are put back, so the trio never mixes. A
# failure that leaves the old trio in place also drops the hold this run set. With "keep" as $3 the
# replaced trio becomes .prev, only once the new one is in, so a failure leaves .prev as it was.
place_bins() {
  local dir src_dir="$1" suffix="$2" keep="${3:-}" b moved=() m restored=1
  dir="$(bin_dir)"
  for b in "${BINS[@]}"; do
    if ! { cp "$src_dir/$b$suffix" "$dir/.$b.new.$$" && chmod 755 "$dir/.$b.new.$$"; }; then
      for m in "${BINS[@]}"; do rm -f "$dir/.$m.new.$$"; done
      drop_new_hold
      die "staging $b failed"
    fi
  done
  for b in "${BINS[@]}"; do
    if [ -e "$dir/$b" ]; then
      cp -p "$dir/$b" "$dir/.$b.old.$$" || {
        for m in "${BINS[@]}"; do rm -f "$dir/.$m.new.$$" "$dir/.$m.old.$$"; done
        drop_new_hold
        die "snapshotting $b failed"
      }
    fi
  done
  for b in "${BINS[@]}"; do
    if mv -f "$dir/.$b.new.$$" "$dir/$b"; then
      moved+=("$b")
      continue
    fi
    # ${moved[@]+…}: an empty array under set -u is an error on bash 3.2.
    for m in ${moved[@]+"${moved[@]}"}; do
      if [ -e "$dir/.$m.old.$$" ]; then
        mv -f "$dir/.$m.old.$$" "$dir/$m" || { restored=0; log "restoring $m failed; restore it from $dir/.$m.old.$$"; }
      else
        rm -f "$dir/$m" || restored=0
      fi
    done
    for m in "${BINS[@]}"; do rm -f "$dir/.$m.new.$$"; done
    [ "$restored" = 1 ] || die "installing $b failed and the trio may be mixed; installs stay held"
    drop_new_hold
    die "installing $b failed; the trio was put back"
  done
  # Every older .prev goes first: stopped halfway, this leaves one missing, which a rollback
  # refuses, never two builds mixed. A binary that was not installed has no .prev.
  if [ "$keep" = keep ]; then
    for b in "${BINS[@]}"; do rm -f "$dir/$b.prev"; done
    for b in "${BINS[@]}"; do
      [ ! -e "$dir/.$b.old.$$" ] || mv -f "$dir/.$b.old.$$" "$dir/$b.prev" || log "keeping $b.prev failed; there is no build to roll back to"
    done
  fi
  for b in "${BINS[@]}"; do rm -f "$dir/.$b.old.$$"; log "installed $dir/$b"; done
}

do_install() {
  local force="$1" agent root dir b changed=0 keep="" extra=""
  require_tools cargo pgrep shasum perl
  root="$(repo_root)"
  dir="$(bin_dir)"
  agent="$(launchd_mode "$2")"
  mkdir -p "$dir"

  log "building release binaries in $root"
  cargo build --release --workspace --manifest-path "$root/Cargo.toml"

  guard_live_sessions "$force"
  guard_pending_approvals "$force"
  # Render before the pair is placed, so a refused path or a failed lint leaves the install untouched.
  if [ "$agent" = 1 ]; then
    render_plist "$root" "$(plist_path)"
    extra="launchd=1 plist=$(sha "$(plist_path)")"
  fi

  take_install_lock
  for b in "${BINS[@]}"; do
    [ -x "$root/target/release/$b" ] || die "build produced no $root/target/release/$b"
    if [ ! -e "$dir/$b" ] || [ "$(sha "$dir/$b")" != "$(sha "$root/target/release/$b")" ]; then
      changed=1
    fi
  done
  # .prev is a trio: when any binary changes, all three are kept, so rollback restores a trio that
  # ran together. Re-installing the same build keeps the existing trio as the real previous version.
  if [ "$changed" -eq 0 ]; then
    log "build unchanged; keeping the existing .prev trio"
  elif [ -e "$dir/astrolabe-relay" ] || [ -e "$dir/astrolabe-ctl" ] || [ -e "$dir/astrolabe-hook" ]; then
    keep=keep
  fi
  set_hold installed
  place_bins "$root/target/release" "" "$keep"
  record installed "$(workspace_version)" "dev install${extra:+ $extra}"
  release_install_lock
  restart_relay "$agent"
}

do_rollback() {
  local force="$1" agent dir b
  require_tools pgrep shasum perl
  dir="$(bin_dir)"
  agent="$(launchd_mode "$2")"
  for b in "${BINS[@]}"; do
    [ -e "$dir/$b.prev" ] || die "no $dir/$b.prev to roll back to"
  done
  guard_live_sessions "$force"
  guard_pending_approvals "$force"
  # An installed agent is re-rendered, so one copied from an old template picks up this machine's paths.
  if [ "$agent" = 1 ] && [ -f "$(plist_path)" ]; then
    render_plist "$(repo_root)" "$(plist_path)"
  fi
  take_install_lock
  set_hold rollback
  place_bins "$dir" .prev
  record rollback unknown "install.sh rollback"
  release_install_lock
  restart_relay "$agent"
}

# Parses "[--force] [--no-launchd]" (either order) into FORCE and USE_LAUNCHD.
parse_flags() {
  FORCE="" USE_LAUNCHD=1
  local a
  for a in "$@"; do
    case "$a" in
      --force) FORCE=--force ;;
      --no-launchd) USE_LAUNCHD=0 ;;
      *) usage >&2; exit 2 ;;
    esac
  done
}

main() {
  case "${1:-}" in
    install)
      shift
      parse_flags "$@"
      do_install "$FORCE" "$USE_LAUNCHD"
      ;;
    rollback)
      shift
      parse_flags "$@"
      do_rollback "$FORCE" "$USE_LAUNCHD"
      ;;
    -h | --help | help) usage ;;
    *) usage >&2; exit 2 ;;
  esac
}

main "$@"
