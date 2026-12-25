#!/usr/bin/env bash
# Usage: positions.sh (in runtime/core)
# Reads long lists with the program of the checkout and with that of its merge
# base with main.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
new=$(git rev-parse HEAD)
base=$(git merge-base origin/main "$new")
for commit in "$base" "$new"; do
  git checkout --quiet --force --detach "$commit"
  cargo build --release --locked --bin cf
  cp target/release/cf "$RUNNER_TEMP/cf-$commit"
done
echo "== old: ${base:0:10}, new: ${new:0:10}"
python3 -I "$here/positions_check.py" "$RUNNER_TEMP/cf-$base" \
  "$RUNNER_TEMP/cf-$new" \
  ../../patterns/product/primitives/check-list/main.tsx \
  "$RUNNER_TEMP/positions"
