#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname -- "${BASH_SOURCE[0]}")/.."

export RUST_TEST_THREADS=1

cargo fmt --all -- --check
cargo check --no-default-features
cargo check
cargo check --no-default-features --features serde
cargo check --no-default-features --features json
cargo check --no-default-features --features progress
cargo check --no-default-features --features adaptive-tables
cargo check --all-features
cargo check --target i686-unknown-linux-gnu --all-features --lib
cargo test --no-default-features
cargo test
cargo test --all-features
cargo check --example basic
cargo clippy --all-targets --all-features -- -D warnings
cargo check -p termosaic-tree-sitter
cargo test -p termosaic-tree-sitter
cargo clippy -p termosaic-tree-sitter --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps
if [[ -d ../laidout ]]; then
  laidout_path="$(cd ../laidout && pwd -P)"
  cargo package --allow-dirty \
    --config "patch.crates-io.laidout.path='$laidout_path'"
  termosaic_path="$(pwd -P)"
  cargo package -p termosaic-tree-sitter --allow-dirty \
    --config "patch.crates-io.laidout.path='$laidout_path'" \
    --config "patch.crates-io.termosaic.path='$termosaic_path'"
else
  cargo package --allow-dirty
  cargo package -p termosaic-tree-sitter --allow-dirty
fi
