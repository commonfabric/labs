#!/bin/bash
# Usage: clippy.sh MAIN. Runs in the checked out tree. Runs the Clippy commands
# of runtime/core/README.md if the change edits Rust, and those for the browser
# module if it edits a crate that the module is made of. Reports each result.
set -uo pipefail
main="$1"
changed=$(git diff --name-only "$main" HEAD -- runtime/core | grep -E '\.rs$|Cargo\.(toml|lock)$')
report() { printf '%s\n' "$@" >> "$GITHUB_STEP_SUMMARY"; }
report "### Clippy" ""
if [ -z "$changed" ]; then
  report "Did not run: the change edits no Rust." ""
  exit 0
fi
cd runtime/core || exit 1
failed=0
run() {
  local log="$RUNNER_TEMP/clippy.log"
  echo "cargo clippy $*"
  if cargo clippy "$@" 2>&1 | tee "$log"; then
    report "- Passed: \`cargo clippy $*\`"
  else
    failed=1
    report "- **Failed**: \`cargo clippy $*\`" "" '```text'
    grep -E -A6 '^(error|warning)' "$log" | head -80 >> "$GITHUB_STEP_SUMMARY"
    report '```' ""
  fi
}
run --locked --workspace --all-targets -- -D warnings
if grep -qE '^runtime/core/(exec|abi)/' <<< "$changed"; then
  wasm=(--target wasm32-unknown-unknown --all-targets -- -D warnings)
  run --locked --workspace "${wasm[@]}"
  run --locked --package commonfabric-core-abi --no-default-features "${wasm[@]}"
fi
report ""
exit $failed
