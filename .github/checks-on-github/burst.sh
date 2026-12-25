#!/usr/bin/env bash
# Usage: burst.sh COMMIT TEST (in runtime/core)
# Runs one test 40 times on a loaded machine, in COMMIT and in main.
set -uo pipefail
for commit in origin/main "$1"; do
  git checkout --quiet --force --detach "$commit" || exit 1
  program=$(cargo test --locked -p commonfabric-core-server \
    --test d52_live_burst_and_recovery --no-run \
    --message-format=json-render-diagnostics |
    jq -r 'select(.reason == "compiler-artifact" and .executable != null
      and .target.name == "d52_live_burst_and_recovery") | .executable')
  [ -x "$program" ] || exit 1
  busy=()
  for _ in $(seq $(($(nproc) * 6))); do
    yes > /dev/null &
    busy+=($!)
  done
  failed=0
  for _ in $(seq 40); do
    (cd server && CARGO_MANIFEST_DIR=$PWD timeout 120 "$program" --exact "$2") > out 2>&1 ||
      { failed=$((failed + 1)); grep -A1 panicked out | head -3; }
  done
  kill "${busy[@]}"
  wait "${busy[@]}" 2> /dev/null
  echo "== $(git log -1 --format=%h): $failed of 40 failed"
done
