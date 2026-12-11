#!/usr/bin/env bash

set -euo pipefail

# Provisional regression guard. CORE-17 budget approval is still open.
ceiling_bytes=$(cat "$(dirname "$0")/wasm-size-ceiling.txt")
wasm_path="${1:-target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.optimized.wasm}"
wire_bytes=$(gzip -n -9 -c -- "$wasm_path" | wc -c)
if (( wire_bytes > ceiling_bytes )); then
  printf 'WASM exceeds the provisional size guard (%d > %d bytes)\n' "$wire_bytes" "$ceiling_bytes" >&2
  exit 1
fi
printf 'WASM fits the provisional size guard (%d of %d bytes)\n' "$wire_bytes" "$ceiling_bytes"
total_bytes=$wire_bytes
for path in "${@:2}"; do
  asset_bytes=$(gzip -n -9 -c -- "$path" | wc -c)
  printf 'Lazy WASM %s is %d bytes
' "$path" "$asset_bytes"
  total_bytes=$((total_bytes + asset_bytes))
done
printf 'Combined WASM is %d bytes
' "$total_bytes"
