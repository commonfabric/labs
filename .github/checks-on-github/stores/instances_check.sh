#!/bin/bash
# In a checkout with #11200: takes its sources back to those of #11176 and runs
# its tests. Four of them have to fail then. The other two are only reported.
set -u
here=$(cd "$(dirname "$0")" && pwd)
cd "$(git rev-parse --show-toplevel)" || exit 2
out="$RUNNER_TEMP/without-11200"
bash "$here/without_11200.sh" || { echo "== RESULT: the sources cannot be taken back"; exit 2; }
# The merge can leave changes of other pull requests that do not fit.
[ -z "$(git diff --name-only --diff-filter=U)" ] || { echo "== RESULT: conflicts"; exit 2; }
cd runtime/core || exit 2
run() { cargo test --locked --no-fail-fast "$@" 2>&1 | tee -a "$out" | grep -E "^test |^test result|^error|panicked"; }
run -p commonfabric-core-server --test space_admin_wire -- \
  a_text_for_one_person_reaches_the_sessions_of_that_person \
  a_page_shows_another_instance_to_a_reader_for_a_member \
  a_reader_for_a_person_sees_the_cards_that_the_person_sees \
  a_page_outside_a_home_shows_the_cards_that_its_viewer_may_see \
  a_revoked_grant_ends_the_session_that_shows_a_card
run -p commonfabric-core-cf --test directory -- \
  a_private_or_protected_collection_takes_an_empty_list_at_creation
fault=0
for test in a_text_for_one_person_reaches_the_sessions_of_that_person \
  a_page_shows_another_instance_to_a_reader_for_a_member \
  a_reader_for_a_person_sees_the_cards_that_the_person_sees \
  a_private_or_protected_collection_takes_an_empty_list_at_creation; do
  if grep -qE "$test \.\.\. FAILED" "$out"; then echo "== $test fails, as it has to"
  else echo "== FAULT: $test does not fail"; fault=1; fi
done
for test in a_page_outside_a_home_shows_the_cards_that_its_viewer_may_see \
  a_revoked_grant_ends_the_session_that_shows_a_card; do
  echo "== for information: $(grep -E "^test .*$test \.\.\. " "$out" || echo "$test did not run")"
done
exit $fault
