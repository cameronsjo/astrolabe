# shellcheck shell=bash
# FORK(bootstrap): finds the build toolchain the way CI pins it, for
# scripts/fork/bootstrap and scripts/browser-dev-bundle. Sourced, never run.
#
# Versions come from .github/workflows/ci.yml's env (RUST_TOOLCHAIN,
# ZIG_VERSION) and fork-mods.yml's bun-version, so a sync that bumps CI moves
# the local check with it; nothing here repeats a version number.
#
# herdr_toolchain_setup exports what a build needs in this process: PATH gains
# the directory holding cargo when cargo is not on it (~/.cargo/bin, or
# Homebrew's keg-only rustup), RUSTUP_TOOLCHAIN is CI's Rust when rustup has
# it and nothing set it already, and ZIG is a Zig of CI's version. Bash 3.2
# safe: daily-update's launchd agent can run the bundle under /bin/bash.

herdr_repo_root() { (cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd); }

# herdr_pin <file under .github/workflows> <key>: the first "key: value" there,
# or nothing when it is missing or not a plain version (it becomes an argument
# to rustup and mise, so a leading "-" must never reach them).
herdr_pin() {
  local v
  v=$(sed -n "s/^[[:space:]]*$2:[[:space:]]*\([^[:space:]#]*\).*/\1/p" "$(herdr_repo_root)/.github/workflows/$1" | head -1)
  case $v in "" | [!0-9A-Za-z]* | *[!0-9A-Za-z._-]*) return 0 ;; esac
  echo "$v"
}
herdr_rust_pin() { herdr_pin ci.yml RUST_TOOLCHAIN; }
herdr_zig_pin() { herdr_pin ci.yml ZIG_VERSION; }
herdr_bun_pin() { herdr_pin fork-mods.yml bun-version; }

# herdr_zig_version <zig binary>: its version, or nothing when it does not run.
herdr_zig_version() { [ -n "$1" ] && "$1" version 2>/dev/null | head -1; }

# herdr_zig_ok <version> <pin>: the rule ghostty's build.zig applies (requireZig):
# the pin's major.minor and a patch at or above it, so 0.16.1 builds for a 0.16.0
# pin; a dev build (0.16.0-dev.N) or 0.17.0 does not.
herdr_zig_ok() {
  local patch=${1#"${2%.*}".} pin_patch=${2##*.}
  [ "$patch" != "$1" ] || return 1
  case $patch in "" | *[!0-9]*) return 1 ;; esac
  case $pin_patch in "" | *[!0-9]*) [ "$1" = "$2" ]; return ;; esac
  [ "$patch" -ge "$pin_patch" ]
}

# herdr_resolve_zig <pin>: prints the Zig a build uses (herdr_zig_ok decides
# what matches). An exported ZIG that matches wins; one that runs but does not
# match is refused (exit 1:
# the caller set it on purpose); one that does not run is ignored. Then zig on
# PATH, then mise's install of the pin. Exit 3 when none matches.
herdr_resolve_zig() {
  local want=$1 got cand dir
  if [ -n "${ZIG:-}" ]; then
    got=$(herdr_zig_version "$ZIG")
    herdr_zig_ok "$got" "$want" && { echo "$ZIG"; return 0; }
    [ -n "$got" ] && return 1
  fi
  cand=$(command -v zig 2>/dev/null) && herdr_zig_ok "$(herdr_zig_version "$cand")" "$want" && { echo "$cand"; return 0; }
  if command -v mise >/dev/null 2>&1 && dir=$(mise where "zig@$want" 2>/dev/null) && [ -n "$dir" ]; then
    for cand in "$dir/bin/zig" "$dir/zig"; do
      herdr_zig_ok "$(herdr_zig_version "$cand")" "$want" && { echo "$cand"; return 0; }
    done
  fi
  return 3
}

# herdr_find_cargo: prints the cargo a build would use, or fails.
herdr_find_cargo() {
  local cand
  command -v cargo 2>/dev/null && return 0
  for cand in "$HOME/.cargo/bin/cargo" "${HOMEBREW_PREFIX:-/opt/homebrew}/opt/rustup/bin/cargo"; do
    [ -x "$cand" ] && { echo "$cand"; return 0; }
  done
  return 1
}

herdr_toolchain_setup() {
  local cargo rust want zig rc toolchains
  cargo=$(herdr_find_cargo) || { echo "toolchain: cargo not found on PATH, in ~/.cargo/bin or in Homebrew's rustup; run: just bootstrap" >&2; return 2; }
  command -v cargo >/dev/null 2>&1 || PATH="${cargo%/*}:$PATH"
  export PATH
  rust=$(herdr_rust_pin)
  if [ -z "${RUSTUP_TOOLCHAIN:-}" ] && [ -n "$rust" ] && toolchains=$(rustup toolchain list 2>/dev/null); then
    case $'\n'$toolchains in *$'\n'"$rust-"*) export RUSTUP_TOOLCHAIN="$rust" ;; esac
  fi
  want=$(herdr_zig_pin)
  [ -n "$want" ] || { echo "toolchain: .github/workflows/ci.yml has no plain-version ZIG_VERSION" >&2; return 2; }
  zig=$(herdr_resolve_zig "$want") && { export ZIG="$zig"; return 0; }
  rc=$?
  if [ "$rc" = 1 ]; then
    echo "toolchain: ZIG=$ZIG is Zig $(herdr_zig_version "$ZIG"), the build needs $want or a later ${want%.*} patch; unset ZIG or point it at one" >&2
  else
    echo "toolchain: no Zig $want (zig on PATH: $(herdr_zig_version "$(command -v zig 2>/dev/null)" || true)); run: just bootstrap" >&2
  fi
  return 2
}
