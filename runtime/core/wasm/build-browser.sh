#!/usr/bin/env bash
# Builds the browser startup module in its own Cargo target directory.
set -euo pipefail

if [[ $# != 1 ]]; then
  printf 'Usage: %s OUTPUT.wasm\n' "$0" >&2
  exit 2
fi

# The browser suites use the module published by shell-assets in this job.
# Each fixture owns its copy, including tests that replace browser assets.
if [[ -n ${CF_TEST_BROWSER_WASM:-} ]]; then
  cp "$CF_TEST_BROWSER_WASM" "$1"
  exit 0
fi

logical_core=$(cd "$(dirname "$0")/.." && pwd -L)
core=$(cd "$logical_core" && pwd -P)
target="${CARGO_TARGET_DIR:-$core/target}/browser"
(
  cd "$core"
  # Cargo can pass either spelling of a source path to rustc. Map both
  # before caller locations reach the browser data segment.
  registry="${CARGO_HOME:-$HOME/.cargo}/registry/src"
  mkdir -p "$registry"
  physical_registry=$(cd "$registry" && pwd -P)
  flags=()
  for mapping in "$logical_core=." "$core=." \
    "$registry=registry" "$physical_registry=registry"; do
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
  # Keep merged functions on the browser's existing instruction set.
  # With all features enabled Binaryen can introduce typed call_ref.
  # Inline only tiny wrappers before merging common bodies, then remove
  # the unused arguments exposed by the merge.
  wasm-opt --mvp-features --enable-bulk-memory --enable-sign-ext \
    --enable-nontrapping-float-to-int --enable-reference-types \
    --enable-multivalue --enable-mutable-globals --shrink-level=2 \
    --duplicate-function-elimination --precompute-propagate --vacuum \
    --remove-unused-brs --optimize-instructions --vacuum --dce \
    --code-folding --rse --vacuum --merge-blocks --precompute-propagate \
    --remove-unused-brs --optimize-instructions --vacuum --dce \
    --dae-optimizing --remove-unused-module-elements --duplicate-function-elimination \
    --inlining --always-inline-max-function-size=3 \
    --flexible-inline-max-function-size=0 --one-caller-inline-max-function-size=0 \
    --vacuum --remove-unused-module-elements --duplicate-function-elimination \
    --merge-similar-functions --duplicate-function-elimination \
    --dae-optimizing --remove-unused-module-elements \
    --coalesce-locals --reorder-locals --optimize-stack-ir \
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
