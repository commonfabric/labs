#!/bin/bash
# Repeats the tests of parts that look something up with CF_CHECK_LOADS=1, and
# counts the runs in which a page differs from the same page read in full.
set -uo pipefail
cd runtime/core || exit 1
work="$(mktemp -d)"
cargo test --locked -p commonfabric-core-server --test space_admin_wire --no-run || exit 1
for i in $(seq 1 30); do
  CF_CHECK_LOADS=1 timeout 300 cargo test --locked -q -p commonfabric-core-server \
    --test space_admin_wire -- --show-output part_lookups::a_part_finds > "$work/$i.txt" 2>&1
  echo "run $i: exit $?, $(grep -c 'CF_CHECK_LOADS: admission' "$work/$i.txt") admission, $(grep -c 'Incremental projection disagrees' "$work/$i.txt") projection"
done
echo "== which tests"
for i in $(seq 1 30); do
  awk '/^---- .* stdout ----$/{ name = $2 }
    /CF_CHECK_LOADS: |Incremental projection disagrees/{ sub(/.*panicked with message /, ""); print name ": " substr($0, 1, 110) }' "$work/$i.txt"
done | sort | uniq -c | sort -rn | head -30
