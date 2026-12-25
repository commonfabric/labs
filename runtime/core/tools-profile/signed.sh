#!/usr/bin/env bash
# Usage: signed.sh (in runtime/core). Prints the time of a signed press.
set -uo pipefail
for test in "engine_verb_routing time_signed_presses_on_a_root_page" \
  "space_admin_wire instance_bindings::time_signed_presses_on_an_added_page"; do
  read -r file name <<< "$test"
  for _ in 1 2; do
    cargo test --release --locked -p commonfabric-core-server --test "$file" -- \
      --exact --ignored --nocapture "$name" || exit 1
  done
done
