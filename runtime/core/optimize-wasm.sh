#!/usr/bin/env bash
set -euo pipefail

if (( $# > 1 )); then
  echo "Usage: $0 [RAW_WASM]" >&2
  exit 2
fi

core=$(cd "$(dirname "$0")" && pwd)
raw="${1:-$core/target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm}"
if [[ "$raw" != *.wasm || "$raw" = *.optimized.wasm || ! -f "$raw" ]]; then
  echo "Expected the raw Cargo WebAssembly module: $raw" >&2
  exit 2
fi

qualified="${raw%.wasm}.optimized.wasm"
stamp="${qualified}.sha256"
sha() {
  node -e 'const f=require("node:fs"); const c=require("node:crypto"); console.log(c.createHash("sha256").update(f.readFileSync(process.argv[1])).digest("hex"))' "$1"
}

raw_sha=$(sha "$raw")
script_sha=$(sha "$core/optimize-wasm.sh")
lock_sha=$(sha "$core/wasm-optimizer/package-lock.json")
identity() {
  printf '%s\n%s\n%s\n%s\n' "$script_sha" "$lock_sha" "$raw_sha" "$(sha "$1")"
}
if [[ -f "$qualified" && -f "$stamp" ]] && [[ "$(cat "$stamp")" = "$(identity "$qualified")" ]]; then
  exit 0
fi

tool="$core/wasm-optimizer"
optimizer="$tool/node_modules/.bin/wasm-opt"
if [[ ! -x "$optimizer" ]] || [[ "$("$optimizer" --version)" != "wasm-opt version 123 (version_123)" ]]; then
  npm ci --prefix "$tool" --ignore-scripts --no-audit --no-fund
fi

temporary=$(mktemp "${qualified}.XXXXXX")
temporary_stamp=$(mktemp "${stamp}.XXXXXX")
trap 'rm -f "$temporary" "$temporary_stamp"' EXIT

# Keep byte-oriented deduplication separate from the compiler's -Oz pass.
"$optimizer" --enable-bulk-memory --enable-nontrapping-float-to-int \
  --enable-sign-ext --enable-mutable-globals --enable-reference-types --enable-multivalue \
  --duplicate-function-elimination --merge-similar-functions --vacuum --merge-blocks \
  --optimize-instructions --remove-unused-brs \
  "$raw" -o "$temporary"
if [[ "$(sha "$raw")" != "$raw_sha" ]]; then
  echo "Raw WebAssembly changed during optimization" >&2
  exit 1
fi
bash "$core/check-wasm-size.sh" "$temporary"
identity "$temporary" > "$temporary_stamp"
mv "$temporary" "$qualified"
mv "$temporary_stamp" "$stamp"
