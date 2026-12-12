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
  cargo build --locked --package commonfabric-core-wasm --no-default-features \
    --target-dir "$target" --target wasm32-unknown-unknown --profile wasm-release
)

input="$target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm"
output=$(mktemp "$1.XXXXXXXX")
trap 'rm -f "$output"' EXIT
if command -v wasm-opt >/dev/null 2>&1; then
  # Share generic bodies, then fold identical wrappers created by the merge.
  # The full -Oz pipeline shrinks raw bytes but increases the gzip size.
  wasm-opt --all-features --duplicate-function-elimination \
    --merge-similar-functions --duplicate-function-elimination "$input" -o "$output"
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
