#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname -- "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../../target}"
data="${1:-${CARGO_TARGET_DIR:-target}/unicode}"
mkdir -p "$data"
fetch() {
  local file="$data/${1##*/}"
  if [[ ! -f "$file" ]]; then
    curl --fail --show-error --location "https://www.unicode.org/Public/$1" -o "$file"
  fi
  printf '%s  %s\n' "$2" "$file" | shasum -a 256 --check
}
fetch 17.0.0/ucd/auxiliary/GraphemeBreakTest.txt e2d134d2c52919bace503ebb6a551c1855fe1a1faec18478c78fff254a1793ec
fetch 15.0.0/ucd/auxiliary/LineBreakTest.txt 371bde4052aa593b108684ae292d8ea2dbb93c19990e0cdf416fa7239557aac3
fetch 16.0.0/ucd/BidiCharacterTest.txt d04a51a90052dcd71c4e91ee5b3a9d973ee35c12406b5a99875ac8163c8f2804
cargo build --release --features bidi --example conformance
"${CARGO_TARGET_DIR:-target}/release/examples/conformance" "$data"
