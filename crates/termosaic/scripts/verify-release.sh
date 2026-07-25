#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname -- "${BASH_SOURCE[0]}")/.."

if [[ -n "$(git status --porcelain)" ]]; then
  echo "release verification requires a clean Termosaic worktree" >&2
  exit 1
fi

./scripts/verify.sh

workspace_root="$(git rev-parse --show-toplevel)"
evidence_dir="$workspace_root/target/release-evidence/prepared-kernel"
baseline="$evidence_dir/termosaic-baseline.json"
candidate="$evidence_dir/termosaic-final.json"
for artifact in "$baseline" "$candidate"; do
  if [[ ! -f "$artifact" ]]; then
    echo "missing release benchmark artifact: $artifact" >&2
    exit 1
  fi
done

cargo bench --bench human_doc --all-features -- \
  compare \
  --baseline "$baseline" \
  --candidate "$candidate" \
  --dependency-transition docs/benchmark-dependency-transition-0.3.toml

shasum -a 256 "$baseline" "$candidate"

git diff --check
