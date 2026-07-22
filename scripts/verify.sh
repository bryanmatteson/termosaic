#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname -- "${BASH_SOURCE[0]}")/.."

./crates/laidout/scripts/verify.sh
./crates/termosaic/scripts/verify.sh

if [ -d ../turtletap ]; then
  cargo test --manifest-path integration/turtletap-surface/Cargo.toml
else
  echo "skipping TurtleTap integration proof: no sibling ../turtletap checkout"
fi

git diff --check
