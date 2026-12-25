#!/usr/bin/env bash
# Takes the sources of #11200 back to those of #11176 and keeps all test programs, so
# that the new tests run on a server without the change. Run it at the root of a checkout
# that contains 2dc52a4414 (also merged with a newer main). Commit nothing of the result.
#
# Then:
#   cd runtime/core
#   cargo test --locked --no-fail-fast -p commonfabric-core-server --test space_admin_wire -- \
#     a_text_for_one_person_reaches_the_sessions_of_that_person \
#     a_page_shows_another_instance_to_a_reader_for_a_member \
#     a_reader_for_a_person_sees_the_cards_that_the_person_sees \
#     a_page_outside_a_home_shows_the_cards_that_its_viewer_may_see \
#     a_revoked_grant_ends_the_session_that_shows_a_card
#   cargo test --locked --no-fail-fast -p cf --test directory -- \
#     a_private_or_protected_collection_takes_an_empty_list_at_creation
set -euo pipefail
with=2dc52a4414a600286cd770ad1b81f5995ab9b1fe     # #11200
without=763e990beca1373960ac28ba5817f02129d8daa9  # #11176
git cat-file -e "$with^{commit}" 2>/dev/null || git fetch origin claude/read-instances-for-a-person
git cat-file -e "$without^{commit}" 2>/dev/null || git fetch origin claude/levels-of-a-read
git diff "$with" "$without" -- runtime/core/exec/src runtime/core/server/src runtime/core/workloads/src |
    git apply --3way
git status --short
