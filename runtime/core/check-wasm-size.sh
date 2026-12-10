#!/usr/bin/env bash

set -euo pipefail

# CORE-17 scaffold guard. README.md defines how the owner sets the ceiling.
ceiling_bytes=250000
wasm_path="${1:-target/wasm32-unknown-unknown/release/commonfabric_core_wasm.wasm}"
wire_bytes=$(gzip -n -9 -c -- "$wasm_path" | wc -c)
if (( wire_bytes > ceiling_bytes )); then
  printf 'WASM exceeds its wire ceiling (%d > %d bytes)\n' "$wire_bytes" "$ceiling_bytes" >&2
  exit 1
fi
printf 'WASM fits its wire ceiling (%d of %d bytes)\n' "$wire_bytes" "$ceiling_bytes"
