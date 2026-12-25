#!/usr/bin/env bash
# Run the native compiler, replay the lock and verify every executable.
set -euo pipefail
cd "$(dirname "$0")/.."
home=$PWD
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(cd ../../../runtime/core && pwd -P)/target}"
(
  cd ../../../runtime/core
  artifacts=$(cargo build --locked --offline --message-format=json-render-diagnostics \
    --workspace --lib --bin commonfabric-compiler)
  lib="$CARGO_TARGET_DIR/debug"
  # Each library's dependencies sit beside the files Cargo reports for them.
  dirs=$(jq -r 'select(.reason == "compiler-artifact") | .filenames[] | sub("/[^/]*$"; "")' <<<"$artifacts" | sort -u)
  dependencies=()
  while read -r dir; do
    dependencies+=(-L "dependency=$dir")
  done <<<"$dirs"
  rustc --edition=2024 "$home/test/verify.rs" -o "$out/verify" \
    "${dependencies[@]}" \
    --extern "commonfabric_core_compiler=$lib/libcommonfabric_core_compiler.rlib" \
    --extern "commonfabric_core_ir=$lib/libcommonfabric_core_ir.rlib" \
    --extern "commonfabric_core_verify=$lib/libcommonfabric_core_verify.rlib"
)
compiler="$CARGO_TARGET_DIR/debug/commonfabric-compiler"
"$compiler" --compile main.tsx --out-dir "$out/initial"
"$compiler" --compile main.tsx --out-dir "$out/replay" \
  --check-lock "$out/initial/root.lock"
"$out/verify" "$out/initial"
"$out/verify" "$out/replay"
cat "$out/initial/manifest.json"
(
  cd test
  "$compiler" --compile open.tsx --out-dir "$out/open"
  "$out/verify" "$out/open" open
)
