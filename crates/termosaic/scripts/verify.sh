#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname -- "${BASH_SOURCE[0]}")/.."

cargo fmt --all -- --check
cargo check --no-default-features
cargo check
cargo check --no-default-features --features serde
cargo check --no-default-features --features json
cargo check --no-default-features --features progress
cargo check --no-default-features --features adaptive-tables
cargo check --all-features
cargo test --no-default-features
cargo test
cargo test --all-features
cargo check --example basic
cargo clippy --all-targets --all-features -- -D warnings
cargo package --allow-dirty
