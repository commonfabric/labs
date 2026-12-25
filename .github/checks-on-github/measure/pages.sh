#!/usr/bin/env bash
# Usage: pages.sh COMMIT MAIN (in runtime/core, with COMMIT checked out)
# Measures pages with references to rows of a long list, in COMMIT and in the
# commit MAIN with the test file of COMMIT, each twice and in turns. The longest
# list comes first.
set -uo pipefail
commit=$1
base=$2
file=runtime/core/server/tests/engine_verb_routing.rs
root=$(git rev-parse --show-toplevel)
main=$RUNNER_TEMP/main
git worktree add --quiet --detach "$main" "$base" || exit 1
git show "$commit:$file" > "$main/$file"
for side in "$root" "$main"; do
  python3 -I - "$side/$file" <<'P' || exit 1
import sys
path = sys.argv[1]
text = open(path).read()
sizes = "for rows in [100, 2_000, 10_000] {"
assert text.count(sizes) == 1
open(path, "w").write(text.replace(sizes, """let sizes = std::env::var("MEASURE_ROWS").unwrap();
    for rows in sizes.split(' ').map(|n| n.parse::<u32>().unwrap()) {"""))
P
done
echo "== change: $(git log -1 --format='%h %s')"
echo "== main: $(git -C "$main" log -1 --format='%h %s')"

# Each checkout has a build folder of its own. In a common one, cargo takes the
# crates of the first checkout for those of the second.
build() { # CHECKOUT ; prints the path of the test program
  (cd "$1/runtime/core" && CARGO_TARGET_DIR=$PWD/target cargo test --release --locked \
    -p commonfabric-core-server --test engine_verb_routing --no-run \
    --message-format=json-render-diagnostics) |
    jq -r 'select(.reason == "compiler-artifact" and .executable != null
      and .target.name == "engine_verb_routing") | .executable'
}
change_program=$(build "$root")
[ -x "$change_program" ] || { echo "== The change does not compile"; exit 1; }
main_program=$(build "$main")
[ -x "$main_program" ] || echo "== The test file does not compile on main"

[ "$change_program" != "$main_program" ] || { echo "== Both are one program"; exit 1; }

code=0
measure() { # NAME CHECKOUT PROGRAM MEASURE_REMOVED ROUND ROWS
  [ -x "$3" ] || return 0
  echo "== $1 $(git -C "$2" rev-parse --short=10 HEAD), program $(sha256sum "$3" | cut -c1-16), run $5 with $6 rows, load before it: $(cut -d' ' -f1-3 /proc/loadavg)"
  (cd "$2/runtime/core/server" && CARGO_MANIFEST_DIR=$PWD MEASURE_REMOVED=$4 MEASURE_ROWS=$6 \
    timeout 1500 "$3" --exact --nocapture measure_pages_with_references) ||
    { echo "== $1, run $5 failed with status $?"; code=1; }
}
for rows in 10000 "100 2000"; do
  measure change "$root" "$change_program" 1 1 "$rows"
  measure main "$main" "$main_program" 0 1 "$rows"
  measure change "$root" "$change_program" 1 2 "$rows"
  measure main "$main" "$main_program" 0 2 "$rows"
done
exit $code
