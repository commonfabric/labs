#!/bin/bash
set -eu
cd "$(dirname "$0")"
mkdir -p presentation control
for pair in Topics:presentation Light:control; do
  file="authored/${pair%:*}.tsx"
  out="${pair#*:}/main.tsx"
  deno run --frozen --allow-env --allow-read --allow-write lower.ts "$file" "$out"
  deno fmt --no-config "$out"
done
