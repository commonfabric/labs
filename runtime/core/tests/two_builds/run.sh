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
cp -R .cargo Cargo.toml Cargo.lock rust-toolchain.toml "$mutant/runtime/core/"
cargo metadata --locked --no-deps --format-version 1 | python3 -c '
import json
from pathlib import Path
import shutil
import sys

workspace = json.load(sys.stdin)
source = Path(workspace["workspace_root"])
destination = Path(sys.argv[1])
members = set(workspace["workspace_members"])
for package in workspace["packages"]:
    if package["id"] in members:
        directory = Path(package["manifest_path"]).parent
        shutil.copytree(directory, destination / directory.relative_to(source), dirs_exist_ok=True)
' "$mutant/runtime/core"
cp ../../base/pattern-language/src/unicode-data.json ../../base/pattern-language/src/tokenizer.ts "$mutant/base/pattern-language/src/"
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
  # Isolate the copy's build from the caller's environment and Cargo configuration.
  CARGO_BUILD_BUILD_DIR="$mutant/target" cargo build --locked \
    --target-dir "$mutant/target" -p commonfabric-core-wasm \
    --target wasm32-unknown-unknown --profile wasm-release
)

node tests/two_builds/replay.mjs "$target/debug/compiled-row-abi" \
  "$target/debug/record-plan" "$target/$wasm_artifact" "$mutant/target/$wasm_artifact"
