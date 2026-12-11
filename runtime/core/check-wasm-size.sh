#!/usr/bin/env bash

set -euo pipefail

# Provisional regression guard. CORE-17 budget approval is still open.
ceiling_bytes=250000
wasm_path="${1:-target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm}"
wire_bytes=$(gzip -n -9 -c -- "$wasm_path" | wc -c)
if (( wire_bytes > ceiling_bytes )); then
  printf 'WASM exceeds the provisional size guard (%d > %d bytes)\n' "$wire_bytes" "$ceiling_bytes" >&2
  exit 1
fi
printf 'WASM fits the provisional size guard (%d of %d bytes)\n' "$wire_bytes" "$ceiling_bytes"
if (( $# >= 2 )); then
  search_bytes=$(gzip -n -9 -c -- "$2" | wc -c)
  printf 'Lazy search WASM is %d bytes, %d bytes combined with the default module\n' "$search_bytes" "$((wire_bytes + search_bytes))"
fi
