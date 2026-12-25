#!/bin/bash
# In a checkout of #11229: a tab that cannot show a reason receives none, and
# the test fails without the part of the server that it is for. Puts the files
# back at the end.
set -u
cd "$(git rev-parse --show-toplevel)/runtime/core" || exit 2
F=(server/src/directory/application/subscription.rs server/src/exec_core/window.rs)
T=a_tab_that_cannot_show_a_reason_receives_none
run() { cargo test --locked -p commonfabric-core-server --test space_admin_wire "$T" 2>&1 | grep -E "^test |^test result|^error|panicked|left:|right:" | cut -c1-600; }
git diff --quiet -- "${F[@]}" || { echo "The files have changes"; exit 2; }
echo "== as it is"; run | tee "$RUNNER_TEMP"/reason-1; grep -q "$T ... ok" "$RUNNER_TEMP"/reason-1 || exit 1
git show 8a398a034e76db752b3314cff2fcd2682b0c198e -- "${F[@]}" > "$RUNNER_TEMP"/reason.patch
git -C "$(git rev-parse --show-toplevel)" apply -R "$RUNNER_TEMP"/reason.patch || { echo "The change cannot be taken back"; exit 2; }
echo "== without the change in the server"; git diff --stat -- "${F[@]}"; run | tee "$RUNNER_TEMP"/reason-2
git checkout -- "${F[@]}"
grep -q "$T ... FAILED" "$RUNNER_TEMP"/reason-2 && echo "== RESULT: the test sees the difference" || { echo "== RESULT: FAULT"; exit 1; }
