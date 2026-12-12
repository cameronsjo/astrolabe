#!/usr/bin/env bash
# Writes THIRD-PARTY-NOTICES: the licenses of the relay workspace's Rust
# dependencies. It ships beside the relay programs in each browser-<sha>
# release (.github/workflows/fork-mac-build.yml).
#
#   scripts/notices.sh          regenerate it (needs cargo-about 0.9.3:
#                               cargo install --locked cargo-about --version 0.9.3 --features cli)
#   scripts/notices.sh --check  exit 1 when Cargo.lock, about.toml or about.hbs
#                               changed since it was made (needs no cargo-about)
set -euo pipefail
cd "$(dirname "$0")/.."

out=THIRD-PARTY-NOTICES
inputs=(Cargo.lock about.toml about.hbs)

header() {
  local f
  echo "Astrolabe relay third-party notices"
  echo "==================================="
  echo "Regenerate with just notices in astrolabe/."
  echo
  for f in "${inputs[@]}"; do
    echo "Input-SHA256: $(shasum -a 256 "$f" | cut -d' ' -f1) $f"
  done
  echo
  echo "Generated with cargo-about 0.9.3. Includes all platforms and build/dev dependencies."
}

if [[ ${1:-} == --check ]]; then
  want=$(header)
  lines=$(( $(wc -l <<<"$want") ))
  got=$(head -n "$lines" "$out" 2>/dev/null || true)
  if [[ $got != "$want" ]]; then
    echo "$out is stale: one of ${inputs[*]} changed since it was made. Run just notices in astrolabe/ and commit it." >&2
    diff <(echo "$got") <(echo "$want") >&2 || true
    exit 1
  fi
  echo "$out is current"
  exit 0
fi
[[ $# -eq 0 ]] || { echo "usage: scripts/notices.sh [--check]" >&2; exit 2; }

version=$(cargo about --version 2>/dev/null || true)
[[ $version == "cargo-about 0.9.3" ]] ||
  { echo "need cargo-about 0.9.3 (found: ${version:-none}): cargo install --locked cargo-about --version 0.9.3 --features cli" >&2; exit 2; }
body=$(cargo about generate --locked about.hbs)
tmp=$(mktemp "$out.XXXXXX")
{ header; printf '%s\n' "$body"; } > "$tmp"
mv -f "$tmp" "$out"
echo "wrote $out"
