#!/usr/bin/env bash
# Usage: instances.sh (in runtime/core). Prints the time of a press while many
# pages are open that show other instances.
set -uo pipefail
program=$(cargo test --release --locked -p commonfabric-core-server --test space_admin_wire --no-run \
  --message-format=json-render-diagnostics |
  jq -r 'select(.reason == "compiler-artifact" and .executable != null
    and .target.name == "space_admin_wire") | .executable')
[ -x "$program" ] || { echo "It does not compile"; exit 1; }
cd server || exit 1; export CARGO_MANIFEST_DIR=$PWD
nproc; git log -1 --format='%h %s'
for rows in 2000 10000; do
  for added in 0 1; do
    for pages in 5 50; do
      PROFILE_ROWS=$rows PROFILE_ADDED=$added PROFILE_PAGES=$pages timeout 600 "$program" \
        --exact --ignored --nocapture pages_with_instances::profile_pages_with_instances > log 2>&1
      code=$?; grep RESULT log || { echo "exit $code"; tail -20 log; }
    done
  done
done
