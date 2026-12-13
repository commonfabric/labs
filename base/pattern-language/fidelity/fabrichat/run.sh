#!/bin/bash
# Rebuild the compiler, flow kernel, verifier and browser fixture under this experiment.
set -euo pipefail
cd "$(dirname "$0")"
work="$PWD/.work"
core="$PWD/../../../../runtime/core"
mkdir -p "$work/bin"
export CARGO_TARGET_DIR="$work/target" TMPDIR="$work"
deno check --frozen ./*.ts test/compare.ts ./*.tsx probes/*.tsx
if [[ ${1:-} != browser ]]; then
  (
    cd "$core"
    cargo build --locked --offline --release --target wasm32-unknown-unknown -p commonfabric-core-wasm
  )
  deno eval --frozen '
    import {linkTool} from "../../../../runtime/row-client/scripts/native-fixture.ts";
    const base=Deno.cwd();
    await linkTool(base+"/verify.rs",base+"/.work/verify","commonfabric-compiler",
      ["--offline","-p","commonfabric-core-compiler"]);
  '
  deno run -A --frozen test/compare.ts main.tsx portable.tsx open.tsx catalog.tsx pieces.tsx probes/*.tsx ../../survey/fabrichat/main.tsx
  if [[ ${1:-} == compare ]]; then exit 0; fi
else
  shift
fi

deno eval --frozen '
  import {buildFixture,linkTool} from "../../../../runtime/row-client/scripts/native-fixture.ts";
  const base=Deno.cwd();
  await buildFixture(base+"/.work",base+"/../../../../runtime/row-client/demo/fixtures.rs");
  await linkTool(base+"/members.rs",base+"/.work/members","commonfabric-row-server",
    ["--offline","-p","commonfabric-core-server","-p","commonfabric-core-compiler"]);
'

# The stock Wasm packaging step fixes its target directory under runtime/core.
# Supply the raw browser-profile artifact from Cargo's local output instead.
(
  cd "$core"
  cargo rustc --locked --offline --lib -p commonfabric-core-wasm --no-default-features \
    --target-dir "$work/target/browser" --target wasm32-unknown-unknown \
    --profile wasm-release -- -C link-arg=--compress-relocations
)
cat > "$work/bin/bash" <<'SH'
#!/bin/bash
if [[ "$1" == wasm/build-browser.sh && "$#" == 2 ]]; then
  cp "$CARGO_TARGET_DIR/browser/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm" "$2"
else
  exec /bin/bash "$@"
fi
SH
chmod +x "$work/bin/bash"
if [[ $# == 0 ]]; then set -- read pin post react thread offers obliterate lifecycle; fi
for scenario in "$@"; do
  echo "Chrome $scenario"
  PATH="$work/bin:$PATH" CHAT_CASE="$scenario" deno run -A --frozen \
    ../../../../runtime/row-client/integration/fabrichat-browser.ts
done
