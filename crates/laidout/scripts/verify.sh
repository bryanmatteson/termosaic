#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname -- "${BASH_SOURCE[0]}")/.."

export RUST_TEST_THREADS=1

if [[ $(uname -s) == Darwin ]]; then
  out=${CARGO_TARGET_DIR:-target}/metal
  mkdir -p "$out"
  clang -std=c11 -Wall -Wextra -Werror tests/metal_cadence.c -o "$out/cadence-test"
  "$out/cadence-test"
  clang -fsyntax-only -fobjc-arc -fblocks -mmacosx-version-min=14.0 -Wall -Wextra -Werror examples/metal/host.m
fi

cargo fmt --all -- --check
cargo test --all-targets
# Keep source locations in trybuild's diagnostics on machines where a
# compiler cache otherwise replaces checkout paths with virtual paths.
if [[ -n "${LAIDOUT_TEST_CONFIG:-}" ]]; then
  cargo test --all-targets --all-features --config "$LAIDOUT_TEST_CONFIG"
else
  cargo test --all-targets --all-features
fi
cargo test --doc --no-default-features
cargo test --doc --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo check --target i686-unknown-linux-gnu --no-default-features --lib
cargo check --target i686-unknown-linux-gnu --all-features --lib
RUSTDOCFLAGS="-D warnings" CARGO_TARGET_DIR=target/rustdoc cargo doc --all-features --no-deps
sh proofs/check-cost-model-laws.sh
cargo package --allow-dirty
