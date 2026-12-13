#!/usr/bin/env bash
# Run the native compiler, replay the lock and verify every executable.
set -euo pipefail
cd "$(dirname "$0")/.."
home=$PWD
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$out/target}"
(
  cd ../../../../runtime/core
  cargo build --locked --offline -p commonfabric-core-compiler \
    -p commonfabric-core-verify -p commonfabric-core-ir
  lib="$CARGO_TARGET_DIR/debug"
  rustc --edition=2024 "$home/test/verify.rs" -o "$out/verify" \
    -L "dependency=$lib/deps" \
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
