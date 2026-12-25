#!/usr/bin/env bash
# Usage: rounds.sh (in runtime/core of a commit that has measure-rounds.py)
# Measures rounds of events in this commit and in main, each twice.
set -uo pipefail
root=$(git rev-parse --show-toplevel)
main=$RUNNER_TEMP/main
name=measure_events_after_a_change_in_another_space
git worktree add --quiet --detach "$main" origin/main || exit 1
(cd "$main/runtime/core" && python3 -I "$root/runtime/core/measure-rounds.py") || exit 1
echo "== change: $(git log -1 --format='%h %s')"
echo "== main: $(git -C "$main" log -1 --format='%h %s')"

# Each checkout has a build folder of its own. In a common one, cargo takes the
# crates of the first checkout for those of the second.
build() { # CHECKOUT ; prints the path of the test program
  (cd "$1/runtime/core" && CARGO_TARGET_DIR=$PWD/target cargo test --release --locked \
    -p commonfabric-core-server --lib --no-run \
    --message-format=json-render-diagnostics) |
    jq -r 'select(.reason == "compiler-artifact" and .executable != null
      and .profile.test and (.target.kind | index("lib"))) | .executable'
}
change_program=$(build "$root")
[ -x "$change_program" ] || { echo "== The change does not compile"; exit 1; }
main_program=$(build "$main")
[ -x "$main_program" ] || echo "== The test does not compile on main"

[ "$change_program" != "$main_program" ] || { echo "== Both are one program"; exit 1; }

code=0
measure() { # NAME CHECKOUT PROGRAM ROUND
  [ -x "$3" ] || return 0
  echo "== $1 $(git -C "$2" rev-parse --short=10 HEAD), program $(sha256sum "$3" | cut -c1-16), run $4, load before it: $(cut -d' ' -f1-3 /proc/loadavg)"
  (cd "$2/runtime/core/server" && CARGO_MANIFEST_DIR=$PWD \
    timeout 1500 "$3" --nocapture "$name") ||
    { echo "== $1, run $4 failed"; code=1; }
}
measure change "$root" "$change_program" 1
measure main "$main" "$main_program" 1
measure main "$main" "$main_program" 2
measure change "$root" "$change_program" 2
exit $code
