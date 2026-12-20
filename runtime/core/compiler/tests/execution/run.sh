#!/usr/bin/env bash
# Link the workspace libraries together without adding the executor to the compiler.
set -euo pipefail
cd "$(dirname "$0")/../../.."
libs=(compiler exec verify ir kernel workloads store)
packages=()
externs=()
for lib in "${libs[@]}"; do
  packages+=(-p "commonfabric-core-$lib")
  externs+=(--extern "commonfabric_core_$lib=target/debug/libcommonfabric_core_$lib.rlib")
done
cargo build --locked --offline --target-dir target "${packages[@]}"
rustc --edition 2024 --test compiler/tests/execution/native.rs \
  -L dependency=target/debug/deps "${externs[@]}" -o target/debug/compiler-execution
target/debug/compiler-execution "$@"
