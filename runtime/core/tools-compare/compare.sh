#!/usr/bin/env bash
# Usage: compare.sh OUT (in runtime/core). Compiles all patterns, and many small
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
CARGO_TARGET_DIR=$core/target cargo build --locked -p commonfabric-core-compiler --example controls &&
  cp target/debug/examples/controls "$COMPARE_OUT/counts/"
cd "$root" || exit 1
A=$COMPARE_OUT; code=0
for v in main counts; do
  mkdir -p "$A/$v/bin" "$A/$v/out"
  cat > "$A/$v/bin/commonfabric-compiler" <<EOT
#!/usr/bin/env bash
"$A/$v/compiler" "\$@"; c=\$?
if [ "\$1" = "--compile" ]; then n=\${2#*/patterns/}; mkdir -p "$A/$v/out/\$n"; cp -R "\$4/." "$A/$v/out/\$n/"; fi
exit \$c
EOT
  chmod +x "$A/$v/bin/commonfabric-compiler"
  CF_TEST_BIN_DIR=$A/$v/bin deno task check-row-patterns > "$out/$v-patterns.log" 2>&1 || code=1
  tail -3 "$out/$v-patterns.log"
  "$A/counts/delivered" "$A/$v/out" | sort > "$out/$v-delivered.txt"
  "$A/counts/plans" "$A/$v/out" > "$out/$v-plans.txt"
  echo "$v: $(find "$A/$v/out" -name root.plan | wc -l) root plans, $(wc -l < "$out/$v-delivered.txt") outputs"
done
diff "$out"/{main,counts}-delivered.txt | cut -c1-260 | head -40
echo "outputs that readers receive differently: $(diff "$out"/{main,counts}-delivered.txt | grep -c '^>')"
echo "queries with other operators: $(diff "$out"/{main,counts}-plans.txt | grep -c '^>')"
echo "== bound readers of the patterns"; "$A/counts/bound" "$A/main/out" "$A/counts/out" | tee "$out/bound.txt" | tail -40
echo "== bound readers of single lists"; python3 "$core/tools-compare/pairs-bound.py" main counts | tee "$out/pairs.txt" | tail -30
echo "== two steps"; python3 "$core/tools-compare/pairs-bound.py" main counts two | tee "$out/two.txt" | tail -30
[ -x "$A/counts/controls" ] && "$A/counts/controls" "$A/main/out" > "$out/controls.txt" && echo "controls: $(wc -l < "$out/controls.txt")"
exit $code
