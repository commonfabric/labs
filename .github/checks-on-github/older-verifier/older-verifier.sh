#!/bin/bash
# Usage: older-verifier.sh OLD ITEM... Lists the plans that the verifier of the
# commit OLD refuses and that of ITEM accepts. An ITEM is `main`, the number of
# a pull request, or a commit. Runs in the checkout, and goes on after a
# refusal.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
older="$1"
shift
cd "$(git rev-parse --show-toplevel)" || exit 1
work="$RUNNER_TEMP/older-verifier"
mkdir -p "$work"
git fetch --quiet --no-tags origin "$older" || exit 1
git fetch --quiet --no-tags origin refs/heads/main || exit 1
main=$(git rev-parse FETCH_HEAD)
git worktree add --quiet --detach "$work/older" "$older" || exit 1
build() { # FOLDER TARGET
  (cd "$1/runtime/core" && CARGO_TARGET_DIR="$2" \
    cargo build --quiet --locked --workspace --bin commonfabric-compiler) &&
    echo "== built $(git -C "$1" log -1 --format='%h %s')"
}
build "$work/older" "$work/target-older" || exit 1
result=0
for item in "$@"; do
  case $item in
    main) ref=$main ;;
    [0-9][0-9][0-9][0-9][0-9]) ref=refs/pull/$item/head ;;
    *) ref=$item ;;
  esac
  # On main, the sources that changed since the older version count.
  git fetch --quiet --no-tags origin "$ref" &&
    git checkout --quiet --force --detach FETCH_HEAD &&
    build . "$work/target-newer" &&
    base=$([ "$item" = main ] && echo "$older" || git merge-base HEAD "$main") &&
    deno run -A --no-check --config deno.jsonc "$here/older_verifier.ts" \
      "$work/target-older/debug/commonfabric-compiler" \
      "$work/target-newer/debug/commonfabric-compiler" \
      "$base" "$work/$item" 2>&1
  code=$?
  echo "== OLDER VERIFIER $older, $item at $(git rev-parse --short=10 HEAD): ends with $code"
  [ $code = 0 ] || result=1
done
exit $result
