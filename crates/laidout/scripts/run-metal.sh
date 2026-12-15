#!/usr/bin/env bash
# Usage: scripts/run-metal.sh [display|fullscreen|offscreen] [frames] [regular.ttf ...]
set -euo pipefail
cd "$(dirname -- "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../../target}"
mode=${1:-display}
frames=${2:-3600}
if (($#>=2)); then shift 2; else set --; fi
if (($#==0)); then
  set -- tests/fixtures/fonts/{NotoSans-Regular.ttf,NotoSansArabic.ttf,NotoSansHebrew.ttf} "/System/Library/Fonts/Apple Color Emoji.ttc"
fi
out=${LAIDOUT_OUTPUT:-${CARGO_TARGET_DIR:-target}/metal}
mkdir -p "$out"
lib=${LAIDOUT_LIB:-}
if [[ -z "$lib" ]]; then
  cargo build --release --lib --features typography
  lib=${CARGO_TARGET_DIR:-target}/release/liblaidout.rlib
fi
clang -fobjc-arc -fblocks -O3 -mmacosx-version-min=14.0 -Wall -Wextra -Werror -c examples/metal/host.m -o "$out/host.o"
rustc --edition 2021 -O -D warnings examples/metal/renderer.rs --extern "laidout=$lib" \
  -L "dependency=$(dirname "$lib")/deps" -C "link-arg=$out/host.o" \
  -l framework=AppKit -l framework=Metal -l framework=QuartzCore -l framework=Foundation -l objc \
  -o "$out/laidout-metal"
exec "$out/laidout-metal" "$mode" "$frames" "$@"
