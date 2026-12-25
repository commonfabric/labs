#!/bin/bash
# Runs every test of the Rust libraries, of `exec`, and of the server's
# `space_admin_wire` and `peer_protocol`, also those that the continuous
# integration of the pull request runs. Runs in the checkout.
set -uo pipefail
cd runtime/core || exit 1
targets=(--lib --test space_admin_wire --test peer_protocol)
for file in exec/tests/*.rs; do
  targets+=(--test "$(basename "$file" .rs)")
done
output="$(mktemp)"
cargo test --locked --workspace --no-fail-fast "${targets[@]}" 2>&1 | tee "$output"
code=${PIPESTATUS[0]}
{
  echo "### Complete Rust suites"
  echo
  # shellcheck disable=SC2016
  printf 'Exit code %s of `cargo test --locked --workspace --no-fail-fast %s`.\n\n' \
    "$code" "${targets[*]}"
  echo '```text'
  # One line for each program: its name and its result. Then what failed.
  awk '/^ +Running /{ program = $NF; gsub(/.*\/|\)/, "", program) } /^test result: /{ print program ": " $0 }' "$output"
  grep -E '^test .* FAILED$|^error' "$output" | sort -u
  echo '```'
} | tee -a "$GITHUB_STEP_SUMMARY"
exit "$code"
