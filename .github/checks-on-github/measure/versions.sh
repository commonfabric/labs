#!/usr/bin/env bash
# Usage: versions.sh OUT_DIR NAME=COMMIT...
# Measures in turns, on one machine, how long writers wait for the rules of
# other spaces in several versions: ROUNDS rounds with the stores on the disk,
# and as many with the stores in memory. Runs in a checkout with the whole
# history.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
shift
unset CF_SERVER CF_KEY_FILE CF_DEPLOYMENT CF_JOURNAL
export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0
export PROBE_CASE=rules
ulimit -n "$(ulimit -Hn)"
work=$(mktemp -d) names=()
for version in "$@"; do
  name=${version%%=*} commit=${version#*=}
  names+=("$name")
  git worktree add --quiet --detach "$work/$name" "$commit"
  git -C "$work/$name" apply "$here/change.patch"
  sed -i 's/for count in \[0u8, 1, 10, 100\]/for count in [0u8, 1, 100]/' \
    "$work/$name/runtime/core/server/src/directory/routing.rs"
  # Each checkout has its own build folder, because Cargo would take the
  # crates of the first one for the second one.
  (cd "$work/$name/runtime/core" && CARGO_TARGET_DIR="$work/$name/target" \
    cargo test --locked --release -p commonfabric-core-server --lib --no-run \
    --message-format=json-render-diagnostics) > "$work/$name.json"
  program=$(jq -r 'select(.reason == "compiler-artifact" and .executable != null
    and .profile.test and (.target.kind | index("lib"))) | .executable' \
    "$work/$name.json")
  mv "$program" "$work/$name.program"
  rm -rf "$work/$name/target"
  echo "$name: $(git -C "$work/$name" log -1 --format='%h %s') $(sha256sum "$work/$name.program" | cut -c1-16)"
done
[ "$(sha256sum "$work"/*.program | cut -c1-64 | sort -u | wc -l)" = "$#" ] || {
  echo "Two versions are the same program" >&2
  exit 1
}
df -h /tmp /dev/shm
nproc
mkdir -p "$work/disk"
for place in "$work/disk" /dev/shm; do
  for round in $(seq "${ROUNDS:-5}"); do
    for name in "${names[@]}"; do
      log="$out/$(basename "$place")-$name-$round.log"
      (cd "$work/$name/runtime/core/server" &&
        CARGO_MANIFEST_DIR=$PWD TMPDIR=$place timeout 900 \
          "$work/$name.program" --nocapture probe_waiting_time) > "$log" 2>&1 ||
        echo "$(basename "$log") ended with status $?"
    done
  done
  df -h /dev/shm | tail -1
done
python3 "$here/versions.py" "$out" "${names[@]}"
