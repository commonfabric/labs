#!/usr/bin/env bash
# Enforce the CORE-17 gzip wire budget on the startup Wasm artifact.
set -euo pipefail

if [[ $# != 1 ]]; then
  printf 'Usage: %s BROWSER.wasm\n' "$0" >&2
  exit 2
fi

ceiling=$(cat "$(dirname "$0")/wasm-size-ceiling.txt")
if [[ ! "$ceiling" =~ ^[1-9][0-9]*$ ]]; then
  printf 'Invalid positive byte ceiling in wasm-size-ceiling.txt\n' >&2
  exit 2
fi
if [[ $(od -An -N4 -tx1 "$1" | tr -d '[:space:]') != 0061736d ]]; then
  printf 'Expected a WebAssembly binary: %s\n' "$1" >&2
  exit 2
fi
bytes=$(gzip -n -9 -c <"$1" | wc -c | tr -d '[:space:]')
if (( bytes > ceiling )); then
  printf 'CORE-17 exceeds the provisional wire budget: %d > %d bytes\n' "$bytes" "$ceiling" >&2
  exit 1
fi
printf 'CORE-17: %d of %d gzip bytes\n' "$bytes" "$ceiling"
