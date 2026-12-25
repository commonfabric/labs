#!/bin/bash
# Usage: sizes.sh MAIN NAME:COMMIT... Builds the browser module of MAIN and of
# each COMMIT joined with MAIN, as a publication builds it, and prints the
# sizes. A commit whose files under runtime/core conflict is left out. The
# module of MAIN with the names of its functions is in $RUNNER_TEMP/out.
set -euo pipefail
main="$1"
shift
cd "$(git rev-parse --show-toplevel)"
export CARGO_TARGET_DIR="$RUNNER_TEMP/sizes-target"
mkdir -p "$RUNNER_TEMP/out"
npm ci --ignore-scripts --prefix .github/row-binaryen
cp -R .github/row-binaryen "$RUNNER_TEMP/binaryen"
export PATH="$RUNNER_TEMP/binaryen/node_modules/.bin:$PATH"
command -v wasm-opt python3
git config user.name checks
git config user.email checks@localhost
git config maintenance.auto false
git fetch --quiet --no-tags origin "$main"

build() {
  runtime/core/wasm/build-browser.sh "$RUNNER_TEMP/$1.wasm" > "$RUNNER_TEMP/$1.txt" 2>&1 ||
    { tail -40 "$RUNNER_TEMP/$1.txt"; echo "== $1 $2: DOES NOT BUILD"; return 1; }
  grep -q "wasm-opt dedup" "$RUNNER_TEMP/$1.txt" ||
    { echo "== $1 $2: NOT MEASURED, wasm-opt did not run"; return 1; }
  echo "== $1 $2 tree $(git rev-parse 'HEAD^{tree}')"
  grep "Browser Wasm" "$RUNNER_TEMP/$1.txt"
}

result=0
git checkout -q --force --detach "$main"
build main "$main" || exit 1
for item in "$@"; do
  name=${item%%:*} commit=${item#*:}
  git checkout -q --force --detach "$main"
  git fetch --quiet --no-tags origin "$commit" || { result=1; continue; }
  conflicts=$(git merge-tree --write-tree --name-only --no-messages HEAD "$commit" | tail -n +2) || true
  if grep "^runtime/core/" <<< "$conflicts"; then
    echo "== $name $commit: CONFLICT IN CORE"
    result=1
    continue
  fi
  if ! git merge --quiet --no-edit -X ours "$commit" > /dev/null; then
    git diff --name-only --diff-filter=U | while read -r path; do
      git checkout --ours -- "$path" 2> /dev/null || git rm -q --cached "$path"
    done
    git add -A
    git commit --quiet --no-edit
  fi
  [ -z "$conflicts" ] || echo "$name takes the files of main for: $(tr '\n' ' ' <<< "$conflicts")"
  build "$name" "$commit" || result=1
done

# Wasm-opt keeps the names with -g, and the last stage would drop them.
git checkout -q --force --detach "$main"
sed -i 's/wasm-opt --mvp-features/wasm-opt -g --mvp-features/; s/command -v python3/false/' \
  runtime/core/wasm/build-browser.sh
CARGO_PROFILE_WASM_RELEASE_STRIP=debuginfo build main-names "$main" || result=1
cp "$RUNNER_TEMP/main-names.wasm" "$RUNNER_TEMP/out/main-names-after-wasm-opt.wasm"
exit $result
