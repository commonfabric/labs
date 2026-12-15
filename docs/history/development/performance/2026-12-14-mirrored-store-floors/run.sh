#!/bin/bash
# run.sh BINARY WORK MESSAGES BODY_BYTES
#
# Runs fill, read, and write for one size, each in a process of its own, and
# prints the program's lines. After each mode it prints one line with the
# mode's wall time and the machine's load averages.
set -u
binary=$1
work=$2
messages=$3
body=$4
rm -rf "$work"
for mode in fill read write; do
  start=$(date +%s)
  "$binary" "$mode" --work "$work" --messages "$messages" --body-bytes "$body" ||
    echo "{\"figure\":\"error\",\"mode\":\"$mode\"}"
  seconds=$(($(date +%s) - start))
  echo "{\"figure\":\"mode.seconds\",\"mode\":\"$mode\",\"seconds\":$seconds,\"load\":\"$(sysctl -n vm.loadavg)\"}"
done
rm -rf "$work"
