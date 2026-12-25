#!/usr/bin/env bash
# Usage: rounds-of.sh MAIN_COMMIT NAME=COMMIT... (in a checkout of a commit that
# has runtime/core/measure-rounds.py). Measures rounds of events in each commit
# and in main, in turns, twice, on this machine.
set -uo pipefail
root=$(git rev-parse --show-toplevel)
test=measure_events_after_a_change_in_another_space
work=$(mktemp -d)
main=$1
shift
names=() programs=()
for version in "$@" "main=$main"; do
  name=${version%%=*} commit=${version#*=}
  git fetch -q --no-tags origin "$commit" || exit 1
  git worktree add --quiet --detach "$work/$name" "$commit" || exit 1
  # The script puts the measuring test into main, which does not have it.
  [ "$name" != main ] ||
    (cd "$work/$name/runtime/core" && python3 -I "$root/runtime/core/measure-rounds.py") || exit 1
  # Each checkout has a build folder of its own. In a common one, cargo takes
  # the crates of the first checkout for those of the second.
  program=$(cd "$work/$name/runtime/core" && CARGO_PROFILE_RELEASE_DEBUG=0 \
    CARGO_TARGET_DIR="$work/$name-target" cargo test --release --locked \
    -p commonfabric-core-server --lib --no-run \
    --message-format=json-render-diagnostics |
    jq -r 'select(.reason == "compiler-artifact" and .executable != null
      and .profile.test and (.target.kind | index("lib"))) | .executable')
  [ -x "$program" ] || { echo "== $name does not compile"; exit 1; }
  cp "$program" "$work/$name.program"
  rm -rf "$work/$name-target"
  names+=("$name") programs+=("$(sha256sum "$work/$name.program" | cut -c1-16)")
  echo "== $name: $(git -C "$work/$name" log -1 --format='%h %s'), program ${programs[-1]}"
done
[ "$(printf '%s\n' "${programs[@]}" | sort -u | wc -l)" = "${#programs[@]}" ] ||
  { echo "== Two versions are one program"; exit 1; }
echo "== processors: $(nproc)"
code=0
for round in 1 2; do
  for name in "${names[@]}"; do
    echo "== $name, round $round, load before it: $(cut -d' ' -f1-3 /proc/loadavg)"
    (cd "$work/$name/runtime/core/server" && CARGO_MANIFEST_DIR=$PWD \
      timeout 900 "$work/$name.program" --nocapture "$test") ||
      { echo "== $name, round $round failed"; code=1; }
  done
done
exit $code
