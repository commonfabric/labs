#!/bin/bash
# In a checkout of #11229: a tab that cannot show a reason receives none, and
# the test fails without the two parts of the server that it is for. Puts the
# file back at the end.
set -u
cd "$(git rev-parse --show-toplevel)/runtime/core" || exit 2
F=server/src/directory/application/subscription.rs
T=a_tab_that_cannot_show_a_reason_receives_none
run() { cargo test --locked -p commonfabric-core-server --test space_admin_wire "$T" 2>&1 | grep -E "^test |^test result|^error|panicked|left:|right:" | cut -c1-600; }
git diff --quiet -- "$F" || { echo "The file has changes"; exit 2; }
echo "== as it is"; run | tee "$RUNNER_TEMP"/reason-1; grep -q "$T ... ok" "$RUNNER_TEMP"/reason-1 || exit 1
python3 - "$F" <<'P' || { echo "The change cannot be taken back"; exit 2; }
import re, sys
p = sys.argv[1]
s = open(p).read()
s, a = re.subn(r"if !peer\.verified\.list_reason && views::has_reason\(image\) \{\s*return false;\s*\}", "", s)
s, b = re.subn(r"list_reason: peer\.verified\.list_reason,", "list_reason: true,", s)
if (a, b) != (1, 1):
    sys.exit(f"found {a} and {b} places")
open(p, "w").write(s)
P
echo "== without the change in the server"; git diff -- "$F"; run | tee "$RUNNER_TEMP"/reason-2
git checkout -- "$F"
grep -q "$T ... FAILED" "$RUNNER_TEMP"/reason-2 && echo "== RESULT: the test sees the difference" || { echo "== RESULT: FAULT"; exit 1; }
