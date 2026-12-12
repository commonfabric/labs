#!/usr/bin/env bash
# Builds the browser startup module in its own Cargo target directory.
set -euo pipefail

if [[ $# != 1 ]]; then
  printf 'Usage: %s OUTPUT.wasm\n' "$0" >&2
  exit 2
fi

core=$(cd "$(dirname "$0")/.." && pwd)
target="$core/target/browser"
(
  cd "$core"
  # Resolve LEB128 relocations at their final widths in the stripped module.
  cargo rustc --lib --locked --package commonfabric-core-wasm --no-default-features \
    --target-dir "$target" --target wasm32-unknown-unknown --profile wasm-release \
    -- -C link-arg=--compress-relocations
)

input="$target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm"
output=$(mktemp "$1.XXXXXXXX")
trap 'rm -f "$output"' EXIT
if command -v wasm-opt >/dev/null 2>&1; then
  # Share generic bodies, then fold identical wrappers created by the merge.
  # Fold constants and simplify branches without the inlining and local
  # rewrites of -Oz, which cost gzip bytes on this module.
  # Folding common branch tails exposes redundant local stores and branches.
  wasm-opt --all-features --shrink-level=2 \
    --duplicate-function-elimination --merge-similar-functions \
    --duplicate-function-elimination --precompute-propagate --vacuum \
    --remove-unused-brs --optimize-instructions --vacuum --dce \
    --code-folding --rse --vacuum --merge-blocks --precompute-propagate \
    --remove-unused-brs --optimize-instructions --vacuum --dce \
    "$input" -o "$output"
  raw_gzip=$(gzip -n -9 -c <"$input" | wc -c)
  optimized_gzip=$(gzip -n -9 -c <"$output" | wc -c)
  printf 'Browser Wasm (raw, gzip): Cargo (%d, %d), wasm-opt dedup (%d, %d)\n' \
    "$(wc -c <"$input")" "$raw_gzip" "$(wc -c <"$output")" "$optimized_gzip"
  # Binaryen optimizes raw instructions. CORE-17 charges the gzip wire size.
  if (( optimized_gzip > raw_gzip )); then
    cp "$input" "$output"
  fi
else
  cp "$input" "$output"
fi
chmod 644 "$output"
mv -f "$output" "$1"
