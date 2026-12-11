#!/usr/bin/env bash
set -eu

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ] || { [ "$1" = --package-release ] && [ "$#" -ne 2 ]; }; then
  echo "Usage: $0 DATABASE [PORT] | $0 --package-release DIRECTORY" >&2
  exit 2
fi

mode="$1"
if [ "$mode" = --package-release ]; then
  destination="$2"
else
  destination="$1"
fi
case "$destination" in
  /*) ;;
  *) destination="$PWD/$destination" ;;
esac
mkdir -p "$(dirname "$destination")"
cd "$(dirname "$0")/.."
cargo build --locked --profile wasm-release --target-dir target --target wasm32-unknown-unknown -p commonfabric-core-wasm
bash optimize-wasm.sh
cargo build --locked --profile wasm-release --target-dir target/search --target wasm32-unknown-unknown -p commonfabric-core-wasm --no-default-features
cargo build --locked --profile wasm-release --target-dir target/text --target wasm32-unknown-unknown -p commonfabric-core-wasm --no-default-features --features text,callback
bash check-wasm-size.sh target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.optimized.wasm target/search/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm target/text/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm >&2
cargo build --locked --release --target-dir target -p commonfabric-row-server
if [ "$mode" = --package-release ]; then
  exec target/release/commonfabric-row-server --package-release "$destination"
fi
exec target/release/commonfabric-row-server "$destination" "${2:-17363}"
