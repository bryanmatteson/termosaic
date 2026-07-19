#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname -- "${BASH_SOURCE[0]}")/.."

if [[ -n "$(git status --porcelain)" ]]; then
  echo "release verification requires a clean workspace" >&2
  exit 1
fi

./crates/laidout/scripts/verify-release.sh
./crates/termosaic/scripts/verify-release.sh
