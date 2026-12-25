#!/bin/bash
# In a checkout of #11149: the test of a private input passes, and fails when
# the reader of a missing instance is not limited by that input.
set -u
cd "$(git rev-parse --show-toplevel)/runtime/core" || exit 2
A=server/src/directory/application/compose.rs
B=server/src/exec_core/provider.rs
T=a_dropped_export_behind_a_private_input_stays_private
# The program of `server/tests` that has the test.
program() { basename "$(grep -lE "mod instance_bindings" server/tests/*.rs | head -1)" .rs; }
run() { cargo test --locked -p commonfabric-core-server --test "$(program)" "$T" 2>&1 | grep -E "^test |^test result|^error|panicked|Error:"; }
git diff --quiet -- $A $B || { echo "The files have changes"; exit 2; }
echo "== as it is"; run | tee "$RUNNER_TEMP"/known-1; grep -q "$T ... ok" "$RUNNER_TEMP"/known-1 || exit 1
python3 - $A $B <<'P' || exit 2
import sys
p = sys.argv[1]; s = open(p).read()
# The first of the two places is another case, so the last one is changed.
a = "let known = audience.clone();"; assert s.count(a) == 2
at = s.rindex(a)
open(p, "w").write(s[:at] + a.replace("audience", "existence") + s[at + len(a):])
p = sys.argv[2]; s = open(p).read()
start = s.index("diagnostics::unfit(unfit)"); end = s.index("break;", start)
part = s[start:end]; assert part.count(" known,\n") == 1, part
open(p, "w").write(s[:start] + part.replace(" known,\n", " audience.clone(),\n") + s[end:])
P
git diff -- $A $B
echo "== without the limit of the input"; run | tee "$RUNNER_TEMP"/known-2
git checkout -- $A $B
grep -q "$T ... FAILED" "$RUNNER_TEMP"/known-2 && echo "== RESULT: the test sees the difference" || { echo "== RESULT: FAULT"; exit 1; }
