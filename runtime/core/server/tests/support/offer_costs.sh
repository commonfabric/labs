#!/usr/bin/env bash
# Measures the server with stored pattern offers, at the commit of this branch
# and at BASE, in turns. Runs from runtime/core of a clean checkout.
set -euo pipefail
BASE=${1:?the commit to compare with}
OUT=$(mktemp -d)
FILES=(server/tests/support/offer_costs.rs)
HEAD=$(git rev-parse HEAD)

build() { # name
  cargo test --locked --release -p commonfabric-core-server --test space_admin_wire \
    --no-run --message-format=json |
    jq -r 'select(.target.name == "space_admin_wire" and .executable != null) | .executable' |
    tail -1 | xargs -I{} cp {} "$OUT/$1"
}

run() { # name, case, sizes
  local log="$OUT/$1-$2-$RANDOM.jsonl"
  echo "== $1, $2"
  CASE=$2 SIZES=$3 CF_WORK_LOG=$log timeout 300 "$OUT/$1" \
    --ignored --exact offer_costs::offer_costs --nocapture |
    { grep -E '^COST|^test result|panicked' || true; }
}

build new
cp "${FILES[@]}" "$OUT"
git checkout --quiet "$BASE"
cp "$OUT/offer_costs.rs" server/tests/support/
printf '\n#[path = "support/offer_costs.rs"]\nmod offer_costs;\n' >> server/tests/space_admin_wire.rs
build base
git checkout --quiet --force "$HEAD"

for case in plain copies; do
  for _ in 1 2; do
    run new "$case" "1 100 1000"
    run base "$case" "1 100 1000"
  done
done
export PAIR=1
for case in plain copies; do
  run new "$case" "1 100 1000"
  run base "$case" "1 100 1000"
done
unset PAIR
run new distinct "1 100 1000"
