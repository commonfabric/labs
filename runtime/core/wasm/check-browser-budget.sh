#!/usr/bin/env bash
# Holds the browser startup module to its size budget (CORE-17), checks that
# building it twice gives the same bytes (CORE-18), and runs the collaborative
# editing test against it. It needs the binaryen `.github/row-binaryen` pins
# on the path, which the lanes' `binaryen` capability puts there.
set -euo pipefail

core=$(cd "$(dirname "$0")/.." && pwd)
cd "$core"
command -v wasm-opt >/dev/null || {
  echo "check-browser-budget: wasm-opt is not on the path" >&2
  exit 1
}
target="${CARGO_TARGET_DIR:-$core/target}"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

bash wasm/build-browser.sh "$work/first.wasm"
# The second build starts from no browser build at all.
rm -rf "$target/browser"
bash wasm/build-browser.sh "$work/rebuilt.wasm"
cmp "$work/first.wasm" "$work/rebuilt.wasm"
cmp "$work/first.wasm.names" "$work/rebuilt.wasm.names"
python3 wasm/layout.py \
  "$target/browser/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm" \
  "$work/cargo.wasm" --strip
./check-wasm-size.sh --browser-abi "$work/cargo.wasm"
./check-wasm-size.sh --enforce --browser-abi "$work/first.wasm"
deno run --allow-read --frozen wasm/collaborative.test.mjs "$work/first.wasm"
