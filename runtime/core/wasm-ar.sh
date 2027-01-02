#!/bin/sh
# Adds WebAssembly object files to a static library, as `ar cq` does. The `ar` of
# macOS accepts such files and writes an empty library. Cargo passes this script
# to the `cc` crate for the browser target (.cargo/config.toml).
set -eu

case "$1" in
# The linker finds the symbols without an index.
s*) exit 0 ;;
esac
library=$2
shift 2

# Each object follows a header of 60 characters and starts at an even offset.
# Where it starts serves as its name, so that no two have the same.
[ -e "$library" ] || printf '!<arch>\n' >"$library"
for object in "$@"; do
  start=$(wc -c <"$library")
  size=$(wc -c <"$object")
  {
    printf '%-16s%-12d%-6d%-6d%-8s%-10d`\n' "$((start)).o/" 0 0 0 644 "$size"
    cat "$object"
    if [ $((size % 2)) -ne 0 ]; then printf '\n'; fi
  } >>"$library"
done
