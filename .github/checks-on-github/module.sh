#!/bin/bash
# Builds the browser module as compiled-row-publish.yml does, runs that
# workflow's step for the files with and without the names, and on Linux
# compares the size with the one of the commit BASE.
failed=0
result() { echo "== RESULT $1 ends with $2"; [ "$2" = 0 ] || failed=1; }

step=$RUNNER_TEMP/step.sh
ruby -ryaml -e '
  text = File.read(".github/workflows/compiled-row-publish.yml")
  steps = YAML.load(text, aliases: true)["jobs"]["build"]["steps"]
  puts steps.find { |s| s["name"].to_s.end_with?("Record the binary and its source") }["run"]
' > "$step" || exit 1
grep -q wasm.names "$step" || { echo "The step does not copy the names"; exit 1; }

show() {
  echo "== files of $1"
  ls -l "$RUNNER_TEMP/publication"
  head -n 2 "$2.names"
  wc -l "$2.names"
  shasum -a 256 "$2" "$2.names"
}
record() {
  rm -rf "$RUNNER_TEMP/publication"
  bash -e "$step"
  result "$1" $?
}

module=runtime/core/target/browser/commonfabric_core_wasm.wasm
deno task row-assets
result row-assets $?
mkdir -p runtime/core/target/release
: > runtime/core/target/release/cf
record "the step with names"
show "$(uname -s)" "$module"
mv "$module.names" "$RUNNER_TEMP/kept.names"
record "the step without names"
ls -l "$RUNNER_TEMP/publication"
mv "$RUNNER_TEMP/kept.names" "$module.names"
[ "$(uname -s)" = Linux ] || exit $failed

(
  export CARGO_TARGET_DIR=$RUNNER_TEMP/other-target
  before=$(stat -c %Y "$module")
  deno task row-assets
  result "row-assets with another folder" $?
  find "$RUNNER_TEMP/other-target" runtime/core/target/browser -maxdepth 2 \
    -name 'commonfabric_core_wasm*' -exec ls -l {} +
  echo "the module in runtime/core/target changed: $before $(stat -c %Y "$module")"
  rm -rf "$RUNNER_TEMP/publication"
  bash -e "$step"
  echo "== the step with another folder ends with $?"
  for file in "$module" "$RUNNER_TEMP/other-target/browser/commonfabric_core_wasm.wasm"; do
    [ -f "$file" ] && show "$file" "$file"
  done
  exit $failed
) || failed=1

cd runtime/core || exit 1
python3 -B -m unittest wasm/test_layout.py wasm/test_panics.py
result unittest $?
budget() {
  echo "== budget of $1"
  bash wasm/check-browser-budget.sh 2>&1
  result "budget of $1" $?
}
budget head
git fetch -q --no-tags origin "$BASE" && git checkout -qf --detach "$BASE" && budget base
exit $failed
