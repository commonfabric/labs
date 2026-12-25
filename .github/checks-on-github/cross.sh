#!/usr/bin/env bash
# Runs browser tests with the page of one commit and the server of another, in
# both directions: cross.sh NEW OLD FILE… (from the repository's root)
set -uo pipefail
new=$1 old=$2
shift 2
bins=$RUNNER_TEMP/bins
for commit in "$new" "$old"; do
  git checkout --quiet --force --detach "$commit" || exit 1
  (cd runtime/core && cargo build --locked --bins) || exit 1
  mkdir -p "$bins/$commit"
  find runtime/core/target/debug -maxdepth 1 -type f -perm -u+x \
    -exec cp {} "$bins/$commit/" \;
done
code=0
try() { # PAGE SERVER FILE
  git checkout --quiet --force --detach "$1" || exit 1
  if CF_TEST_BIN_DIR="$bins/$2" timeout 1200 \
    deno test --frozen -A --no-check "$3"; then
    echo "== page ${1:0:10}, server ${2:0:10}: $(basename "$3") passed"
  else
    echo "== page ${1:0:10}, server ${2:0:10}: $(basename "$3") FAILED"
    code=1
  fi
}
for file in "$@"; do
  try "$old" "$new" "$file"
  try "$new" "$old" "$file"
done
exit "$code"
