#!/bin/bash
# In a checkout of #11186: the test of a later change passes, and fails without
# the part of the code that it is for. Puts the file back at the end.
set -u
cd "$(git rev-parse --show-toplevel)/runtime/core" || exit 2
F=server/src/directory/application/event/issues.rs
T=a_later_change_can_take_an_event_that_waits_for_a_home
run() { cargo test --locked -p commonfabric-core-server --lib "$T" 2>&1 | grep -E "^test |^test result|^error|panicked|Error:"; }
git diff --quiet -- $F || { echo "$F has changes"; exit 2; }
echo "== as it is"; run | tee "$RUNNER_TEMP"/later-1; grep -q "$T ... ok" "$RUNNER_TEMP"/later-1 || exit 1
python3 - $F <<'P' || exit 2
import sys
p = sys.argv[1]; s = open(p).read()
a = "        directory.catalog.superseded(cause)\n"
assert s.count(a) == 1
open(p, "w").write(s.replace(a, "        let _ = (directory, cause);\n        Ok(false)\n"))
P
echo "== where an earlier change goes on waiting too"; run | tee "$RUNNER_TEMP"/later-2
git checkout -- $F
grep -q "$T ... FAILED" "$RUNNER_TEMP"/later-2 && echo "== RESULT: the test sees the difference" || { echo "== RESULT: FAULT"; exit 1; }
