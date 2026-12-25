#!/bin/bash
# Usage: measure.sh MAIN_DIR CHANGE_DIR OUT_DIR
# Measures how long a writer waits for the rules of other spaces, in two checkouts
# that already contain the changed routing.rs. ROUNDS (default 5) sets the rounds.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
main=$(cd "$1" && pwd); change=$(cd "$2" && pwd)
mkdir -p "$3"; out=$(cd "$3" && pwd)
rounds=${ROUNDS:-5}
unset CF_SERVER CF_KEY_FILE CF_DEPLOYMENT CF_JOURNAL || true
export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0
ulimit -n "$(ulimit -Hn)" || true

build() { # NAME DIR ; writes the path of the test program to OUT_DIR/NAME.program
  grep -q probe_waiting_time "$2/runtime/core/server/src/directory/routing.rs" || {
    echo "$2 does not contain the changed routing.rs" >&2; return 1; }
  (cd "$2/runtime/core" && CARGO_TARGET_DIR="$2/measure-target" cargo test --locked --release \
    -p commonfabric-core-server --lib --no-run --message-format=json-render-diagnostics) > "$out/$1.build.json"
  python3 - "$out/$1.build.json" > "$out/$1.program" <<'P'
import json, sys
found = [m["executable"] for m in map(json.loads, open(sys.argv[1]))
         if m.get("reason") == "compiler-artifact" and m.get("executable")
         and m["profile"]["test"] and "lib" in m["target"]["kind"]]
assert len(found) == 1, found
print(found[0])
P
}
build main "$main"
build change "$change"

run() { # NAME DIR ROUND
  local log="$out/$1-$3.log" status=0
  echo "$1 round $3, load before it: $(uptime | sed 's/.*average[s]*: *//')" | tee -a "$out/load.txt" >&2
  cd "$2/runtime/core/server"
  TIMEFORMAT='CPU %U %S WALL %R'
  { time CARGO_MANIFEST_DIR="$PWD" timeout 1200 "$(cat "$out/$1.program")" --nocapture \
      probe_waiting_time > "$log" 2>&1; } 2> "$out/$1-$3.time" || status=$?
  if [ $status != 0 ] || ! grep -q "test result: ok. 1 passed" "$log"; then
    echo "$1 round $3 failed with status $status" >&2; tail -40 "$log" >&2; return 1
  fi
}
for round in $(seq "$rounds"); do
  run main "$main" "$round"
  run change "$change" "$round"
done
python3 "$here/table.py" "$out" "$rounds" | tee "$out/table.md"
