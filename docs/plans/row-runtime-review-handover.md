# Handover: review of the row runtime

State of 25 December 2026, 21:15 (UTC-5). The tables below are from 16:00. This file is for whoever continues the
review. It lives only on the branch `claude/final-sweep` and is not meant for
`main`. Check every state below against GitHub before you act on it.

## Where things stand

- All five stages of the review are finished. The final report was sent to the
  owner.
- What goes on is the repair work. Other sessions write the repairs. The review
  session reads them, keeps the list of findings, and merges what is ready.
- `main` was at 7894844834. The last merge by this session was #11508
  (cb4bea1018). Its checks on `main` had no failure at 15:57, with 11 jobs still
  running. Look at them first: the step "uses the Home profile for FabriChat and
  Lunch Poll and clears a submitted draft" had been red on `main` and should pass
  now.
- This session's background tasks are stopped. Ten sessions that were working on
  the runtime were asked to save their state and stop. None had confirmed when
  this was written.

### Files on the owner's machine that are not in Git

They are in the worktree `row-runtime-review-strategy-413f72`, under
`tmp/row-review/`:

- `REPORT.md`: the final report.
- `rows/*.jsonl` and `checks.json`: the list of findings. `python3
  build_ledger.py` checks and counts them. `checks.json` wins over the rows, so
  change both.
- Counts: 660 open, 421 fixed, 83 partial, 68 moot, 29 wrong, 14 by design, 4
  unclear, 2 declined. By severity: 55 high, 312 medium, 353 low.
- The next free numbers are SIDE-554 and SHOW-69.

Keep the list and the report out of public places. A few findings are to stay out
of public text until they are repaired; the rows say which.

## Start here: one plan for the next agent

The plan to work from is `tmp/runtime-features/handover/PLAN.md` in the main
checkout on the owner's machine. It is not in Git, because its folder names
faults that are not repaired. It has the order of all open pull requests, the
rules and the questions. Where it differs from this file, it wins. This file
adds the list of findings and what the review read.

## Update of 25 December, 21:15

- #11200 and #11210 are on `main` (96f139eed7, 6d08e76882). "After #11200" below
  now means: take `main` in, then test.
- commonfabric/specs#158 is merged (7b2a7018cf). The repair for SIDE-34 can go on.
- **SIDE-443**: the five press tests and Clippy pass at b23ae50360 (run
  51846933652). **#11483**: every named test and Clippy passed (run 51846889858).
- The device-key test of #11468 needs no download. The checks on GitHub run the
  pinned WebKit.
- #11175 is merged (5f1af8037f), read up to f3afdf8c65. Repair one thing before
  a client asks for `parts` (step 12.3): when the label of an instance cannot be
  read, `watchers` answers that nobody sees who opens it. It has to answer that
  the readers are not known. Both page engines have this fault.
- #11126 is merged (ed17a81b76), read whole. specs#170 is still open, and the
  code has its `SPEC-PENDING` marker. No test covers the 30-second limit of a
  download.
- #11140 is at 194ac2e235, with #11200 merged in. It is a draft and nobody has
  reviewed this version. Read `exec_core/provider.rs` (`provider_frame`,
  `compose_inputs`, `Neighbors::project`, `exports`). Its session estimates that
  one update can take about 0.9 s at the shared limit of 16,384 indirect reads.
  Measure that before the merge, and compare it with an ordinary page.
- The page counts of a store test also vary on `main`, because all SQLite
  connections of a process share one page memory. Nobody repairs that yet.

## What the owner answered on 25 December, about 21:00

