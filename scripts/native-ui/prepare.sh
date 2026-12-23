#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
bash generate.sh
deno check --frozen lower.ts
deno check --frozen --config ../../deno.jsonc ../../patterns/apps/topics/ui.tsx lamp/main.tsx headless/main.tsx presentation/main.tsx control/main.tsx card/main.tsx
(
  cd ../../runtime/core
  cargo build --locked "$@" -p commonfabric-core-server -p commonfabric-core-cf
)
cargo +1.93.0 build --locked --workspace --lib --bins --examples "$@"
cargo +1.93.0 rustc --locked -p fabric-ui-host --lib --crate-type cdylib "$@"
profile=debug
for opt in "$@"; do
  if [[ "$opt" == --release ]]; then profile=release; fi
done
swift_flags=(-Onone)
if [[ "$profile" == release ]]; then swift_flags=(-O); fi
OUT="$PWD/target" SWIFT_PIN="$PWD/target/WebAsset.swift" bash render-host/build.sh
swiftc "${swift_flags[@]}" -parse-as-library -import-objc-header host/ui.h swift/*.swift target/WebAsset.swift "target/$profile/libfabric_ui_host.a" -o target/fabric-swift
