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
export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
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
while ((SECONDS < end && rounds < ROUNDS)); do
  rounds=$((rounds + 1))
  log=$out/round-$rounds.log
  "$program" --nocapture probe_waiting_time > "$log" 2>&1 &
  pid=$! started=$SECONDS status=0
  while kill -0 "$pid" 2> /dev/null && ((SECONDS - started < LIMIT)); do
    sleep 0.2
  done
  if kill -0 "$pid" 2> /dev/null; then
    # The stacks show whether a thread is blocked.
    sudo timeout 60 gdb -p "$pid" -batch -ex 'set pagination off' \
      -ex 'thread apply all bt 40' > "${log%.log}.stacks" 2>&1
    kill -9 "$pid"
    wait "$pid" 2> /dev/null
    status=124
  else
    wait "$pid" || status=$?
  fi
  if ((status == 124)); then
    stuck=$((stuck + 1))
    echo "== Round $rounds did not end in $LIMIT s"
    grep -v '^PROBE' "$log" | cut -c1-400 | head -140
    grep -E '^(Thread|#)' "${log%.log}.stacks" | cut -c1-300 | head -600
    [ "$STOP" = first ] && break
  elif ! grep -q 'test result: ok. 1 passed' "$log"; then
    failed=$((failed + 1))
    echo "== Round $rounds failed with status $status"
    tail -40 "$log" | cut -c1-400
  else
    echo "== Round $rounds ended after $((SECONDS - started)) s"
    cut -c1-600 "$log"
  fi
done
echo "== ${PROBE_CASE:-all cases}: $rounds rounds in $((SECONDS - before)) s, $stuck did not end, $failed failed"
((stuck + failed == 0))
