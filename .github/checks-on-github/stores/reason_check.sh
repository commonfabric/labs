#!/bin/bash
# In a checkout of #11229: a tab that cannot show a reason receives none, and
# the test fails without the two parts of the server that it is for. The order
# of the tabs follows random session numbers, so each case runs REPEAT times
# (10) and the number of failures is printed. Puts the file back at the end.
set -u
cd "$(git rev-parse --show-toplevel)/runtime/core" || exit 2
F=server/src/directory/application/subscription.rs
T=a_tab_that_cannot_show_a_reason_receives_none
N=${REPEAT:-10}
run() {
  bad=0
  for i in $(seq "$N"); do
    out=$(cargo test --locked -p commonfabric-core-server --test space_admin_wire "$T" 2>&1)
    grep -E "^error|panicked|left:|right:" <<<"$out" | cut -c1-600
    if grep -q "$T ... ok" <<<"$out"; then echo "$i ok"
    elif grep -q "$T ... FAILED" <<<"$out"; then echo "$i FAILED"; bad=$((bad + 1))
    else echo "$i did not run"; exit 2; fi
  done
}
git diff --quiet -- "$F" || { echo "The file has changes"; exit 2; }
echo "== as it is"; run; with=$bad; echo "== as it is: $with of $N failed"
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
echo "== without the change in the server"; git diff -- "$F"; run; without=$bad
git checkout -- "$F"
echo "== RESULT: $with of $N failed with the change, $without of $N without it"
[ "$with" = 0 ] && [ "$without" -gt 0 ]
