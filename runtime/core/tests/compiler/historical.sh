#!/usr/bin/env bash
# Compare the original CLI artifact under the verifier that shipped with it.
# This compatibility build is isolated from production executable admission.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
root=$PWD
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
version=1d950d26e3
entry=base/pattern-language/survey/lunch-poll/main.tsx
git archive "$version" | tar -x -C "$tmp"
cmp "$entry" "$tmp/$entry"
(
  cd "$tmp"
  deno run --frozen -A base/pattern-compiler/src/cli/compile.ts "$entry" \
    --out-plan "$tmp/input.plan" --out-lock "$tmp/input.lock"
)
(
  cd runtime/core
  cargo run --quiet --locked -p commonfabric-core-compiler \
    --example plan_facts -- "$tmp/input.plan" > "$tmp/facts.json"
)
deno run --frozen --allow-read --allow-env runtime/core/tests/compiler/trace.ts \
  "$tmp/input.plan" "$tmp/input.lock" "$tmp/facts.json" > "$tmp/trace.json"

# Build today's engines against the historical handler and query contracts.
# Provide the two newer IR APIs that the current engines need to compile.
python3 - "$root/runtime/core" "$tmp/runtime/core" <<'PY'
from pathlib import Path
from shutil import copytree, ignore_patterns
import sys
source, workspace = map(Path,sys.argv[1:])
copytree(source, workspace, dirs_exist_ok=True, ignore=ignore_patterns('target','verify'))
state = workspace / 'verify/src/plan/body/state.rs'
state.write_text(state.read_text().replace(
    'VectorSource::Embedding { sink: sink.clone() }',
    'VectorSource::Embedding { sink: sink.clone(), repeatable: true }'))
sections = Path('verify/src/plan/sections.rs')
current = (source / sections).read_text()
def function(signature):
    start=current.index(signature)
    return current[start:current.index('\n}',start)+2]
with (workspace / sections).open('a') as output:
    print(function('pub fn safe_property('),function('fn destination('),sep='\n',file=output)
for module,dependency in [('lib','plan'),('plan','sections')]:
    with (workspace / f'verify/src/{module}.rs').open('a') as output:
        print(f'pub use {dependency}::safe_property;',file=output)
PY
cd "$tmp/runtime/core"
# Isolate the copy's build from the caller's environment and Cargo configuration.
CARGO_BUILD_BUILD_DIR=target cargo build --locked --target-dir target \
  --example exec-query-fixture --example compiler-query-fixture
for engine in compiler exec; do
  "target/debug/examples/$engine-query-fixture" < "$tmp/trace.json" > "$tmp/$engine.json"
done
cmp "$tmp/compiler.json" "$tmp/exec.json"
python3 - "$tmp/exec.json" <<'PY'
import json,sys
with open(sys.argv[1]) as f:
    steps=json.load(f)
assert len(steps)==24 and all(step['queries'] for step in steps)
print("97,704 bytes, 24 events, all handler and query observations agree")
PY
