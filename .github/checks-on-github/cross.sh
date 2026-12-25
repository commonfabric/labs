#!/usr/bin/env bash
# Runs browser tests with the page of one commit and the server of another, in
# both directions: cross.sh NEW OLD FILE… (from the repository's root). With
# REPEAT=n, each file runs n times, and also with page and server of NEW. PAIRS
# names the pairs to run instead, each as PAGE/SERVER, such as "new/new new/old".
set -uo pipefail
new=$1 old=$2
shift 2
bins=$RUNNER_TEMP/bins
for commit in "$new" "$old"; do
  git checkout --quiet --force --detach "$commit" || exit 1
  deno run -A --no-check runtime/client/scripts/native-fixture.ts \
    "$bins/$commit" || exit 1
  deno task row-assets --out "$bins/$commit/row-assets" || exit 1
done
code=0
try() { # PAGE SERVER FILE
  git checkout --quiet --force --detach "$1" || exit 1
  # The programs of the server with the page's assets.
  rm -rf "$bins/both" && cp -R "$bins/$2" "$bins/both" || exit 1
  rm -rf "$bins/both/row-assets"
  cp -R "$bins/$1/row-assets" "$bins/both/row-assets" || exit 1
  if CF_TEST_BIN_DIR="$bins/both" timeout 1200 \
    deno test --frozen -A --no-check "$3"; then
    echo "== page ${1:0:10}, server ${2:0:10}: $(basename "$3") passed"
  else
    echo "== page ${1:0:10}, server ${2:0:10}: $(basename "$3") FAILED"
    code=1
  fi
}
for file in "$@"; do
  for ((n = 0; n < ${REPEAT:-1}; n++)); do
    for pair in ${PAIRS:-old/new new/old ${REPEAT:+new/new}}; do
      page=${pair%/*} server=${pair#*/}
      try "${!page}" "${!server}" "$file"
    done
  done
done
exit "$code"
