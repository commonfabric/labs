#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="$PWD/target" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
bash generate.sh
deno check --frozen lower.ts
deno check --frozen --config ../../deno.jsonc ../../patterns/apps/topics/ui.tsx lamp/main.tsx presentation/main.tsx control/main.tsx card/main.tsx
(
  cd ../../runtime/core
  cargo build --locked "$@" -p commonfabric-core-server -p commonfabric-core-cf
)
(cd terminal && cargo build --locked "$@")
swiftc -parse-as-library swift/*.swift -o target/fabric-swift
