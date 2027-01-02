#!/usr/bin/env bash
# Links the browser module for `build-browser.sh`. Rust exports every C function
# that a library offers, and the linker keeps what an export uses. This script
# leaves out the exports that no page calls.
set -euo pipefail

host=$(rustc -vV | sed -n 's/^host: //p')
args=()
while [[ $# != 0 ]]; do
  if [[ $1 == --export ]]; then
    case $2 in
    alloc | dealloc | deliver | guest_can_write | install | reset | submit | tick | unsubscribe)
      args+=("$1" "$2") ;;
    esac
    shift
  else
    args+=("$1")
  fi
  shift
done
exec "$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld" "${args[@]}"
