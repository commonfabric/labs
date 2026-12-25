# Handover of the builder, 25 December 2026

The builder stopped on the evening of 25 December, before a usage limit. All
code is pushed, no build or test of the builder is running, and nothing is
half edited. The status table in [README.md](README.md) has one row per item.
This file has what the rows leave out, in the order in which to go on.

Local notes, test servers and scripts are on the builder's machine in
`~/.cf-showcase/builder` (`later-16.md` has the notes, `rig/` the servers).

## Merged on 25 December

46 (#11423), 48 (#11415) and 36 (#11330).

After the merge of 36, its complete tests of `exec` passed as far as they ran
and those of `server` did not start. The tests of `store`, built alone, did not
compile: `FullSyncFailure` and `with_failed_fullfsync` are missing in
`crate::binding`. The cause is not known. CI builds the workspace as a whole and
was green. The build folder `runtime/core/target` of the worktree
`showcase-trim-later` can be deleted.

## 1. Item 7, then item 33

- **7, #11291, `f6fce55e2a`**: confirmed, CI green, no new plan form. It can
  merge when the larger CI run on #11300 (label `ci: 2x`, at `3e07d02777`, which
  contains 7) is green. At the last look 1 of its jobs was still running and none
  had failed. GitHub also lists 22 failures there: they belong to a run that was
  cancelled.
- **33, #11300, `3e07d02777`**: confirmed. It is a new plan form, because a
  handler can take a dropped row in `detail` and the published verifier refuses
  that. So it merges on 26 December at the earliest, after 7.

The confirmer needs to look again only if code had to change to fit `main`. A
merge without conflicts, with conflicts in documentation only, or with both
sides kept unchanged keeps the confirmation. Write in the pull request which of
these it was.

## 2. Item 50, #10952, `aa041001b6`

CI is green. The confirmer said that they look at this head once more. It merges
after their answer. A failure of the FabriChat test that says that
`footer span[aria-busy="true"]` was never visible comes from #11361, and
somebody else repairs it.

## 3. Item 29, #11165, `0cd98276c2`

CI is green and every review comment is answered. It does not merge before
26 December.

**#11200 comes first.** The two conflict in five files under
`runtime/core/server/src`. The merge is done on the branch
`claude/withheld-field-with-11200`, head `586f744495`, with the draft #11515 for
CI. Its CI was still running and has to be read. To know:

- A linked value is no longer checked with the inputs of the instance. It goes
  into the reader's world with its label. A bound instance or verb is checked
  with `Roots::admits`, so the access of the person counts that a session reads
  for.
- Four tests failed at `1902181cc8`. Only tests were changed since. The
  description of #11515 names the three changed expectations of existing tests.
- The fourth is `a_session_reads_a_linked_field_for_the_person_who_may_read_it`.
  It compares 32 answers. The expected answer "refused" for a session with a read
  limit is an assumption that CI has to confirm. If it is right, it is a gap that
  change 8.1 of `docs/plans/runtime-layers` closes, and not a leak.
- Not done yet: break the rule once in each direction and see that this test
  fails.

Then, in this order:

1. When #11515 is green, name its head to the session that orders the complete
   runs (the one that coordinates `docs/plans/runtime-layers`). It holds the run
   until then. The author of #11200 also reads the lookup case.
2. When #11200 is on `main`, take the branch into #11165, put the three changed
   expectations at the top of its description, and close #11515.
3. Check in Chrome with two people, and `retests/private-avatar`.
4. The merge also needs: a published server that contains #11382, #11450 on
   `main` or the module's size compared again, and a look at `unchanged` in
   `exec_core/projection.rs` if `main` moved there. The confirmer's check needs
   SIDE-412 and SIDE-419 on `main`, and the pull request of the next section.

## 4. The default text that nobody has written (SIDE-437)

Branch `claude/first-text`, head `86085c76c6`, on top of `0cd98276c2`. No pull
request yet. The text for it is in `~/.cf-showcase/builder/pr437.md`.

Berni decided: "Yes, show the default text with an open field. Rule: A pattern's
default text belongs to the pattern. It may be shown, and it proves nothing about
a person." The rule is in specs#176. It is to merge directly after #11165.

- It compiles for the server and the browser. **None of its tests has run to the
  end.** Still to run: `exec`, the `history` tests of `store`, and in `server`
  `gesture_delivery` and the `instance_bindings` tests of `space_admin_wire`;
  `pattern_test` in `cf`; the browser test of withheld controls; Clippy for both
  targets; `deno task check`; `cf-review`.
- Not known: whether the browser test may update from a field without a
  requirement to the full fixture.
- `World.unwritten` (`exec/src/runtime/world.rs`) knows the fields. Every write
  ends the state, also one of the same text, and nothing restores it. The default
  never counts as evidence.
- When it is on `main`, tell the session of #11464. It then does the same for
  rows that a handler adds. Until then an untouched default stays withheld there.

## 5. After item 29

- **31, #11336, `f46ba648b9`**: a draft, green. Take the newest head of item 29
  in and hand it over after 29.
- **47, #11410, `4432f8354d`**: handed over and green. The page can be confirmed
  only with change 12.7b. If that lands second, its session adds the test with a
  named title; in `writer` of `lower/schema.rs` the lines of #11410 stay.
- **Change 1.6 of the runtime layers plan**, no code yet. First a list whose own
  label the reader may not have: it is withheld at its place, also when it is
  empty, and so are its count, its length and conditions on it. The test is
  `who_opens_a_page_with_a_hidden_list` at `613b10d38c`. `views::Output` and
  `QueryOutput` get `withheld`, and only a nested window becomes withheld. Then a
  record with one withheld field, which today is withheld as a whole when a page
  makes it for a child (VIEW-80), and a member whose value does not fit the
  declared type, which should say "error".
- **An optional field that nobody has written is absent**: a change of its own
  after #11165.
- **2** (`2824a0f706`, only a merge of #10901 with `main`) and **3** (branch
  `claude/showcase-stored-file`, `06552891d9`: the fix is committed and its tests
  pass, the wider tests and the browser check are left) are paused. Berni has not
  answered whether to reopen their two sessions.
- **21** (read #10974 first) and **24** are not started.

## Joint tests of 46, 47, 48 and 50

At their earlier heads: `compiler` 842 passed, `verify` 284 passed, `exec` 859
passed and 1 failed. That one, `compiled_topics_activity_at_browser_budget`,
needs data that `topics-scale --prepare` makes first. `server` did not finish,
and three tests failed until then:
`busy_text_checkpoint_resumes_on_the_same_writable_space`,
`an_answer_starts_the_count_of_hops_again` and
`rules_of_two_spaces_that_read_each_other_stop`. The computer was overloaded and
the changes do not touch that code, but the cause is not proven. They have not
run again.
