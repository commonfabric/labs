#!/usr/bin/env bash
set -eu

if [ "$#" -gt 1 ] || { [ "$#" -eq 1 ] && [ "$1" != "--browser" ]; }; then
  echo "Usage: $0 [--browser]" >&2
  exit 2
fi
cd "$(dirname "$0")/.."

deno task cfcheck \
  --only patterns/apps/lunch-poll/main.tsx \
  --only patterns/apps/topics/main.tsx \
  --only patterns/system/fabrichat/room.tsx \
  --only patterns/system/home/home.tsx

for original in \
  patterns/apps/lunch-poll/multi-user.test.tsx \
  patterns/system/fabrichat/reply-rules.test.tsx \
  patterns/system/home/home.test.tsx \
  patterns/apps/topics/multi-user.test.tsx; do
  deno task cf test "$original"
done

core=runtime/core
engine=$core/target/debug/commonfabric-core-engine
server=$core/target/debug/commonfabric-row-server
wasm=$core/target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm
deno task check-row-patterns
cargo build --locked --manifest-path "$core/Cargo.toml" -p commonfabric-core-engine -p commonfabric-row-server
cargo build --locked --manifest-path "$core/Cargo.toml" -p commonfabric-core-wasm \
  --target wasm32-unknown-unknown --profile wasm-release
deno run --frozen --allow-read --allow-env --allow-run="$engine" \
  base/pattern-compiler/test/run-native.ts "$engine" "$wasm"
deno run --frozen --allow-run="$engine,$server" "$core/workloads/check-native.ts" "$engine" "$server"

for suite in http_acceptance observer_session view_subscription; do
  python3 -B "$core/server/tests/$suite.py" "$server"
done

if [ "${1:-}" = "--browser" ]; then
  python3 -B - "$server" <<'PY'
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, "runtime/core/server/tests")
from http_acceptance import running_server

with tempfile.TemporaryDirectory(prefix="row-parity-browser-") as directory:
    database = Path(directory, "rows.sqlite")
    executable = Path(sys.argv[1]).resolve()
    with running_server(executable, database) as port:
        env = dict(os.environ, ROW_SMOKE_PORT=str(port), ROW_SMOKE_PATH="/")
        env.pop("ROW_SMOKE_ARTIFACTS", None)
        subprocess.run(["node", "runtime/row-client/test/smoke.cjs"], env=env, check=True)
PY
fi
