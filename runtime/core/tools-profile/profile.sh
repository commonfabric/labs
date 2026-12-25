#!/usr/bin/env bash
# Usage: profile.sh (in runtime/core). Needs Linux, perf and sudo.
# Prints the time of a press with many open pages, and where it goes.
set -uo pipefail
out=${1:-$PWD/profile}; mkdir -p "$out"
if ! perf --version >/dev/null 2>&1; then
  sudo apt-get update -qq
  sudo apt-get install -y -qq linux-tools-common "linux-tools-$(uname -r)" || exit 1
fi
sudo sysctl -q kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0
export RUSTFLAGS="-C force-frame-pointers=yes" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only
build() {
  cargo test --release --locked -p commonfabric-core-server --test "$1" --no-run \
    --message-format=json-render-diagnostics |
    jq -r --arg name "$1" 'select(.reason == "compiler-artifact" and .executable != null
      and .target.name == $name) | .executable'
}
root=$(build engine_verb_routing); added=$(build space_admin_wire)
[ -x "$root" ] && [ -x "$added" ] || { echo "It does not compile"; exit 1; }
cd server || exit 1; export CARGO_MANIFEST_DIR=$PWD
nproc
run() { # NAME PROGRAM TEST PROFILED
  local log=$out/$1.log
  timeout 900 "$2" --exact --ignored --nocapture "$3" > "$log" 2>&1 &
  local program=$! pid
  for phase in other editLink; do
    until grep -q "PHASE $phase" "$log" || ! kill -0 $program 2>/dev/null; do sleep 0.2; done
    pid=$(pgrep -f -n -- "--nocapture $3")
    if [ "$4" = 1 ]; then
      sleep 2
      perf record -q -e cpu-clock -F 499 -g -p "$pid" -o "$out/$1-$phase.perf" -- sleep 12 2>> "$log"
    fi
  done
  wait $program; echo "== $1: exit $?"; grep RESULT "$log" || tail -20 "$log"
  [ "$4" = 1 ] || return 0
  for phase in other editLink; do
    echo "== $1 $phase, share of the time with everything that it calls"
    perf report -i "$out/$1-$phase.perf" --no-demangle --children -g none --percent-limit 2 --stdio 2>/dev/null |
      rustfilt 2>/dev/null | grep -v '^#' | grep -v '^$' | cut -c1-200 | head -90
    echo "== $1 $phase, own time"
    perf report -i "$out/$1-$phase.perf" --no-children -g none --percent-limit 0.7 --stdio 2>/dev/null |
      rustfilt 2>/dev/null | grep -v '^#' | grep -v '^$' | cut -c1-200 | head -50
  done
}
command -v rustfilt >/dev/null || cargo install --quiet --locked rustfilt
export PROFILE_ROWS=10000 PROFILE_PAGES=50
run root-10000 "$root" profile_root_pages 1
run added-10000 "$added" instance_bindings::profile_added_pages 1
export PROFILE_ONE_PERSON=1
run root-one-person "$root" profile_root_pages 0
run added-one-person "$added" instance_bindings::profile_added_pages 0
unset PROFILE_ONE_PERSON
for rows in 100 2000; do
  export PROFILE_ROWS=$rows
  run root-$rows "$root" profile_root_pages 0
  run added-$rows "$added" instance_bindings::profile_added_pages 0
done
export PROFILE_ROWS=10000 PROFILE_PAGES=5
run root-5-pages "$root" profile_root_pages 0
run added-5-pages "$added" instance_bindings::profile_added_pages 0
