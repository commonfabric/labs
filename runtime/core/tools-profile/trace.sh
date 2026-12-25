#!/usr/bin/env bash
# Usage: trace.sh (in runtime/core). Prints why the reply to a press waits.
set -uo pipefail
export PROFILE_ROWS=100 PROFILE_PAGES=2 PROFILE_SECONDS=1
code=0
run() { # TARGET TEST
  cargo test --locked -p commonfabric-core-server --test "$1" -- \
    --exact --ignored --nocapture "$2" > trace.log 2>&1 || code=1
  echo "== $2"; grep RESULT trace.log || tail -30 trace.log
  for phase in other editLink; do
    echo "-- $phase"; sed -n "/PHASE $phase/,/RESULT/p" trace.log | grep TRACE | head -24
  done
}
run engine_verb_routing profile_root_pages
run space_admin_wire instance_bindings::profile_added_pages
exit $code
