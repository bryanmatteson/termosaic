#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname -- "${BASH_SOURCE[0]}")/.."

./crates/laidout/scripts/verify.sh
./crates/termosaic/scripts/verify.sh

git diff --check
