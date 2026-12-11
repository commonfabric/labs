#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 ]]; then
  echo "Usage: bash runtime/core/floors/run-local.sh OUTPUT_DIRECTORY [SAMPLES]" >&2
  exit 2
fi

root=$(cd "$(dirname "$0")/../../.." && pwd -P)
output=$(python3 - "$1" "$root" <<'PY'
import sys
from pathlib import Path

output = Path(sys.argv[1]).resolve()
if output.is_relative_to(Path(sys.argv[2])):
    sys.exit("Pass an output directory outside the checkout.")
print(output)
PY
)
mkdir -p "$output"
samples=${2:-300}
cd "$root"

(
  cd runtime/core
  cargo build --locked --release -p commonfabric-core-floors --features sqlite-vec-floor
  cargo build --locked --profile wasm-release --target wasm32-unknown-unknown -p commonfabric-core-floors --lib
)
native=runtime/core/target/release/commonfabric-core-floors
wasm=runtime/core/target/wasm32-unknown-unknown/wasm-release/commonfabric_core_floors.wasm
"$native" "$samples" > "$output/native-floors-local.jsonl"
"$native" "$samples" text > "$output/text-floors-local.jsonl"
"$native" "$samples" vector > "$output/vector-floors-local.jsonl"
"$native" "$samples" indexed-vector > "$output/indexed-vector-floors-local.jsonl"
node runtime/row-client/test/browser-floors.cjs "$samples" "$wasm" > "$output/browser-floors-local.jsonl"
deno run --frozen -A patterns/integration/m0-f16.browser.ts "$samples" > "$output/socket-floors-local.jsonl"
python3 runtime/core/floors/report.py --diagnostic "$output" > "$output/m0-local-table.md"
