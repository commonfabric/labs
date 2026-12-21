#!/bin/bash
# Loads the pinned document in macOS WebKit with a test transport.
set -euo pipefail
cd "$(dirname "$0")"
export OUT=$(mktemp -d)
trap 'rm -r "$OUT"' EXIT
SWIFT_PIN="$OUT/Pin.swift" bash build.sh
swiftc -parse-as-library ../swift/WebView.swift Verify.swift "$OUT/Pin.swift" -o "$OUT/verify"
deno eval --frozen 'import {button} from "./fixture.ts"; console.log(button(true))' > "$OUT/button"
"$OUT/verify" "$OUT/button"
if [[ -n "${1:-}" ]]; then "$OUT/verify" "$1" --board; fi
