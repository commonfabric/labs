#!/usr/bin/env bash
# The laundry room as one line of text.
#
#   laundry.sh          print the line once
#   laundry.sh watch    keep the line on the screen and up to date
#   laundry.sh done     free the machine after today's wash
#
# LAUNDRY_LINE is the address of the installed `lena/main.tsx`. The key, server
# and journal come from the environment of `cf`, which has to be on the path
# or named in CF. The script needs jq.
set -euo pipefail

cf="${CF:-cf}"
text='.edits[]? | select(.op == "update") | .fields[]'

case "${1:-}" in
  "")
    "$cf" read "$LAUNDRY_LINE/line" | jq -r "$text"
    ;;
  watch)
    "$cf" follow "$LAUNDRY_LINE/line" | jq --unbuffered -r "$text" |
      while IFS= read -r line; do printf '\r\033[K%s' "$line"; done
    ;;
  done)
    "$cf" call "$LAUNDRY_LINE/done" '{}' |
      jq -r 'if .status == "committed" then "Washer freed."
        else (.detail.Handler? // null | implode?) // .status end'
    ;;
  *)
    sed -n '4,6s/^# *//p' "$0" >&2
    exit 2
    ;;
esac
