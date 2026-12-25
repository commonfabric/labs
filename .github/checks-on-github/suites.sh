#!/bin/bash
# Usage: suites.sh MAIN NAME... Runs every test of the Rust libraries and of
# the integration tests NAME, also those that the continuous integration of the
# pull request runs. `exec/tests` stands for all integration tests of `exec`.
# Tests that fail run once more on the commit MAIN. Runs in the checkout.
set -uo pipefail
main="$1"
shift
work="$(mktemp -d)"
report() { tee -a "$GITHUB_STEP_SUMMARY"; }

# Prints a line for each program with its result, and then what failed.
results() {
  echo '```text'
  awk '/^ +Running /{ program = $NF; gsub(/.*\/|\)/, "", program) }
    /^test result: /{ print program ": " $0 }' "$1"
  grep -E '^test .* FAILED$|^error' "$1" | sort -u
  echo '```'
}

targets=(--lib)
for name in "$@"; do
  if [ "$name" = exec/tests ]; then
    for file in runtime/core/exec/tests/*.rs; do
      targets+=(--test "$(basename "$file" .rs)")
    done
  else targets+=(--test "$name"); fi
done
(cd runtime/core && cargo test --locked --workspace --no-fail-fast "${targets[@]}") 2>&1 |
  tee "$work/tests.txt"
code=${PIPESTATUS[0]}
{
  echo "### Complete Rust suites"
  echo
  # shellcheck disable=SC2016
  printf 'Exit code %s of `cargo test --locked --workspace --no-fail-fast %s`.\n\n' \
    "$code" "${targets[*]}"
  results "$work/tests.txt"
} | report

mapfile -t failed < <(sed -nE 's/^test (.*) \.\.\. FAILED$/\1/p' "$work/tests.txt" | sort -u)
# Cargo ends with the options that select each failed program.
mapfile -t programs < <(sed -nE 's/^ +`-p [^ ]+ (--lib|--test [^ `]+)`$/\1/p' "$work/tests.txt" |
  sort -u | tr ' ' '\n')
if [ "${#failed[@]}" -gt 0 ] && [ "${#programs[@]}" -gt 0 ]; then
  git worktree add --quiet --detach "$work/main" "$main"
  # Two checkouts must not share the folder of a build.
  export CARGO_TARGET_DIR="$work/target"
  (cd "$work/main/runtime/core" && cargo test --locked --workspace --no-fail-fast \
    "${programs[@]}" -- --exact "${failed[@]}") 2>&1 | tee "$work/main.txt"
  {
    echo "### The failed tests on main \`$main\`"
    echo
    results "$work/main.txt" | grep -v ' 0 passed; 0 failed'
  } | report
fi
exit "$code"
