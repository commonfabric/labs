#!/bin/bash
# Usage: names.sh NAME:COMMIT... Builds the browser module of each COMMIT as a
# publication builds it. For each it writes to $RUNNER_TEMP/out: NAME.wasm,
# NAME.wasm.names with the names of the functions, and NAME-cargo.wasm, which
# Cargo wrote before the other tools changed it.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
export CARGO_TARGET_DIR="$RUNNER_TEMP/names-target"
out="$RUNNER_TEMP/out"
mkdir -p "$out"
npm ci --ignore-scripts --prefix .github/row-binaryen
cp -R .github/row-binaryen "$RUNNER_TEMP/binaryen"
export PATH="$RUNNER_TEMP/binaryen/node_modules/.bin:$PATH"
command -v wasm-opt python3
for item in "$@"; do
  name=${item%%:*} commit=${item#*:}
  git fetch --quiet --no-tags origin "$commit"
  git checkout -q --force --detach "$commit"
  echo "== $name $commit"
  runtime/core/wasm/build-browser.sh "$out/$name.wasm" 2>&1 | tail -20
  cp "$CARGO_TARGET_DIR/browser/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm" \
    "$out/$name-cargo.wasm"
done
ls -l "$out"
