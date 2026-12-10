#!/usr/bin/env bash
set -eu

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
  echo "Usage: $0 DATABASE [PORT]" >&2
  exit 2
fi

case "$1" in
  /*) database="$1" ;;
  *) database="$PWD/$1" ;;
esac
mkdir -p "$(dirname "$database")"
cd "$(dirname "$0")/.."
cargo build --locked --profile wasm-release --target-dir target --target wasm32-unknown-unknown -p commonfabric-core-wasm
bash check-wasm-size.sh >&2
cargo build --locked --release --target-dir target -p commonfabric-row-server
exec target/release/commonfabric-row-server "$database" "${2:-17363}"
