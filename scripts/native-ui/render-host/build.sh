#!/bin/bash
# Builds the standalone render host in the application's asset directory.
set -euo pipefail
out=${OUT:?Set OUT to the application asset directory}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/../../.."
deno run --frozen --allow-run=deno --allow-write="$out" \
  scripts/native-ui/render-host/build.ts "$out"
if [[ -n "${SWIFT_PIN:-}" ]]; then
  hash=$(cat "$out/render.sha256")
  [[ $hash =~ ^[a-f0-9]{64}$ ]]
  printf 'enum FabricRenderAsset { static let sha256 = "%s" }\n' "$hash" > "$SWIFT_PIN"
fi
