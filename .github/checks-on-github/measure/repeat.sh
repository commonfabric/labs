#!/usr/bin/env bash
# Usage: repeat.sh CHECKOUT OUT_DIR
# Repeats the measurement of waiting writers in one checkout and keeps the log
# of every round that fails or does not end. PROBE_CASE names the case, MINUTES
# the time for all rounds, and LIMIT the seconds for one round. With
# STOP=first the first round that does not end is the last one.
set -uo pipefail
mkdir -p "$2"
out=$(cd "$2" && pwd)
unset CF_SERVER CF_KEY_FILE CF_DEPLOYMENT CF_JOURNAL
export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0
ulimit -n "$(ulimit -Hn)"
cd "$1/runtime/core" || exit 1
cargo test --locked --release -p commonfabric-core-server --lib --no-run \
  --message-format=json-render-diagnostics > "$out/build.json" || exit 1
program=$(jq -r 'select(.reason == "compiler-artifact" and .executable != null
  and .profile.test and (.target.kind | index("lib"))) | .executable' \
  "$out/build.json")
rm "$out/build.json"
[ -x "$program" ] || { echo "No test program: $program"; exit 1; }
cd server || exit 1
export CARGO_MANIFEST_DIR=$PWD
end=$((SECONDS + MINUTES * 60)) rounds=0 stuck=0 failed=0 before=$SECONDS
while ((SECONDS < end)); do
  rounds=$((rounds + 1))
  log=$out/round-$rounds.log
  timeout "$LIMIT" "$program" --nocapture probe_waiting_time > "$log" 2>&1
  status=$?
  if ((status == 124)); then
    stuck=$((stuck + 1))
    echo "== Round $rounds did not end in $LIMIT s"
    grep -v '^PROBE' "$log" | cut -c1-400 | head -140
    [ "$STOP" = first ] && break
  elif ! grep -q 'test result: ok. 1 passed' "$log"; then
    failed=$((failed + 1))
    echo "== Round $rounds failed with status $status"
    tail -40 "$log" | cut -c1-400
  elif ((rounds == 1)); then
    cut -c1-400 "$log"
  else
    rm "$log"
  fi
done
echo "== ${PROBE_CASE:-all cases}: $rounds rounds in $((SECONDS - before)) s, $stuck did not end, $failed failed"
((stuck + failed == 0))
