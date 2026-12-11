#!/usr/bin/env bash
# Build and replay the two ABI artifacts and the T-VERIFY-1 negative control.
set -euo pipefail

core=$(cd "$(dirname "$0")/../.." && pwd)
cd "$core"
target="$core/target"
wasm_artifact=wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm

cargo build --locked --target-dir "$target" -p commonfabric-core-abi --bin compiled-row-abi
cargo build --locked --target-dir "$target" -p commonfabric-core-workloads --bin record-plan
cargo build --locked --target-dir "$target" -p commonfabric-core-wasm \
  --target wasm32-unknown-unknown --profile wasm-release

# Build the production boundary over a single changed library expression in a
# disposable workspace. Cargo reads the same lockfile and pinned Unicode data.
mutant=$(mktemp -d "${TMPDIR:-/tmp}/crr2-utf16.XXXXXXXX")
trap 'rm -rf "$mutant"' EXIT
mkdir -p "$mutant/runtime/core" "$mutant/base/pattern-language/src"
cp Cargo.toml Cargo.lock rust-toolchain.toml "$mutant/runtime/core/"
cp -R abi floors ir kernel oplib reference verify wasm workloads "$mutant/runtime/core/"
cp ../../base/pattern-language/src/unicode-data.json "$mutant/base/pattern-language/src/"
python3 - "$mutant/runtime/core/oplib/src/text.rs" <<'PY'
from pathlib import Path
import sys

source = Path(sys.argv[1])
text = source.read_text()
codepoint = "Ok(self.bytes.cmp(&other.bytes))"
if text.count(codepoint) != 1:
    raise SystemExit("T-VERIFY-1 expected one code-point comparison to mutate")
source.write_text(text.replace(codepoint, "Ok(self.to_utf16().cmp(&other.to_utf16()))"))
PY
(
  cd "$mutant/runtime/core"
  cargo build --locked --target-dir "$mutant/target" -p commonfabric-core-wasm \
    --target wasm32-unknown-unknown --profile wasm-release
)

node tests/two_builds/replay.mjs "$target/debug/compiled-row-abi" \
  "$target/debug/record-plan" "$target/$wasm_artifact" "$mutant/target/$wasm_artifact"