| Question | Answer |
| --- | --- |
| #11407 after its complete run | Yes |
| #11311 once its failing tests are fixed | Yes |
| #11237 without a rehearsal on a copy | Yes |
| #11168 and #11163 after a check against the new `main` | Yes |
| #11316 refuses some saves that are accepted today | Yes, if the message says why |
| An agent's waiting work stops when its access ends | Yes |
| Refuse a card whose field needs proof and has none | Yes |
| Homes made in the browser update by themselves | Without asking, or whatever is simpler |
| Hide "Shared pieces" and "Attach a piece" in FabriChat | No. Keep them and make them work |
| Somebody who left a space can still read a copy that they had saved in their own Home | "Yes, keeps it" (a later answer, which settles the earlier "no"). The space itself gives them no answer. #11527 may go on |
| commonfabric/specs#157 and #164 | "approve 164, merge 157 and 164". They are based on a stack of about 16 others, so commonfabric/specs#178 and #179 brought only the two rules to specs `main`. Both are merged; #157 and #164 stay open with their proofs. #11460 follows in labs, not #10846 |
| The rest of that stack (the Rust translation, about #141 to #155) | Stays open. Work goes on as if it will be merged. The owner wants to take time for it |
| The 14 showcase patterns | "none of those are private, so we could add them". #11528 (merged, e5af0e768d) added them to `patterns/showcase/` and to `deno task bench-pages` |
| Text about faults that are not repaired | "we're not launched yet, so no worries about unrepaired faults. but let's keep the plan there": `PLAN.md` stays on the owner's machine |
| An agent comments on commonfabric/specs#64 and #50 | Yes. Both comments are posted |

## Questions that wait for the owner

Both are about #11140, and it does not merge before they are answered:

- May it merge although pages with very many links between instances update
  slowly? A root with 100 linked instances takes 111 ms for one update, and
  195 ms beside 3,000 unrelated instances. The densest case that was measured
  takes 2.3 s. #11348 is the planned repair.
- With #11140, the server computes roots that list instances of another space
  and roots with an empty place for a card. A press there then shows its result
  only after the server's answer. Both kinds work on `main` today.

`PLAN.md`, section 8.2, has the other open questions.

## What the showcase patterns leave open

- `line-4-is-bruno/main.test.tsx` uses about 99.5% of the compiler's work
  budget. A small addition to that page, or a compiler change that charges more,
  can make it fail with "work budget exhausted".
- `deno task bench-pages` opens Cuttings, Do You Know Anyone, Oat Milk Court,
  One Paragraph and Snowed at Christmas as freshly installed, with little or no
  data. Fill them before you read their times as those of a page in use.
- The slowest presses are about 200 ms in Line 4 Is Bruno and 125 ms in Two
  Sleeves. The owner's target is that a press feels instant.

## What the owner decided

- Merge a pull request where it looks done, was self-reviewed, and all comments
  are addressed. This covers the owner's own pull requests.
- No pull request in commonfabric/specs merges without the owner's yes.
- All eleven permissions on the decisions page are given, with the recommended
  option and its conditions.
- Performance comes first. Loads should take less than 0.3 s and presses should
  feel instant. Reading only the needed rows comes before new caches.
- `docs/development/runtime-layers.md` holds the ruling on layers. Spaces and
  servers are not security boundaries, and a refusal needs a label, missing
  evidence or a stated limit.
- In a long list, a press may show at once on some rows and wait for the server
  on others.
- A text field that only its author may write shows the pattern's default text
  with an open field. A row with another person's field left at its default is
  stored with "nobody yet". Both are written into commonfabric/specs#176.
- Nothing deployed is production. Do not search for damaged data.

## Rules for merging

- A change to the server, the evaluator or the plan needs a complete run and
  Clippy for the changed crates, on a head that contains 2e8148cf4d (#11424).
  Look up the run on GitHub. Do not rely on a message about it.
- A change of browser TypeScript alone needs green CI with its new tests in the
  log. It needs no complete run.
- Before each merge, check for conflicts, and read what `main` changed in the same
  files since the merge base.
- A change with a new plan form may land from 26 December: #11343, #11165, #11236.
  The published server has to be 42d6fba577 or later.
- #11322 waits until a browser module with #11464 is published.
- Nobody may roll the server back past 31261e72ff until a version with 3da5b2b063
  is published.
- The compressed browser module may have at most 655,360 bytes. #11144 was at
  652,455.
- Do not merge these until the coordinating session names the result of the joined
  "servers" job: #11364, #11365, #11359, #11251, #11156, #11266, #11320, #11362,
  #11374, #11191.

## Pull requests that were read and agreed

### Ready, or nearly

| Pull request | Head | What is missing |
| --- | --- | --- |
| #11518 | 820bcfc666 | Out of draft, green CI with the client tests, comments answered. Repairs SIDE-547. |
| #11499 | read at def105446d | Its own session merges it. The head is now 6ba97156d7, which was not read. |

### After #11200

| Pull request | Head | What is missing |
| --- | --- | --- |
| #11168 | b3d8c0a6b5 | Nothing else. Goes before #11482. |
| #11163 | 12e881b749 | Nothing else. |
| #11483 | c23fec18f2 | Out of draft, green CI, complete run, Clippy for `exec` and `server`. Repairs the leak SIDE-551, so it comes early. |
| #11186, #11250, #11297 | 940324082d, e597b7dd51, c85287c159 | The ordered complete run. Merge them directly after one another. #11332 and #11328 follow. |
| #11400, #11402, #11511 | abc7d5b32e, cf79ea0799, 75265775d0 | One joint complete run with Clippy for `store`, `exec`, `ir` and `server`, the check with the previous deployment in both directions, and a comparison of the plans of all entries. |
| #11393 | 0973c35907 | A complete run, joined with #11387 and #11389, and an answer on the fuel credit: if the server refuses an event for which the browser counts one credit too few, repair that first. Lands before #11470. |
| #11387, #11389 | 71a3715096, 741c1cd78e | The joined run with #11393. |
| #11470 | dc4b0a93fd | #11393 first, then `main` merged in; figures in the description; out of draft; complete run with `CF_CHECK_LOADS=1`; Clippy for `kernel`, `exec` and `server`; module size. |
| #11408 | a88c551aa4 | A complete run. |
| #11448 | 709f864b76 | `main` merged in, complete run with `CF_CHECK_LOADS=1`, Clippy for `store` and `server`, the way back to 31261e72ff, one thread to resolve. |
| #11409, #11367 | 45cdf7717d, 12c32f3a87 | Out of draft, green CI, complete run. |
| #11490 | read at eb2b73bed4 | The head is now 757ef02439: read the difference. Out of draft, CI, complete run, figures for 100 and 10,000 rows. |
| #11407 | 10df16b00d | The complete run 51907858315 passed. The coverage check used an old baseline: merge `main` in after the new baselines are out, then merge. The owner's yes is given. |
| #11294 | read at a38a65236b | The head is now 2bb5383d53: read the difference. Complete run with `CF_CHECK_LOADS=1`. |

### Not ready

- **#11373** (16dd7a8978), half read. The Rust part shows no fault: the server
  leaves the bytes of known plans out in the last step, after access was decided
  and the delivery was recorded. Still to read: the browser part, above all
  `runtime/client/src/host/kept-plans.ts`. Its author asks whether three points
  are a tradeoff for the owner:
  1. Plans with private source text stay in the browser's storage.
  2. A false server at the same address learns the hashes of kept plans.
  3. After an older build signs somebody in or out, the earlier person's plans can
     stay in storage for longer.

  It also needs a complete run with Clippy and the check with the previous
  deployment in both directions.
- **#11243** (e005db55e3) repairs SIDE-552. Do not merge it before #11480 is in,
  and before "import-basics" has answered whether #11243 alone would store a
  private value as public. Four questions went to its author:
  1. Which rules take the branch of `rule_events` without a `peer`, and do they
     need the root?
  2. Does a rule run again when only the value on the main page changes?
  3. Is a rule tried again after a busy space?
  4. Does a rule that writes what the main page offers come to an end?
- **#11480** (9f28d2a914) repairs SIDE-525. Its server test moves to the pull
  request that attaches the root.
- **#11374** (d852f06656): the session "Fixes: what the compiler and tests accept
  or miss" took `main` in at 16:00. One conflict in
  `server/src/directory/application/event.rs`, resolved as in #11409: a row that
  declares authorship or writers is now refused on a branch with
  `Unsupported(Branch)`. That merge was not read. Its CI had just started. It also
  waits for the joined "servers" job.
- **#11443** (1be403274e) and **#11321** (673b053748): the session "Fixes: pages
  that fail without a reason" took `main` (7894844834) in. #11443 had no conflict.
  #11321 had conflicts with #11208 and #11454 in four files, and its session says
  that it kept both sides. The merges were not read, and CI had not compiled them.
  They need one shared complete run with Clippy, which nobody has ordered. #11443
  goes before #11165.
- **#11510**: the stop still happens if a space is free at the first computation
  and busy at the second.
- **#11144** (bbc92d4772, pushed): its description lists the open work, namely the
  newest `main` with one test field, `rustfmt`, most of the test suites, Clippy,
  the size of the browser module, and the unexplained timing failure
  `ninety_three_creation_spaces_bound_neighbor_p95_under_full_fuel_load`. The rule
  for the values that an event names (CLIENT-53) changed since the last review.
  When reading, check that a skipped projection keeps the notice in
  `members_changed` (`projection.rs`).
- **#11166**, **#11270**, **#11204**, **#11192**: wait for a new head
  from their sessions.

## Serious open findings that a test on `main` proves

| Number | What a person notices | Repair |
| --- | --- | --- |
| SIDE-551 | A pattern can look up a row by a private value, in a column that can be empty, and publish whether it found one. | #11483 |
| SIDE-443 | Somebody whom a handler takes off the list of a role can still read and press as that role on an open page. Somebody whom it adds sees nothing. | #11283, #11326 and `claude/role-list-edited`, not read yet. Two more test cases were asked for, so that the role is checked and not only the age of the drawing. |
| SIDE-552 (medium) | A rule never finds what the main page of its space offers, and nobody sees an error. | #11243, after #11480 |

The list of findings has the other 52 entries of high severity, with their owners.

## Next steps

Follow `PLAN.md`, section 5 (see "Start here"). Then go on with the list of
findings, high severity first.
