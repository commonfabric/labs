#!/usr/bin/env bash
# Usage: linked-notes.sh SCRIPT_COMMIT NAME=COMMIT... Builds a release `cf` of
# each commit and measures them in turns on one machine with the script
# measure-linked-notes.py of SCRIPT_COMMIT. Runs in a checkout.
set -euo pipefail
script=$1
shift
unset CF_SERVER CF_KEY_FILE CF_DEPLOYMENT CF_JOURNAL
export CARGO_TERM_COLOR=never CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0
work=$(mktemp -d) builds=()
git fetch -q --no-tags origin "$script"
git show "$script:measure-linked-notes.py" > "$work/measure.py"
for version in "$@"; do
  name=${version%%=*} commit=${version#*=}
  git fetch -q --no-tags origin "$commit"
  git worktree add --quiet --detach "$work/$name" "$commit"
  # Each checkout has its own build folder, because Cargo would take the
  # crates of the first one for the second one.
  (cd "$work/$name/runtime/core" && CARGO_TARGET_DIR="$work/$name/target" \
    cargo build --locked --release -p commonfabric-core-cf --bin cf)
  mv "$work/$name/target/release/cf" "$work/$name.cf"
  rm -rf "$work/$name/target"
  builds+=("$name=$work/$name.cf")
  echo "$name: $(git -C "$work/$name" log -1 --format='%h %s') $(sha256sum "$work/$name.cf" | cut -c1-16)"
done
[ "$(sha256sum "$work"/*.cf | cut -c1-64 | sort -u | wc -l)" = "$#" ] || {
  echo "Two versions are the same program" >&2
  exit 1
}
nproc
bad=0
[ -n "${ONLY:-}" ] && CASES=("$ONLY") || CASES=("4 6 8 10" ring spaces)
for ((round = 1; round <= ${ROUNDS:-1}; round++)); do
for cases in "${CASES[@]}"; do
  echo "== $cases, round $round, load $(cut -d' ' -f1-3 /proc/loadavg)"
  # shellcheck disable=SC2086
  timeout 1800 python3 -I "$work/measure.py" "$work/run-$round-${cases// /-}" "${builds[@]}" $cases || {
    echo "== ended with status $?"
    bad=1
  }
done
done
exit $bad
