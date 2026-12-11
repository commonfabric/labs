#!/usr/bin/env bash
# Report the CORE-17 gzip wire budget on the startup Wasm artifact.
set -euo pipefail

enforce=false
if [[ ${1:-} == --enforce ]]; then
  enforce=true
  shift
fi
if [[ $# != 1 || $1 == --* ]]; then
  printf 'Usage: %s [--enforce] BROWSER.wasm\n' "$0" >&2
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
printf 'CORE-17: %d of %d gzip bytes\n' "$bytes" "$ceiling"
if (( bytes > ceiling )); then
  level=warning
  if $enforce; then
    level=error
  fi
  if [[ ${GITHUB_ACTIONS:-} == true ]]; then
    printf '::%s::CORE-17 exceeds the wire budget: %d > %d gzip bytes\n' "$level" "$bytes" "$ceiling"
  else
    printf '%s: CORE-17 exceeds the wire budget: %d > %d gzip bytes\n' "$level" "$bytes" "$ceiling" >&2
  fi
  if $enforce; then
    exit 1
  fi
fi
