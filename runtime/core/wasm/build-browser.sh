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
  # Keep caller locations relative to their source roots in the browser
  # data segment. Cargo merges target flags with the workspace configuration.
  flags=()
  for mapping in "$core=." "${CARGO_HOME:-$HOME/.cargo}/registry/src=registry"; do
    # Quote the path as a TOML string, including checkout paths with spaces.
    mapping=${mapping//\\/\\\\}
    mapping=${mapping//\"/\\\"}
    flags+=(--config "target.wasm32-unknown-unknown.rustflags=[\"--remap-path-prefix=$mapping\"]")
  done
  # Resolve LEB128 relocations at their final widths in the stripped module.
  cargo rustc "${flags[@]}" --lib --locked --package commonfabric-core-wasm --no-default-features \
    --target-dir "$target" --target wasm32-unknown-unknown --profile wasm-release \
    -- -C link-arg=--compress-relocations
)

input="$target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm"
scratch=$(mktemp -d "$1.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
output="$scratch/browser.wasm"
size=$(gzip -n -9 -c <"$input" | wc -c)
printf 'Browser Wasm (raw, gzip): Cargo (%d, %d)\n' "$(wc -c <"$input")" "$size"

# Each optional stage must pay for itself on the wire. Keep Cargo's artifact
# intact so builds can still measure the compiler output independently.
select_smaller() {
  local candidate=$1 label=$2 bytes
  bytes=$(gzip -n -9 -c <"$candidate" | wc -c)
  printf 'Browser Wasm (raw, gzip): %s (%d, %d)\n' "$label" "$(wc -c <"$candidate")" "$bytes"
  if (( bytes <= size )); then
    input=$candidate
    size=$bytes
  fi
}

if command -v wasm-opt >/dev/null 2>&1; then
  # Nearby specializations already share gzip history. Merging them into
  # parameterized functions saves raw bytes but costs wire bytes there.
  dedup=(--duplicate-function-elimination)
  if ! command -v python3 >/dev/null; then
    dedup+=(--merge-similar-functions --duplicate-function-elimination)
  fi
  # Folding common branch tails exposes redundant local stores and branches.
  wasm-opt --all-features --shrink-level=2 "${dedup[@]}" \
    --precompute-propagate --vacuum \
    --remove-unused-brs --optimize-instructions --vacuum --dce \
    --code-folding --rse --vacuum --merge-blocks --precompute-propagate \
    --remove-unused-brs --optimize-instructions --vacuum --dce \
    "$input" -o "$scratch/dedup.wasm"
  select_smaller "$scratch/dedup.wasm" "wasm-opt dedup"
fi

# Score the final bodies and assign short indices after deduplication.
if command -v python3 >/dev/null; then
  python3 "$core/wasm/layout.py" "$input" "$scratch/layout.wasm"
  if command -v wasm-tools >/dev/null; then
    wasm-tools validate "$scratch/layout.wasm"
  fi
  select_smaller "$scratch/layout.wasm" layout
fi

cp "$input" "$output"
chmod 644 "$output"
mv -f "$output" "$1"
