#!/bin/bash
set -eu
cd "$(dirname "$0")"
mkdir -p presentation control card
for pair in Topics:presentation Light:control Card:card; do
  file="authored/${pair%:*}.tsx"
  out="${pair#*:}/main.tsx"
  deno run --frozen --allow-env --allow-read --allow-write lower.ts "$file" "$out"
  deno fmt --no-config "$out"
done
