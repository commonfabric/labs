#!/usr/bin/env bash
# Report the CORE-17 gzip wire budget on the startup Wasm artifact.
set -euo pipefail

enforce=false
check_browser_abi=false
if [[ ${1:-} == --enforce ]]; then
  enforce=true
  shift
fi
if [[ ${1:-} == --browser-abi ]]; then
  check_browser_abi=true
  shift
fi
if [[ $# != 1 || $1 == --* ]]; then
  printf 'Usage: %s [--enforce] [--browser-abi] ARTIFACT.wasm\n' "$0" >&2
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
if $check_browser_abi; then
  node --input-type=module - "$1" <<'JS'
import { readFileSync } from "node:fs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
const exports = WebAssembly.Module.exports(module);
const functions = exports.filter(({ kind }) => kind === "function")
  .map(({ name }) => name).sort().join(" ");
const memory = exports.some(({ name, kind }) => name === "memory" && kind === "memory");
if (!memory || WebAssembly.Module.imports(module).length ||
    functions !== "alloc dealloc deliver guest_can_write install reset submit tick unsubscribe") {
  throw new Error(`Expected the browser startup Wasm ABI, found functions: ${functions}`);
}
JS
fi
raw=$(wc -c <"$1" | tr -d '[:space:]')
bytes=$(gzip -n -9 -c <"$1" | wc -c | tr -d '[:space:]')
printf 'CORE-17: %d of %d gzip bytes (%d raw bytes)\n' "$bytes" "$ceiling" "$raw"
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
