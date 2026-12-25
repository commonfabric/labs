#!/usr/bin/env bash
# Usage: order.sh OUT (in runtime/core). Compiles all patterns, and many small
# ones, with main's compiler and this branch's, and compares what readers get.
set -uo pipefail
out=$(mkdir -p "${1:-profile}" && cd "${1:-profile}" && pwd); export COMPARE_OUT=$out/data
core=$PWD; root=$(git rev-parse --show-toplevel); mkdir -p "$COMPARE_OUT"/{main,counts}
main=$(mktemp -d)/main; git fetch -q origin main
git worktree add --quiet --detach "$main" "$(git merge-base HEAD origin/main)" || exit 1
echo "main is $(git -C "$main" log -1 --format='%h %s')"
echo "the branch is $(git log -1 --format='%h %s')"
(cd "$main/runtime/core" && CARGO_TARGET_DIR=$main/target cargo build --locked -p commonfabric-core-compiler \
  --bin commonfabric-compiler && cp "$main/target/debug/commonfabric-compiler" "$COMPARE_OUT/main/compiler") || exit 1
CARGO_TARGET_DIR=$core/target cargo build --locked -p commonfabric-core-compiler --bin commonfabric-compiler \
  --example delivered --example plans --example bound || exit 1
cp target/debug/commonfabric-compiler "$COMPARE_OUT/counts/compiler"
cp target/debug/examples/{delivered,plans,bound} "$COMPARE_OUT/counts/"
for two in "" two; do python3 "$core/tools-compare/pairs-bound.py" main counts $two | tee "$out/pairs$two.txt"; done
