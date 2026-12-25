# What the showcase patterns need from the runtime

Claude sessions built 14 showcase patterns on the Common Fabric runtime and wrote down where the runtime stopped them. This
plan turns the most common gaps into work. Two agents share it: the **builder** builds an item to its spec, and the
**confirmer** builds the result and checks it.

This branch holds the plan and its status. Discussion happens in the Topic [top/4885](http://top/4885) on the team board.

## Status

This table is the only place where these items are ticked off. The builder fills in *Owner*, *Branch*, *Built*, *PR* and
*Commit*. The confirmer fills in *Confirmed*. Whoever merges ticks *Merged*. Replace ☐ by ✅. States for the notes: not
started, reproducing, building, in review, handed over, waiting for an answer (say for whom), returned, confirmed.

*Id* is the number in the ledger of the runtime review, whose session keeps its own list of findings.

| # | Item | Id | Owner | Branch | Built | PR | Commit | Confirmed | Merged | Notes |
| - | - | - | - | - | - | - | - | - | - | - |
| 1 | Let every visitor in | SHOW-36 | Showcase builder | `claude/showcase-let-visitors-in` | ✅ | #10989 | `dd7a842f75` | ✅ | ✅ | merged as `84fdfc5521` |
| 23 | A wish that does not fit leaves the rest of the page | SHOW-41 | Showcase builder | `claude/showcase-wish-misfit` | ✅ | #11056 | `f034f2df12` | ✅ | ✅ | merged as `89ba795313` |
| 24 | A page can wish for some of the fields of a record | SHOW-42 | | | ☐ | | | ☐ | ☐ | not started; after item 23. #10872 is merged |
| 2 | Keep buttons working after an update that adds a field | SHOW-37 | Showcase builder | `claude/showcase-added-field` | ☐ | | | ☐ | ☐ | being checked on #10901, which replaces #10898; the case with a `PerUser` field on a root made with `--root` also needs item 1 |
| 3 | Show a stored file on a page that knows its reader's profile | SHOW-38 | Showcase builder | `claude/showcase-stored-file` | ☐ | | | ☐ | ☐ | building; the fix is committed and its tests pass; the wider tests and the browser check are left |
| 22 | An embedded view stays inside its own area | SHOW-39 | session of #10891 | | ☐ | | | ☐ | ☐ | open again: goes away when `{ref}` in JSX draws an instance in the same tree, which that session builds next. The confirmation of `25cb7e1188` was for a version that does not merge |
| 4 | Shapes and colors in a drawing follow data |  | Showcase builder | `claude/showcase-drawing` | ✅ | #10995 | `1ce6a62552` | ✅ | ✅ | merged as `e12c58f59d` (head `a7ddd3ce00`, `main` taken in twice without a conflict); the Two Sleeves chart has 23% of the elements and is not slower |
| 5 | Turn, move and scale |  | Showcase builder | `claude/showcase-transform` | ✅ | #11167 | `312737a7ab` | ✅ | ✅ | merged as `a5c77f6aae`. A message that a pattern can cover is item 50. The crank with one drawing follows |
| 6 | An event arrow can use what the event sends |  | Showcase builder | `claude/showcase-event-arrow` | ✅ | #11259 | `1c015d0fb8` | ✅ | ✅ | merged as `42b92610bb` |
| 7 | Where a press or a drop happened |  | Showcase builder | `claude/showcase-event-place` | ✅ | #11291 | `b57d785204` | ☐ | ☐ | confirmed in Chrome at `80d0456ce5` with item 33. `main` came in since, with one conflict in documentation. CI runs |
| 33 | A drop says which row was dropped, and where |  | Showcase builder | `claude/showcase-drop-row` | ✅ | #11300 | `50549867be` | ☐ | ☐ | confirmed in Chrome at `a03de539b5`. Item 7's new head came in since, so merge that one first. CI runs |
| – | A message field has a name for a screen reader | SHOW-52 | Showcase builder | `claude/message-field-name` | ✅ | #11302 | `ff47c6680d` | ✅ | ✅ | merged as `ecdc203f2a` |
| 21 | A page with a required wish can be the root of a space | SHOW-40 | | | ☐ | | | ☐ | ☐ | not started; found by the builder during item 1 |
| 25 | A button can use an action of an instance of which the page shows nothing else | SHOW-44 | fix session "button fixes" | | ✅ | #11024 | `a8dd398ca1` | ✅ | ✅ | works at `db9bcb85f0` |
| 26 | A button in another view can use an action that also writes a tab value | SHOW-4 | fix session "button fixes" | | ☐ | | | ☐ | ☐ | #11018 is merged, so it can start; decided: the value belongs to the tab in which the button is pressed; still broken after #10874 |
| 27 | A refused press leaves the page as it is | SHOW-32 | | | ☐ | | | ☐ | ☐ | not started; happens in every run of the script |
| 28 | A row that uses many shared values is not refused as too large | SHOW-45 | session of #10885 | | ✅ | #11100 | `52589691a0` | ✅ | ✅ | checked at `f034f2df12`, which contains it |
| 29 | A list that uses an unavailable value is missing only at its own place | SHOW-46 | Showcase builder | `claude/showcase-withheld-field` | ☐ | #11165 | | ☐ | ☐ | in review: the automatic reviews found five faults, repaired; CI runs at `66ac8c3847`, which has #11361 and #11464 from `main`. Then a complete run at that commit and Chrome with two people. The default of a field that nobody has written gets a pull request of its own on top (`claude/first-text`), written and not yet compiled; the item is handed over when both are green. Merges on 26 December at the earliest |
| 30 | A page shows that a call of `once` is done | SHOW-47 | being given to the session that changes `once` | | ☐ | | | ☐ | ☐ | not for the builder; asked on 24 December; found while SHOW-18 was run again |
| 31 | A copy button with private text of another space does not take the page away | SHOW-48 | Showcase builder | `claude/showcase-private-property` | ☐ | #11336 | | ☐ | ☐ | building: contains item 29 up to `5562300cda`, CI is green at `f46ba648b9`. It is handed over after item 29 |
| 32 | A page that got too large says so, and can be repaired | SIDE-167 | fix session "pages" | | ☐ | | | ☐ | ☐ | not for the builder; that session takes it after its current repair |
| 34 | The shell does not write the address before the content |  | Showcase confirmer | `claude/late-address-write` | ✅ | #11345 | `2725777401` | ☐ | ✅ | merged as `766ee39e15`; saves about 20 ms; reload, back and forward still to be tried in Chrome |
| 35 | Socket, key storage and worker start at once |  | session of labs#11134 |  | ✅ | #11369 |  | ☐ | ✅ | merged; first content 16 to 54 ms earlier in the median |
| 36 | Old history is trimmed after the answer |  | Showcase builder | `claude/showcase-trim-later` | ✅ | #11330 | `894294c468` | ☐ | ☐ | confirmed by counts at `6c9b0f5bbd`. Since then four review comments are repaired: a trim that cannot go on comes again after a minute, also if nobody uses the space. CI runs |
| 37 | A plan from an older compiler is compiled again |  | session "updates-server-recompile" | | ☐ | | | ☐ | ☐ | after #11237; the owner first counts which compiler changes save work |
| 38 | The rows of a short list go to the page |  | session "incremental-views" |  | ☐ |  |  | ☐ | ☐ | step 1 of the plan in #11304. A trial for patterns without confidential fields is dropped: the same bytes, rows and times on three showcases, and two of the benchmark's pages broke. The others wait for the ruling of REPLICA-10 |
| 39 | A verb that a parent passes in can be predicted |  |  | | ☐ | | | ☐ | ☐ | not started; part of step 2 of #11304 |
| 40 | The first view is drawn from the server's list of changes |  | Showcase confirmer | `claude/first-view-drawn-at-once` | ☐ | #11361 |  | ☐ | ☐ | CI green; reviewed; opened again, the content of four showcases shows after 144 to 330 ms instead of 234 to 561, with a third to a half more bytes; the complete run found a fault in browser tests of `runtime/client`, being repaired |
| 41 | The first message is smaller |  | Showcase confirmer | `claude/keep-plans` | ☐ | #11373 |  | ☐ | ☐ | a draft; kept plans now arrive in time: the first message of Topics falls from 134 to 87 KB; merges after #11361 |
| 42 | Unchanged views and parts are not computed again |  | Showcase confirmer (opening), session "rules-and-time" (rest) | `claude/fewer-own-writes` | ☐ | #11391 |  | ☐ | ☐ | step 1, an opening writes nothing of its own: #11391, CI green, reviewed; opening an unchanged space makes 2 transactions instead of 4. Step 2, reusing a finished view, waits for the review of what a press reads |
| 43 | A finished view is checked once |  |  | | ☐ | | | ☐ | ☐ | not started; CFC code |
| 44 | A first opening does not open spaces one after another |  | Showcase confirmer | `claude/open-spaces-together` | ☐ | #11366 |  | ☐ | ☐ | CI green; at `604ca2dfd4` the pages of other spaces are found with one query, because the first version read twice the rows on a page with 20 spaces; opening that page again now reads 373 rows instead of 391, and starring one 135 instead of 171; merges after the open changes to the same code |
| 45 | The shell asks once for what it needs after the content |  |  | | ☐ | | | ☐ | ☐ | not started |
| 46 | A handler bound directly to `oncf-selection-change` gets the selection, or is refused |  | Showcase builder | `claude/showcase-direct-selection` | ✅ | #11423 | `e9cc7370ea` | ☐ | ☐ | confirmed in Chrome at `96887d8826`. `main` came in since, without conflicts. Merges when CI is green |
| 47 | A child may read a field that only one handler writes |  | Showcase builder | `claude/showcase-child-reads` | ✅ | #11410 | `4432f8354d` | ☐ | ☐ | handed over: the compiler, the child's view and the passed verb; two comments repaired, CI is green. A child's handler that reads a stored field of the page comes with change 12.7b, also if the counter is the child's own |
| 48 | A child with a handler may take an object written in place |  | Showcase builder | `claude/showcase-object-for-child` | ✅ | #11415 | `5f4c1cc082` | ☐ | ☐ | the message for an object passed to a child is confirmed at `ddf8c8ce24`. `main` came in since, without conflicts. Merges when CI is green |
| 49 | The evaluator spends less on labels and memory |  | Showcase confirmer | `claude/evaluator-label-joins` | ☐ | #11363 |  | ☐ | ☐ | the draft #11363 is taken over by item 63 and then closed |
| 50 | A pattern cannot cover the message of its own refused press | | Showcase builder | `claude/cranky-yonath-f3ae7a` | ✅ | #10952 | `aa041001b6` | ☐ | ☐ | confirmed in Chrome at `3dcf4083f7`. Since then only `main` came in, which gives each refusal its own words; a text of the pattern still begins with "The pattern says:". CI runs, and the confirmer looks once more |
| 51 | A value from a row does not get the authorship of the person who presses | | | | ☐ | | | ☐ | ☐ | not started; security; built by the plan for the runtime's layers, see below |
| 52 | The answer to a press does not wait for the pages of others |  | Showcase confirmer | `claude/answer-before-others` | ☐ | #11370 |  | ☐ | ☐ | ready to merge; the joint run of every Rust test (#11394) had one failure, in a test that this change does not touch; with ten visitors a vote is answered after 48 ms instead of 132 |
| 53 | A visitor who may not create spaces can sign in, or learns why not | | | | ☐ | | | ☐ | ☐ | not started |
| 54 | The compiler refuses an element that no renderer has | | | | ☐ | | | ☐ | ☐ | not started; `cf-link-preview` is one, so the Remove button of Bookmarks cannot be reached with the mouse |
| 55 | A page asks again when the server was too busy for its first view | | Showcase confirmer | `claude/busy-first-view` | ✅ | #11376 | `f471e5ced9` | ✅ | ✅ | merged as `038fd5155b`; the page stayed empty until a reload |
| 56 | A page that opens slowly says that it is loading |  | Showcase confirmer | `claude/page-loading-sign` | ✅ | #11377 |  | ☐ | ✅ | merged as `eef11f290f`; still to be seen in Chrome |
| 57 | A press leaves before the page is computed again |  | Showcase confirmer | `claude/press-without-redraw` | ☐ | #11384 |  | ☐ | ☐ | ready to merge: CI, review and the joint run of every Rust test with items 60 and 61 (#11392) are done |
| 58 | An answer does not send unchanged parts again |  | Showcase confirmer | `claude/shell-reuses-unchanged-parts` | ✅ | #11385 |  | ☐ | ✅ | merged as `0a67dce3e0`; a press on the page with the most parts receives 44 KB instead of 342 |
| 59 | A page whose first connection breaks connects again |  | Showcase confirmer | `claude/empty-page-reconnects` | ✅ | #11379 |  | ☐ | ✅ | merged, joined with item 35 |
| 60 | An answer draws only the parts that changed |  | Showcase confirmer | `claude/repaint-changed-parts` | ☐ | #11389 |  | ☐ | ☐ | as item 57; the tests of nested parts are added |
| 61 | A style text is checked once |  | Showcase confirmer | `claude/cheaper-style-check` | ☐ | #11387 |  | ☐ | ☐ | as item 57; the check was 19 of 48 ms of painting per press on a large page |
| 62 | An arm of a condition takes only the values that it uses |  | Showcase confirmer | `claude/pass-only-used-values` | ☐ | #11388 |  | ☐ | ☐ | CI green; a press on a large page executes 1,071 instead of 1,164 million instructions; merges alone, after the open compiler changes |
| 63 | The evaluator needs fewer instructions for a step | | Showcase confirmer | `claude/evaluator-steps` | ☐ | #11393 | | ☐ | ☐ | CI green; a second reader found no lost label; waits for a complete test run and for its own figures |
| 64 | An equal call of a pure function is not computed twice | | Showcase confirmer | `claude/keep-pure-calls` | ☐ | #11395 | | ☐ | ☐ | draft; merges only if the page benchmark shows a clear gain; on one large page 56% of the work of a paint repeats a call with equal arguments |
| 65 | A parked space wakes without decoding every stored plan | SIDE-401 | Showcase confirmer | `claude/plan-lineage-index`, `claude/waking-save-events` | ☐ | #11402, #11400 | | ☐ | ☐ | tests green; opening one large space takes 235 instead of 445 million instructions |
| 66 | A press that stores nothing writes nothing, on every route | | | | ☐ | | | ☐ | ☐ | not started; on a page that reads no other instance, the queue stores the outcome of a press that changes only a session value |
| 67 | A press that changes nothing on another page does not compute that page | SIDE-281 | | | ☐ | | | ☐ | ☐ | not started; the benchmark for it is #11399: with ten visitors the server spends 56 ms instead of 17 on such a press |
| 68 | An opening does not repeat the check of the session and the reading of the lock | | Showcase confirmer | `claude/opening-floor` | ☐ | | | ☐ | ☐ | building; about half of the smallest opening |
| 69 | Defaults that TypeScript accepts are accepted, or the message says what to write | | | | ☐ | | | ☐ | ☐ | not started; low priority |

Items 34 to 45, 52, 57 to 62 and 63 to 68 make pages open within 300 ms and presses show at once. Their measurements, causes and specs are in
[latency.md](latency.md).

### Items that already have an owner

Fix sessions started before this plan keep these. Do not start them.

| Id | What | Owner | PR | State on 23 December |
| - | - | - | - | - |
| SHOW-1 | Calls into another space | fix session "cross-space calls" | #10875 | Merged (2defc8dc27); **works** at `0c0cebf9be` |
| SHOW-2 | Added fields in exported records | fix session "added fields" | #10872 | Merged (727e72c2f6), and works |
| SHOW-8, SIDE-16 | Views read the hour and a time zone, and follow the clock; at least one minute | fix session "compiler" for #10932 | #10932, #11014, #11031 | All merged (1e34dac803, 03a3f5f912, f74f29308b); **works** at `1d2a12c20f` |
| SHOW-9 | A removed instance locks its space | fix session "removed instances" | #10888 | Waits for #10901 |
| SHOW-10 | Plans loaded on each press | fix session "keep plans" | #10886 | Green |
| SHOW-14 | Fast typing or a held key ends the session | fix session "pages" | #10977 | Merged (30ca87f7ef); **works** at `1d2a12c20f`. Not covered: a page that closes with more waiting events than fit loses the rest |
| SHOW-18 | A `once` event of a person does not come from the browser | fix session "pages" | #10999, #11000 | Merged (bf42b683e0, c7d6902847); **works** at `db9bcb85f0`. Found on the way: item 30 |
| SHOW-17 | A plain input that nothing reads breaks browser handlers | fix session "pages" | #10974 | Merged (e0765889db); **works** at `db9bcb85f0` |
| SHOW-16 | A tab value that a handler writes after reading stored rows is lost | fix session "pages" | #11018 | Merged (db9bcb85f0); **works** at `db9bcb85f0` |
| SHOW-15 | Tab values are lost | fix session "pages" | | In work |
| SHOW-19 | A profile or home in use refuses a press | fix session "keep plans" | #10959 | Review findings being fixed |
| SHOW-20, SHOW-21 | Unread wishes cost much; a wish in a part of a page | fix session "keep plans" | | 21 building, 20 next |
| SHOW-23 | A file of another space is not shown | fix session "removed instances" | #11023 | Open; answered: a file that only another server's answer names is delivered |
| SHOW-24 | Storing a file of another space stops the space | fix session "removed instances" | #10975 | Merged |
| SHOW-43 | The front page (root) of a space cannot read or embed another instance; its whole page is refused | fix session "removed instances" | | After SHOW-23. Item 25 is another fault: its pages are not roots |
| SHOW-25 | Private text in an avatar or a copy button empties the page | fix session "removed instances" | #10953 | Merged (6159923ef5); the avatar **works** at `0c0cebf9be`, and the compiler refuses declared private text in a copy button. Text of another space still takes the page away: item 31 |
| SHOW-51 | A person who may not read a private list gets no page at all, also when the names are plain text | Showcase builder, with item 29 | | Berni decided on 24 December: a strict list shows one line "Not shown to you" in its place, unless the pattern declares `skip`. Test pattern: [`retests/private-avatar`](cases/retests/private-avatar), opened by a person who is not a baker |
| SIDE-1 | A home does not open after a list is added | fix session "homes" | #10901 | Green |
| SIDE-18, SIDE-20 | Name the limit that stopped a page; hide a sub-pattern | fix session "pages" | #10909, #10911 | Both merged (#10909 as 1817dc6e53) |
| | A stored list passed to a child pattern | fix session "pages" | #10908 | Merged (9641771a40), and works |
| SIDE-21 | A refusal is out of view on a long page | fix session "refusals" | #10952 | In work |
| SIDE-22 | The message of a handler that throws is not shown in the browser | fix session "pages" | #11015 | Merged (98e310d9d2); **works** at `db9bcb85f0` |
| SHOW-35 | A reader's button cannot send a verb that `cf call` can | fix session "button fixes" | #11055 | Merged (fcc3132c2e); **works** at `db9bcb85f0` |
| | A daily budget for model calls | "model call budgets" | | Specification being written |

The runtime review's own work that touches the same places: page leaks (#10891: `lower/data.rs`, `lower/view.rs`, verify,
`render/targets.rs`, shell), agent text (#10852: labels, server events), the clock and the removal of the effects engine
(`store/src/log/mod.rs`, server), the device key (shell, sign-in), and SIDE-17 (server directory).

**Builds to avoid:** `main` from #11029 (dcaf6cf9d0) up to `4bf73ba836` refuses a press that stores a field of the type
`PerSession<string | undefined>`, so typed text is not saved. #11084 (d0e769e53d) repairs it.

## How we work

1. **Claim** an item before any work: write its owner and branch in the table and the files you expect to change under
   *Files* of the item, set the note to "reproducing", and push. Work in a worktree from current `origin/main`, not on this
   branch. First run the item's test patterns on `main`. If the fault is gone, write the commit in the note and take the
   next item.
2. Follow `AGENTS.md` and the `writing-code` skill. One item is one pull request, unless the item says otherwise. The
   specification, `docs/common/patterns/compiled.md` and the tests change in the same pull request.
3. **Hand over** when the checks are green, the `cf-review` skill has been run and every comment is answered: fill in the
   row, push, and post a comment in the Topic with the item, the pull request, the head commit, and what differs from the
   spec and why.
4. The confirmer builds that commit and goes through the *Confirm* list itself. It ticks the boxes that passed, and answers
   in the Topic with "confirmed", or with each line that failed and what it saw.
5. **Merge** after "confirmed", when the head commit is still the confirmed one, or differs only by a merge of `main` without
   conflicts and the checks are green again. A pull request that raises a major tradeoff waits for Berni.
6. If a spec here is wrong or incomplete, ask in the Topic before building something else. A changed spec is committed here.
7. On this branch, change only this folder. Pull with rebase before you push, and never force-push.

**Security faults may be described here**, in the Topic and in the pull requests, with their reproductions. Berni decided this
on 23 December: the product has not launched and has no users outside the team's own network. Never write down keys,
credentials or a person's data.

Rules for every item:

- A value that a person may not read must not become visible through a new attribute, style, event field or error text. Each
  new place for a value gets the label check that a computed `style` has today, and a test for it.
- What the compiler accepts, the plan verifier and the browser accept too. A value that is only known in the page and is
  refused there leaves out that one attribute and reports it. It never empties the page.
- Show the change in `cf test` as well as in a browser.
- Test with keys, a port and a store of your own, and pass `--key` to every `cf` command.

The specs were written against `main` at `22201c8d80`.

## Batch 1

Items 1 to 3 repair faults in the server. Items 4 to 7 are the features that most patterns missed. They change the same files
(`runtime/core/compiler/src/types/jsx.rs`, `lower/view.rs`, `runtime/client/src/render/renderer.ts`), so they are built one
after another. Items 1 to 3 can run beside them.

### 1. Let every visitor in

Test patterns and steps: [`cases/1-new-visitors`](cases/1-new-visitors).

**Files:** `server/src/exec_core.rs`, `server/src/exec_core/columns.rs`, `demand.rs`, `seed.rs`, `projection.rs`, `roots.rs`, `world.rs`,
`server/src/directory/application/mod.rs`, `server/tests/gesture_delivery.rs`, `server/tests/support/gesture.rs`,
`docs/common/patterns/compiled.md` and `docs/specs/compiled-row-runtime/05-data-model.md`. #10932 changes `roots.rs` (`impl WishInputs`) and
`projection.rs`, #10901 changes other places in `roots.rs`, and #10821 changes `projection.rs`.

**Where to look first,** from reading and not from a run: `attach` in `server/src/exec_core/roots.rs` gives a wish an absent
value only if the home is recorded as `Unregistered` and the session is unrestricted and has no read grant. In any other case
without a usable home it supplies no value. This would explain the case with a profile wish and not the one with a `PerUser`
value, so expect two causes. Also see `Refusal::Missing` in `projection.rs`.

**Fault.** In a pattern with one `PerUser` value that has a default, the first new visitor sees the page and later ones get
"Pattern subscription refused", also after a reload and a restart. A page with a profile wish and no `PerUser` value refused
all five visitors, the first included. This stops every pattern that is shared by a link.

**Build.**
- A missing `PerUser` row reads as the field's default for every visitor. Reading it stores nothing.
- A visitor whose home offers no profile gets the page with the wish absent.
- The second cause, an offer that exists and does not fit or cannot be read, is item 23.

**Confirm.**
- [x] `1-new-visitors/main.tsx`: six new people open the page one after another, then all reload. Nobody is refused.
- [x] `profile-wish/` with `picture?: BlobRef` added to its profile: the same with six people, three with a profile and three
  without. The unchanged page belongs to item 23.
- [x] The server is restarted and all twelve open their page again.
- [x] Bar 42 without the script that stores values for people first: six new people get in.
- [x] One person's `PerUser` value is not visible to another in the page or with `cf read`.

**Confirmed at `dd7a842f75`** with an optimized build, a new server and twelve people in Chrome, three of them with a profile.
- `1-new-visitors` with six people and `profile-wish` with six others: all got in, one after another, and all twelve again
  after the server started anew.
- Bar 42 without its script: six people got in, and the three who opened it again after the restart.
- A page for people who may only read: five got in, and the three who opened it again after the restart.
- A personal text is in its owner's page and `cf read` only. Four other people, among them the owner of the space, get the
  default.
- Control: `main` at `dec2a34013` refuses the second person on two of these pages. The fixed build then lets them in on the same
  data, and a value stored before is kept.

### 23. A wish that does not fit leaves the rest of the page

Test patterns: [`cases/1-new-visitors/profile-wish`](cases/1-new-visitors/profile-wish).

**Files:** `exec/src/wish/mod.rs`, `exec/src/eval/query.rs`, `server/src/exec_core.rs`, `server/src/exec_core/roots.rs`,
`outbox.rs`, `projection.rs`, `diagnostics.rs`, `server/src/directory/application/event.rs`, the tests
`exec/tests/execution/wishes.rs` and `server/tests/space_admin_wire.rs`, DATA-93 and T-DATA-24 in
`docs/specs/compiled-row-runtime/05-data-model.md`, LANG-114 in `02-pattern-language.md`, and `docs/common/patterns/compiled.md`.

**Fault.** The page declares a profile with two fields, and Home's record has a third, `picture?`. The shapes do not match, and
the whole page is refused with "Pattern subscription refused", for people with and without a profile. The log says only
`HostError`.

**Build.** A wish has three states, and a page can tell them apart.
- *Absent* (`undefined`): only where the space or the home says that it offers no such value. LANG-114 requires this, because a
  page offers to make a profile exactly then.
- *Unavailable with a reason* (DATA-93, VIEW-79): the offer has another shape, may not be read, or cannot be loaded.
  This also holds for an optional wish. An expression without a guard shows nothing at its own place, and the rest of the page is
  shown (LANG-92). `isUnavailable` and the other guards see it. #10884 already shows the rest of a view when a value in it
  fails, so look there first.
- *There.*
- For handlers, keep what `main` does until Berni answers. #11056 also refused each event whose handler takes an optional wish
  that the caller may not read, so an agent limited to one space could no longer call such handlers.
- The server logs the plan, the number of the input and the reason, such as `input=3 reason=shape`. It does not log the name of
  the wish, because an operator reads the log and the name is text of the pattern's source. The page's author sees the reason
  too, where one is shown today.
- The branch `claude/part-lookup` (SHOW-21) changes how a wish in a part of a page is found. Compare before you start.
- The reason tells a reader nothing about data that they may not know of (VIEW-79 and the rules after it): "may not be read" and
  "is not there" look the same to a person who may not know the difference. A wish for a value of the home and one for a value
  of the space behave the same.
- If this turns out to be much larger than one pull request, say so in the Topic first. Do not use "absent" in between.

**Confirm.**
- [x] `profile-wish/main.tsx`, unchanged: people with a complete Home, with and without a profile, open the page and reload it.
  "The next rehearsal" is shown and the name is empty.
- [x] With `picture?: BlobRef` added, the name of a person with a profile is shown, and a person without one reads as absent.
- [x] A page that offers to make a profile does not offer it to a person whose profile does not fit.
- [x] When the home changes to a shape that fits, the open page shows the value.
- [x] The log names the plan, the input's number and "shape", and no text of the pattern. The number leads to the right wish in
  a page with two wishes.
- [x] The same cases with a wish for a value of the space.
- [x] A person who may not read the offered value cannot tell from the page or from `cf read` whether it exists, unless the
  policy lets them know.
- [x] A page whose list filters by the wished profile keeps its page, list included, for a person without a profile. For a
  profile of another shape the whole page is still lost; that is item 29.

**Result at `59cb79d9d3`** (own server, Chrome, three people). All points but the log passed. At `eeb85089c1` the
item's code for views and handlers is the same. Its check in `exec_core/outbox.rs` is gone, because `main` deleted that unused
file (#11171). Effects were not checked here.
- **Repaired since: a home wish that does not fit was not logged.** `take_misfits` is called only in `server/src/exec_core/projection.rs`. A
  page that wishes from the home is composed in `server/src/directory/application`, which never reports the misfits. The
  unchanged `profile-wish` page shows its text to all three people and leaves no line in the log. This is the case that SHOW-41
  was about. For a wish from the space the line is there, and its number is the one in the page's `.lock`, also with two such
  wishes on a page.
- A new shape on an open page was checked with a value of the space, and with a profile that was added to a home. A home's root
  follows the system's source, so its shape was not changed here.

**Result at `f034f2df12`:** the log is right for a home wish too, for a page and for an event. Each misfit is there once per start
of the server, its number is the one in the page's `.lock`, and no name of a wish is in it. The rest of the list was not repeated
at this commit. No test covers a wish without a value in the answer to an effect. By the code, it takes the same path as a press.

### 24. A page can wish for some of the fields of a record

**Why.** Without it every page must repeat Home's profile record exactly, and a new field in Home breaks all of them. DATA-34 lets
a source export fields that the reader does not ask for. #10872 builds this for exported values that are read through an
`InstanceRef`, and leaves wishes exact.

**Build.** After item 23, because both change how a wish is matched. Use what #10872 added, and no second matcher:
`field_result` and `copies_field` in `verify/src/plan/member_query.rs`, and `bare_fields` in `exec/src/eval/member.rs`. DATA-93
now says that a wish takes the whole value of a field, so that sentence changes too. Apply the matching by name to wishes: extra fields in the offered record are left out, a missing or
retyped field is item 23's "does not fit". The label of each delivered field stays as #10872 defines it.

**Confirm.**
- [ ] `profile-wish/main.tsx`, unchanged, shows the name of a person who has a profile.
- [ ] A field that is added to Home's record later changes nothing for an open page.

### 2. Keep buttons working after an update that adds a field

Test patterns and steps: [`cases/2-new-field`](cases/2-new-field).

**Files:** as in #10898: `server/src/exec_core/install.rs`, `seed.rs`, `roots.rs`, and `server/src/directory/application/`.

**Fault.** An update adds one stored field with a default, and `cf save` answers `committed`. From then on every handler that
writes the field answers `not-found`, for everybody and for good. A new instance works.

**Before building.** The steps create the instance with `cf instantiate --root` and no bindings. The open #10898 repairs this
symptom for exactly that case, and says that other instances were not affected. Run the steps on that branch, and once more
with an instance that is not a root. If #10898 repairs every case, this item is only the *Confirm* list, run on #10898.

**Build** what is left: after an update, a handler and a view read a new field as its default, and a handler can write it, in
all three scopes. Instances that are already broken work again without another save. If an update would make a handler fail,
`cf save` refuses it and names the field.

**Confirm.**
- [ ] Each second version of the counter (a new field in each of the three scopes, one that is also shown, and one
  without a new field) answers `committed` to `add`, for a root and for another instance.
- [ ] An instance broken by the old server works after the server is replaced, with its old values intact.
- [ ] The page is open during the update and its button works afterwards (with item 8, without a reload).

### 3. Show a stored file on a page that knows its reader's profile

Test patterns: [`cases/3-stored-file`](cases/3-stored-file).

**Files:** `server/src/exec_core.rs`, `http.rs`, `queue/worker.rs`, `directory/engine.rs`, `directory/files.rs`, `directory/mod.rs` and
`directory/application/bindings.rs`, `server/tests/files.rs`, `server/tests/support/client_server.rs`, `server/README.md`,
`client/src/render/files.ts` with its test, and EFFECT-59 in `docs/specs/compiled-row-runtime/10-effects-and-agents.md`.
No open pull request is known to change `directory/files.rs`. Item 1 also changes `exec_core.rs`.

**Where to look first,** from reading and not from a run: `fetch` in that file makes a new `Demand`, releases the view again
and serves the file only if that succeeds. Every failure there becomes "not found", and nothing in `fetch` loads the reader's
home or waits for it. `server/src/directory/routing.rs` calls `load_home` before it serves a page with such a wish. Compare
the two.

**Fault.** A page with a profile wish shows the person's name, and every stored picture and sound on it stays empty:
`/api/fetch` answers 404. Most patterns that show people also store files.

**Build.** The access check decides on the same inputs as the page that the person sees. If an input is not there yet, it
waits for it, with a limit in time, and then answers "try again" and not "not found". It never answers with the file before
the check has succeeded. A file of *another* space is other work and not part of this.

**Confirm.**
- [ ] `3-stored-file/with-profile`: all five players have their file, for a person with a profile and one without.
- [ ] A person who may not read the row that names the file gets no file and no sign that it exists.
- [ ] A file whose row is removed is refused afterwards.
- [ ] In Bar 42, a second person plays a recording that the first uploaded.

### 22. An embedded view stays inside its own area

**Changed on 23 December.** Berni finds the embedded view of #10891 (`cf-space-view` and the check in the shell) too complex,
and it is taken out. Any pattern will place an instance as `{ref}` in JSX, and the one core of the tab draws it in the same
tree, also from another space or server. The separate mount by the shell goes away, and this fault with it. The session of
#10891 builds that. The *Confirm* list is for the new way. That a pattern can cover the view it embeds is a finding of its own
in the runtime review. The confirmer keeps the browser cases.

**Files:** `shell/src/row/space-view.ts` as in #10891, its browser tests, and CLIENT-134 in
`docs/specs/compiled-row-runtime/09-client-and-rendering.md`. The session that owns #10891 fixes this in #10891. It merges
before items 4 and 5.

**Fault.** An embedded instance with a button of `position:absolute;left:0;top:0;width:3000px;height:3000px;z-index:1000`
covers the pattern around it and takes its presses. `main` has the fault too, in `mountInlineSpaces` in
`shell/src/row/panels.ts`. #10891 moves that code to `space-view.ts`, so check that no other place embeds a view there.

**Build.**
- `contain: paint` on the container that the shell makes.
- CLIENT-134 says that an embedded view cannot draw over what surrounds it or take a gesture from it.
- The browser's top layer (`showModal`, `popover`) is not clipped by this. Find out whether a pattern can open something there
  without a gesture in its own view. If it can, it still covers the parent: say so in the pull request and in the Topic.

**Confirm.**
- [ ] A browser test in which the inner button is larger than its view and the outer pattern gets its own press. The test
  fails without the clip.
- [ ] The same with `position:fixed`, and with a view inside an embedded view.
- [ ] A select, a menu, a popover, a dialog and a review dialog inside an embedded view open where they should and can be used,
  both the kind drawn in the page and the kind in the top layer. What is cut off is listed. (Select and dialog: run in Chrome.
  Review dialog: checked by reading. A menu drawn in the page is cut off at the edge, as #10891 says.)

### 4. Shapes and colors in a drawing follow data

Test patterns: [`cases/4-drawing`](cases/4-drawing).

**Files:** `compiler/src/types/jsx.rs`, `compiler/src/lower/view.rs`, `verify/src/plan/sections.rs`, `client/src/render/renderer.ts`, `base/pattern-language/src/jsx-runtime.ts`, `client/src/render/svg.ts`, `verify/vectors/svg.json`. #10891 and #10953 change most of these, and #10875 changes `lower/view.rs`. Start from their branches or after they are merged, and say which in the note.
The builder also expects to change `compiler/src/lower/view/style.rs`, `compiler/tests/lowering.rs`, `verify/src/plan/tests.rs`,
`exec/tests/execution/editors.rs`, `client/src/render/template.ts`, `sinks.ts` and `change.ts`, `client/README.md`,
`docs/common/patterns/compiled.md` and `docs/specs/compiled-row-runtime/09-client-and-rendering.md`.

**Why.** Seven patterns. Two Sleeves draws 1,586 fixed drawings for one chart. The compiler now says that a drawing is static
(#10937), so the change is deliberate and starts from there.

**Build.**

```jsx
<svg viewBox={`0 0 ${width} 620`} role="img" aria-label={`Map of ${year}`}>
  {lines.map((line) => <path d={line.path} stroke={line.color} strokeWidth={line.id === s.chosen ? 6 : 3} />)}
  {s.ring && <circle cx={s.ring.x} cy={s.ring.y} r="9" fill="none" />}
</svg>
```

- Computed values in `d`, `points`, `viewBox`, `x`, `y`, `cx`, `cy`, `r`, `rx`, `ry`, `x1` to `y2`, `width`, `height`,
  `fill`, `stroke`, `stroke-width`, `opacity`, and in `aria-label` and `aria-hidden` of a drawing.
- `.map`, `cond && …` and `a ? b : c` over shapes inside `svg` and `g`.
- The elements `ellipse`, `polyline` and `polygon`, which the browser already draws. The attributes `fill-opacity` and
  `stroke-opacity`, from 0 to 1.
- The same values are accepted as today. Extend `runtime/core/verify/vectors/svg.json` and run it for computed values too.
- No limit of its own for the length of a computed `d` or `points`. The general limits of a page still hold and are named.
- Still refused: event handlers in a drawing, `use`, `image`, `foreignObject`, `text`, gradients, any `url(…)`.

**Not in this item.** `transform` (item 5) and words in a drawing (item 12).

**Confirm.**
- [x] All patterns in `cases/4-drawing` compile, pass `cf test` and draw in Chrome.
- [x] A value that changes in another window changes the shape, and the other shapes keep their elements.
- [x] A computed `fill` of `url(#x)`, a `d` with a letter that is not a command, and a `cx` that is not a number each leave
  out one attribute. The rest of the page stays, and the console names the attribute.
- [x] A private value in `fill` or `d` is refused for a person who may not read it, as it is in `style`.
- [x] The confirmer rewrites the Two Sleeves chart with one drawing per round, and compares elements and time to first drawing on the same
  build: at most a quarter of the elements, and not slower.

**Result, 24 December, `1ce6a62552` in Chrome.** The chart alone, 108 rounds on two sleeves: 1,188 elements in place of 5,076.
Median time to the first drawing over 12 loads each: 1.04 s in place of 1.27 s, on a busy machine, so the time is only a rough
comparison. The two pictures differ in 288 of 738,560 pixels. A round that another person changes is drawn in the open page in
both. My first version built a path of up to 2,800 characters for each round in the browser, and the page named its limit
("fuel", 1,048,576). Short computed blocks under one fixed outline draw the same picture.

### 5. Turn, move and scale

Test patterns: [`cases/5-transform`](cases/5-transform).

**Files:** those of item 4, and `client/src/render/css.ts`.

**Why.** Nine-Part Machine shows a crank as eight drawings. Line 4 cannot turn its labels.

**Build.**

```jsx
<div style={`transform:rotate(${s.turns * 45}deg);transition:transform 0.6s`}>
<g transform={`translate(${x} ${y}) rotate(-45)`}>
```

- In `style`: `transform` with a list of up to 8 of `translate`, `translateX`, `translateY`, `scale`, `scaleX`, `scaleY` and
  `rotate`, fixed or computed. Lengths as in `left`, angles in `deg`, `turn` or `rad`. `transform-origin` with keywords,
  lengths and percentages. No `matrix`, no 3D functions, no `var()` inside a function in this step.
- In a drawing: the attribute `transform` with `translate`, `scale` and `rotate`, in SVG's own notation without units.
- `transform` is allowed in `transition`. With reduced motion it is dropped, as `left` is today.
- **Safety, decided on 23 December.** There is no check of what a person can see around an embedded view, and none will come:
  an instance will be drawn in the same tree as the page that places it. So `transform` is judged by itself. It must not let a
  pattern do more than `position:absolute` with a large size, `z-index` and `opacity` lets it do today. On `main` at
  `dec2a34013` such an element, 6,000 pixels wide and high, does not cover the shell's navigation
  ([`cases/5-transform/cover`](cases/5-transform/cover)).
- An embedded view cannot be inside a drawing. Add a test that says so.

**Confirm.**
- [ ] `rotate-constant.tsx`, `rotate-from-data.tsx`, `svg-rotate.tsx` and `rotated-text/` work in Chrome.
  `keyframes.tsx` is still refused, with a reason.
- [ ] The crank turns through 360 degrees and goes on in the same direction at 405.
- [ ] With reduced motion the new angle appears at once.
- [ ] With `scale(50)`, `translate(-2000px,-2000px)` and `rotate(45deg)`, fixed and in a transition, a pattern covers none of
  the shell's own controls: navigation, sign-in, the message after a refused press, and a review dialog. Each takes its press.
- [ ] Inside an element with `transform` these still open where they should and can be used: a
  select, a menu, a popover, a dialog and a review dialog. The review dialog has its own
  size and direction, whatever the pattern does around the button that opens it.
- [ ] The confirmer replaces the eight crank drawings by one.

### 6. An event arrow can use what the event sends

Test patterns: [`cases/6-event-arrow`](cases/6-event-arrow).

**Files:** `compiler/src/lower/view.rs`, `compiler/src/types/jsx.rs`, `client/src/render/renderer.ts`, `base/pattern-language/src/jsx-runtime.ts`.

**Why.** `onClick={(e) => …}` answers "use a parameterless event arrow" (`lower/view.rs:510`). So an author cannot combine
what the person entered with what the view shows. Bar 42 lost the bar number of an uploaded file, and Two Sleeves and Nine
Assumptions could not send a typed text with a value of the row.

**Build.**

```jsx
<cf-file oncf-files={(e) => attach({ files: e.files, bar: s.chosen })} />
<input onChange={(e) => rename({ row: row.id, name: e.value })} />
```

- One parameter, whose type is what that element's event sends (`sent_data` in `types/jsx.rs`). The arrow passes a value
  of the event on as it is, to any field of the argument of its one call. Other fields can use the view as before. A
  computation with a value of the event is refused, and the error says to compute in the handler. Every event that sends data
  has this.
- The shape is the one in `sent_data`, so `e.message` and `e.files`, and `e.detail.from` for the selection of `cf-code-editor`.
  The declared types say the same. State it in the guide.
- This replaces `forwards_message` in `lower/view.rs`, which accepts only `(event) => send(event.detail)` on `cf-message-input`.
  `patterns/apps/bookmarks` and `client/integration/review.rs` use that and change with it.
- A value that the person entered keeps the integrity that a directly bound handler gets for it. A value from the view gets
  none from the gesture. This may be a question for CFC: classify it with `docs/development/cfc-spec-correspondence.md`.
- An event that sends nothing gives the present error and names the events that do send data.

**Confirm.**
- [ ] `cases/6-event-arrow` compiles, runs in `cf test` and in Chrome.
- [ ] Bar 42: a file added while bar 42 is open belongs to bar 42.
- [ ] `cases/6-event-arrow/typed-note.tsx`, with an arrow in place of the bound handler: the form's text is saved. With
  `s.saved` in place of `e.message`, the pattern is refused, because the form does not disclose `s.saved`.

### 7. Where a press or a drop happened

Test patterns: [`cases/7-position`](cases/7-position).

**Files:** those of item 6, and the test runner.

**Why.** This removes the invisible frame of Oven 2 and the 31 invisible drop zones of Line 4. It needs item 6.

**Build.**

```jsx
<button aria-label="The bakery. Press where the pin belongs."
  onClick={(e) => openForm({ x: e.fractionX, y: e.fractionY })}>
```

- `onClick`, `onPointerDown`, `onPointerUp` and `onPointerMove` on native elements send `fractionX` and `fractionY`: the place
  inside the element *that has the handler*, from 0 to 1, limited to that range.
- They do not send the size of the element, because the size follows from the text that the element shows, and that can be
  private. For the same reason `onPointerMove` no longer sends `x` and `y`: with the fractions, two of them give the size. No
  showcase and no pattern in the repository uses them.
- Both are optional. A press with the keyboard or by a screen reader has no place, and then they are absent. They are
  never invented. The handler takes `x?: number` and handles a press without a place, for example with `e.x ?? 0.5`. The
  arrow computes nothing (item 6). If the handler's field is not optional, the compiler refuses the arrow and says to write
  `x?: number`.
- They are right when the person pressed a child of the element, when the page is scrolled or zoomed, and when the element is
  turned or scaled (item 5).
- New names, because `offsetX` in the DOM is measured from the element that was hit, and `x` is already the window's.
- `cf test` can press at a place: `presses(button("The bakery"), { at: [0.25, 0.8] })`, and without one the values are absent.
- The guide says that a place needs a second way for people who do not use a pointer.

**Open problem.** The fractions alone still say something about the layout, and they carry no label. If a press on a button
also reaches a handler of the element around it, two presses give the width of the button relative to that element, and so
roughly the length of a private name on it. The person who presses may read the name, but does not see that its length is
stored. This follows from the calculation; nobody has tried it. A full repair gives a place the label of everything that the
element shows. It does not hold up this item. The pull request names it.

**Not in this item.** The drop (item 33). Holding a pointer that leaves the element, two fingers, the wheel, and strokes (item 11).

**Confirm.**
- [ ] `offset.tsx`, `bound.tsx` and `pointer.tsx`, adapted to the names, work in Chrome.
- [ ] The place is right within one pixel at 366 and 2,304 pixels width, scrolled, zoomed to 200 percent, on a child, with a
  touch on a phone size, and on an element turned by 30 degrees.
- [ ] Enter and Space on the button give a call without a place.
- [ ] The confirmer removes the frame of Oven 2. The pin lands as exactly as before, and a press right after loading is not lost.

### 33. A drop says which row was dropped, and where

Test pattern: [`cases/7-position/drop`](cases/7-position/drop).

**Fault.** `compiled.md` describes a dropped row under "Move a row by dragging it". `drop/documented.tsx` is refused: "the event
sends no detail". `oncf-drop` sends nothing.

**Build.**
- `oncf-drop` sends the row that was dropped, and the two fractions of item 7.
- The kernel accepts the row only if the page of that person shows it now, also when another part of the page shows it. It
  takes the label from there. It refuses every other row.
- The guide has a second way that needs no pointer.

**Confirm.**
- [ ] `drop/documented.tsx` works as the guide says, in Chrome with the mouse and with a touch on a phone size.
- [ ] Refused, and nothing is saved: a row that exists but that this page does not show; a row that only another person's page
  shows; a row of another space that the page does not show; and a row of another type.
- [ ] The answer to a row that exists and is not shown is the same as to one that does not exist.
- [ ] A private row that the person may read, dropped on a list that everyone reads, is refused as with a button, unless the
  handler declares what it releases.
- [ ] A row that another person removes during the drag: the event is refused or finds no row, and the page stays.
- [ ] Two lists that show the same row: the drop says the row, from either list.
- [ ] Line 4 works with one drop zone in place of the 31 invisible ones.

### 21. A page with a required wish can be the root of a space

Test patterns and steps: [`cases/21-required-wish`](cases/21-required-wish).

**Files:** to be named by the owner. Start after item 1. #10974 changes
`compiler/src/lower/function.rs` (`compact_state`) and not how a wish is stored.

**Where to look first,** from reading and not from a run: the loop in `compiler/src/lower/schema.rs` that builds each
`FieldDef` gives every scalar field a column and does not ask whether it is a wish. For an instance that is not a root,
`State::new` in `server/src/exec_core/composition/mod.rs` has a case for wishes. The row of a root goes through `seed_rows` in
`server/src/exec_core/seed.rs`, which has none, and `validate_values` in `store/src/schema/plan.rs` refuses it. Making the
column optional in that loop is not enough, because the type of the input is read from the same place.

**Fault.** `cf instantiate --root` answers `closing`, `restart` for a pattern with a required wish, and never finishes. The
server closes the space on each try. `cf check` and `cf save` accept the pattern, and it works when it is not the root. The
compiler gives the wish a required column in the page's own state, and the row of a new root lacks it. DATA-93 says that a
wish stores nothing, and the example under LANG-115 has a required home wish.

**Build.**
- A wish has no value in the page's stored state, or one that may be missing. Its declared type stays required for the type
  checker, and a list behind a required wish keeps its guard (`a_wished_instance_list_rechecks_the_parent_guard`).
- A required wish that nothing fulfills is unavailable with a reason (VIEW-79), and `isReady` and `isUnavailable` tell so.
- A new instance whose first row lacks a required field is refused before anything is stored, with the name of the field. The
  space stays open. This holds for every cause, not only for a wish. If it turns out to be large, make it a second pull request.

**Confirm.**
- [ ] The root and the other instance of `main.tsx` are made, with `"space"` and with `"home"`, and show that nothing is offered.
- [ ] When the space or the home begins to offer the value, the open page shows it, and after a restart too.
- [ ] `patterns/examples/summary-index-tester` works as the root of a space.
- [ ] A binding for the wish still takes precedence over the wish.
- [ ] A space in which this failed before can be used after the update.
- [ ] A required wish works in a child pattern, and beside a `PerUser` field whose row is made for each person.
- [ ] An instance made with the old plan, with the required column, takes the update. So does a change from an optional to a
  required wish and back.
- [ ] A root that is refused gets one error, and not `closing` on each try.
- [ ] `PLAN_CHANGES` in `compiler/src/version.rs` has a line for the changed plan.

### 25. A button can use an action of an instance of which the page shows nothing else

Test patterns and steps: [`cases/25-action-only`](cases/25-action-only).

**Fault.** A page holds a reference to another instance in the same space, and its button calls an action of that instance.
When the page also shows a value of the instance, the press works. When it shows nothing of it, the press is refused with
"This action is not allowed by the space's policy." `cf check`, `cf save` and `cf test` say nothing about it.

**Cause.** Not found. The refusal is raised while the handler of the page runs (`report(…, "evaluate", …)` in
`server/src/exec_core.rs`) and is an error of the host, not of a policy. My guess is that only an instance that the page
reads is made ready for the event. Start with the callers of `compose_inputs` in `server/src/exec_core/provider.rs`.

**Build.**
- An action can be called through a reference that the page holds, whether or not the page reads anything else from it.
- An error of the host is not reported to the person as a decision of the space's policy.

**Confirm.**
- [ ] `action-only` works like `reads`, right after the server starts and later.
- [ ] It also works when the reference is a field of a list row, and when the instance has been replaced by another one since
  the page was opened.
- [ ] Somebody who may not write in the space is still refused.
- [ ] An action that needs the owner is still refused for everybody else.
- [ ] A reference to an instance that was removed gives one clear message, and the rest of the page stays.
- [ ] `cf test` gives the same answer as the browser for both folders.

### 26. A button in another view can use an action that also writes a tab value

Test patterns: `verb-with-tab-state`, now in [`cases/26-tab-value`](cases/26-tab-value).

**Fault.** The board's `finish` writes a shared field and clears a `PerSession` field. The board's own button, `cf call` and
`cf test` can use it. A button in another view cannot: "This action is not allowed by the space's policy." Without the line
that writes the `PerSession` field, the button works. I ran both on `eaf2a5ecd3`, which has #10874.

**Decided by Berni on 23 December** (passed on by the runtime review): the value belongs to the tab in which the button is
pressed. `PerSession` has one set of values for each tab, so this follows from it.

**Cause,** traced by the runtime review: two places in the server refuse the write and check no policy.

**Build.**
- The server accepts the write, and the browser applies it in its own tab.
- `cf call`, the board's own button, a button in another view and `cf test` all follow the same rule. The specification says it.

**Confirm.**
- [ ] The press in the view sets `free`, and the board says so.
- [ ] The pressing tab has the new value: a view of the board in the same tab shows it. Another tab of the same person, and
  every tab of another person, keep theirs.
- [ ] The board's own button and `cf call` do what they did before.
- [ ] `cf test` finds the difference if there still is one.

### 27. A refused press leaves the page as it is

Test pattern and script: [`cases/27-refused-press`](cases/27-refused-press).

**Fault.** Two people press at the same moment. The server refuses the later press with `evidence`, which is right, because the
words on that person's screen have moved to another list. That person then loses the whole page: "Pattern subscription refused".
Only loading the page again brings it back.

**Where to look first,** from reading: `onSubscriptionRefused` in `lib-shell/src/row/mount.ts` treats every refused
subscription as the end of the page, also when it is a later request of a page that is already open. I did not find which
request is refused or why. The server's log does not say either. Smaller patterns, in which one row leaves a list or moves to
a second one, keep the page (`one-paragraph.md`, case 1).

**Build.**
- Find the request that is refused, and correct its cause.
- A page that is open stays when a later request for it is refused, and asks again from the current state. It is replaced only
  when the person may no longer see it.
- The server writes a line with the reason when it refuses a subscription.

**Confirm.**
- [ ] The script keeps the page in 5 of 5 runs, and shows the new words and one message about the refused press.
- [ ] The person can press again at once, and what they typed elsewhere on the page is still there.
- [ ] A person whose access is taken away still loses the page.
- [ ] It also holds on a page that embeds another view, and for a refusal with `not-found`.

### 28. A row that uses many shared values is not refused as too large

Two pages that differ by one value: [`cases/28-shared-values`](cases/28-shared-values).

**Fault.** `works-62.tsx` compiles and `refused-63.tsx` does not: `main.tsx:1:1 [PLAN-7] invalid executable: Invalid(SizeLimit)`.
`cdacc08e42` compiles both. An older version of One Paragraph (1,193 lines) fails in the same way. Its row shows a fixed list,
and it compiles with 9 entries in that list and not with 10. At `cdacc08e42` it compiled with 40.

**Cause.** `effect_summary` in `verify/src/plan/effects.rs` refuses a function with more than 64 parameters. The limit is old.
Since #10885, `share_row_work` in `compiler/src/lower/view/shared.rs` moves work that all rows share into one function, and
each result that a row needs becomes a parameter of the row's function. Nothing there counts them. I confirmed the check with
a compiler that prints it. That #10885 is the change follows from its code and from the two builds. I did not build the commits
around it.

It is not the work limit of #10882. The most that a finished showcase uses of that is 73,259 of 1,048,576 units (Line 4).

**Build.**
- The limit stays at 64. The verifier keeps where a value comes from in a set of bits, with 64 places for parameters
  (`UNBOUND` in `verify/src/plan/effects.rs`).
- The compiler never makes a function with more parameters than the verifier accepts. When a row needs more shared values, pass
  them together as one record, or let the row compute the rest, as it did before #10885.
- A refusal of the verifier for a limit names the limit, and the compiler gives the line of the list. "Invalid(SizeLimit)" at
  line 1 of the entry tells an author nothing.

**Confirm.**
- [x] `refused-63.tsx` compiles, and so do rows with 70 values. Older builds refuse both (`0c0cebf9be`).
- [x] Rows with 62, 63 and 70 values show the right numbers in Chrome with 1,000 rows, compared with numbers that a separate
  script computes. They change when `names` changes, also on an open page.
- [x] The shared work runs once: #11100 measures 449,591 units of fuel for 63 values and 1,000 rows, and 32,593,340 if each row
  repeats the work. I did not measure the fuel again. The four pages with 1,000 or 500 rows opened in 1.5 to 2.4 seconds.
- [x] A filter with 70 shared values compiles and picks the right rows (`filter70.tsx`), also after a change on an open page.
- [x] 19 of the 21 entries of the showcases compile. The other two are both in Do You Know Anyone and fail for another reason:
  an unused function there passes a possibly absent value to `Number`. Newer builds also check unused functions. That is a
  repair for the page.
- [x] A function with 65 parameters (`params65.tsx`) gets an error with its line, the number 65 and the limit 64.

### 29. A list that uses an unavailable value is missing only at its own place

Test pattern: [`cases/29-list-with-unavailable`](cases/29-list-with-unavailable).

**Files:** `exec/src/eval/query.rs`, `exec/src/eval/member.rs`, `exec/tests/execution/failures.rs` and `wishes.rs`.

**Fault.** `s.saved.filter((r) => r.note === s.profile?.name).map(…)` takes the whole page away when `s.profile` is
unavailable. The list is a query of its own, and a query without one of its inputs ends the view. This holds for every
unavailable value, not only for a wish. A count of the same rows is missing at its own place, and the rest stays. #10884 did
this for values.

**Build.** A list, a lookup or an order whose input is unavailable is unavailable itself, with the same reason, at its own
place. The rest of the view stays. A view that repeats over it draws nothing there. `isUnavailable` can ask about it.

**Confirm.**
- [ ] The test pattern shows the heading, the count and a button that works, for a person with a profile of another shape.
- [ ] The same for a `sort`, a `find`, a list in a row of another list, and a list whose rows have buttons.
- [ ] When the value becomes available while the page is open, the list appears, and it goes again when the value does.
- [ ] A value that is withheld from the reader gives the same result, and the reason tells nothing about it.
- [ ] A handler that uses such a list is refused, and does not run with an empty one.

**Added on 24 December: built with item 31 and SHOW-51,** as changes 1.5 and 1.6 of the layering plans.
- [ ] A person who may not read a value gets equal bytes whether the value is there, absent or different. The same for a list
  with and without the private row.
- [ ] The owner still sees the value and the list.
- [ ] One page with a private value in a list, in a condition, in an attribute and in an embedded pattern: only these places are
  withheld, and the rest stays.
- [ ] `retests/private-avatar` opened by a person who is not a baker shows "Not shown to you" in the place of the list. With
  `skip` declared, the rows are left out.

### 30. A page shows that a call of `once` is done

Test pattern: [`cases/30-finished-call`](cases/30-finished-call).

**Fault.** `once(send, event).pending` stays true in the browser after the call is done, also after a reload. The stored value
that the call wrote is on the same page. `cf read` of the same page by the same person gives false. This holds for a call of
the creator and for `once<PerUser<…>>`, and for `pending` that is read in the view or through a constant. A page that says
"Waiting" while a call runs says it for good. Seen at `db9bcb85f0` in Chrome with three people, and at `1d2a12c20f` for the
call of a person, so the fixes of SHOW-18 did not cause it.

The cause is not known. I did not check `error`, `result`, or the values of `agent` and `fetchJson`.

**Build.**
- The page gets the same state of a call as `cf read`: waiting, then its result or its error.

**Confirm.**
- [ ] The test pattern opened by two people: "no" on all lines for the person's own call, and the line "Shown while it waits."
      is gone. The creator's call changes to "no" after the creator changes something.
- [ ] The value changes in a page that is open while the call finishes, without a reload.
- [ ] A call that is refused shows its `error` in the page.
- [ ] The same two states for a call in a `map`, and for `fetchJson` or `agent`.
- [ ] One person's result is not sent to another person's browser.

### 31. A copy button with private text of another space does not take the page away

Test pattern: [`cases/31-copy-from-another-space`](cases/31-copy-from-another-space).

**Fault.** A page in a shared space shows each person a line of a notebook that only they can open. With a `cf-copy-button`
for that line the whole page is "Pattern subscription refused" for the person who connected a notebook. Without the button
the same page shows the line. The pattern compiles without a message, because the privacy comes from the notebook's space
and the source does not declare it. Seen at `0c0cebf9be` in Chrome.

There is a second case, found by the builder: when the page is the root of its space, plain text is enough.
`<p>{s.mine.line}</p>` refuses the whole page for the person who may read the line. The same page that is not the root works.

**Build.**
- A person who may read the line sees the page and the text, at the root of a space and elsewhere.
- The page stays. Only the property that may not hold the value is left empty, as already happens in a nested pattern.
- The server's log names the component and the property.
- The same for every other component property that takes public data only.
- Not part of this item: whether a person may copy private text that they can read. That is a decision about the rule itself.

**Confirm.**
- [ ] The test pattern opened by the person with a notebook shows both lines. The button does not copy the text.
- [ ] The text is not in the data that the browser receives for the button's property.
- [ ] A person without a notebook sees the page as before.
- [ ] The compiler still refuses text that the pattern declares `Confidential`.
- [ ] The log names `cf-copy-button text`.
- [ ] A page with the line as plain text opens at the root of its space for the person who may read the line. Somebody else's
      page does not contain the line.

### 32. A page that got too large says so, and can be repaired

Test patterns: [`cases/32-too-large-page`](cases/32-too-large-page). `number` stores one number and makes a long text from it in
the view. `rows` is a plain list whose view does a little work for each row.

**Fault.** A press is saved, because the handler stays far below its budget. Then the view exceeds a limit, and the page is
"Pattern subscription refused" for everybody. The button that could make the data smaller is on that page. Seen at `1ce6a62552`
in Chrome:

| Page | Still opens | Refused | Limit that `cf read` names |
| - | - | - | - |
| `rows` | 2,400 rows | 2,800 rows | `value-bytes`, 33,554,432 |
| `number` | 64,000 pieces | 128,000 pieces | `value-bytes`, 33,554,432 |

- `cf read` names the limit. The page does not, although #10909 passes on a limit that the server names. The server's log says
  only `error=Limit`.
- After the rows are removed with `cf call`, a page that was open stays refused until it is reloaded.

2,800 short rows are a list that a pattern can reach in ordinary use.

**Found by the review session in the code of `main`.** `value-bytes` counts every value that one evaluation makes, and never
subtracts what is no longer used (`exec/src/runtime/machine.rs`). Splitting, cutting and joining the text costs about 12 KB for
each row.
#10909 leaves out one case, a page that is the root of its space. The test pages above are not roots, so there is more to find.

**Build.**
- The page names the limit, for a person who may learn it (READ-20), in the first load and in an open page. The log names it too.
- A page that was open shows the pattern again by itself when the data is small enough.
- Measure what the evaluation of `rows` holds at one time. If it is far less than 32 MB, count what is in use and not every
  value ever made.
- A page already names a limit that the browser reaches ("reached the limit “fuel”"). The same is missing for a limit that the
  server reaches.
- Not part of this item: showing the rest of a page when one part is too large. VIEW-79 says that a used-up budget makes the
  whole view unavailable. If that should change, it is a question for the specification.

**Confirm.**
- [ ] Both test patterns, grown past the limit in an open page and opened anew: each page names the limit.
- [ ] A person who may not see every row does not learn the limit.
- [ ] After `clear` with `cf call`, the open page shows the pattern again without a reload.
- [ ] The number of rows that `rows` can show, before and after.
- [ ] The log names the limit.

## Batch 2

Not to be started yet. The confirmer writes a spec for each when batch 1 is under way.

| # | Item | Patterns | Before it can start |
| - | - | - | - |
| 8 | SHOW-31. Pages that are open during an update subscribe again by themselves, and keep what was typed | Do You Know Anyone, Oat Milk Court | A small pattern that shows it |
| 9 | SHOW-30. A reference to a removed row reads as absent, as DATA-15 says. Today the page answers `not-found`, in two of three cases for good. [`cases/9-removed-row`](cases/9-removed-row) | Line 4 | **Not for the builder.** Being repaired since 24 December by a helper of the session "Row-runtime transition research plan", in `exec/src/client/image.rs` (labs#11204). **Left open there:** a `filter` or a sort that reads through a required reference, such as `l.task.done`, makes its own list unavailable when a task is gone. The rest of the page stays. With an optional reference and a test for it, the list stays. Whether a required one leaves the row out or keeps it is not decided |
| 10 | What a choice in the tab changes is shown at once, computed in the browser from values it already has. First step: `field === literal`, `field === row`, and a choice between two constants | Line 4, Nine Assumptions, Two Sleeves, Laundry, Snowed | A decision on which values may be sent for a comparison, because the page would then hold more than it shows |
| 11 | `cf-strokes`: draws by itself while the finger moves and sends one event for each stroke; can be used with the keyboard | Mika's Shop (removes its frame) | Item 7 |
| 12 | Words in a drawing, and `<use href="#…">` within the same drawing | Line 4, Bar 42, Two Sleeves | Item 4 |
| 13 | A page made from a page knows where it came from: `bindings={{ mother: self() }}`; its button has the author's words, and the person is taken to the new page | Cuttings, Line 4, Do You Know Anyone | |
| 14 | Lists of plain records in the interface of another page, and a view that repeats over them | Cuttings, Laundry, Line 4, Nine-Part | Compare with #10898, #10910 and #10872. At `db9bcb85f0` and `0c0cebf9be`, a verb that receives a reference to an instance through `cf call` (not tried from a page) refuses it with only `not-found` if that instance exports its stored list itself (`people: s.people`). With `s.people.map((p) => ({ … }))` it is accepted |
| 15 | Sound: `cf-tones` plays notes when its own button is pressed. A cue on a shared change comes later | Bar 42 (removes its frame), Mika's Shop, Nine-Part | Berni: who can mute, and where |
| 16 | Bring an element into view: `inView={condition}` | Bar 42, Oven 2 | |
| 17 | A press that declares what it releases, and "may be read after this event" | Do You Know Anyone, Oven 2, Mika's Shop, Laundry, Snowed, Oat Milk Court, Nine-Part | specs#158 |
| 18 | The hour and the time zone in a view, and an animation that starts at a given moment | Laundry, Shadow Line | the hour and the zone: #10932, #11014, #11031, merged. The animation is open |
| 19 | A notice in the person's home when an event names them | Do You Know Anyone, Oat Milk Court | A design |
| 20 | A view can say that a value is withheld, and from whom | Nine Assumptions, Oven 2 | A design with CFC |

## Cost, in parallel

These decide how many people can use one page. They need a measurement first and a design second, so they are not for the
same builder as batch 1.

1. **Views of other people's pages** (also top/4738). Each press evaluates the page again for each open page: about 0.03 s each in Shadow
   Line with 300 watchers. Evaluate the parts that do not depend on the reader once.
2. **Pages that read each other hold each other up.** In Cuttings one view took 0.6 to 1.2 s, and the linked spaces answered
   nobody meanwhile. Evaluate from a snapshot without holding the space, and skip a view if what it read is unchanged.
3. **The compiler's work limit.** Four patterns nearly reached it, and 56 boxes from a fixed list exceed it. Say which place
   costs most, do not count tests, and give the same result from every folder.

## For authors, whenever there is room

1. Describe people and profiles in `docs/common/patterns/compiled.md`.
2. `cf test`: two people with two profiles, controls inside child patterns, values through two linked instances.
3. Clear a text field after sending.
4. A waiting state inside labeled groups and in full-width pages.
5. Every compiler error has a place in the source.
6. The same component twice in one view says what to do, and not "use separate declarations".

## Run again by the confirmer

Run on `main` at `eaf2a5ecd3` with a server and people made for this. The browser was Chrome. What was still broken there
(SHOW-4, 29, 32, 33 in groups and lists, 35, and SHOW-44) was run again at `dec2a34013` and is still broken.

| Id | What | Result |
| - | - | - |
| SHOW-4 | A verb that also writes a tab value, pressed in another view | **Still broken.** Item 26 |
| SHOW-5 | A component that is given a list or an action | **Works** at `dec2a34013`, in the browser, also for a page that the older build stored |
| SHOW-14 | Fast typing or a held key ends the session | **Works** at `1d2a12c20f` ([`retests/held`](cases/retests/held)). 70 events, with the server paused for 4 seconds: the page stays, all 70 steps count, and the text and the slider keep their last value. At `dec2a34013` the same test lost the page each time |
| SHOW-8 | A view cannot read the hour or a time zone | **Works** at `1d2a12c20f` ([`retests/time-zone`](cases/retests/time-zone)), in `cf test` and in the browser. An open page went on to the next minute by itself |
| SHOW-2 | A field added to a record that another page reads | **Works** at `dec2a34013`: in `cf test`, and in a page that was open while the record got wider and narrow again |
| SHOW-6 | Saving the previous source again is refused | **Works.** Narrow, wide, narrow and wide again were all saved |
| SHOW-27 | After about 30 installations a save is refused | **Not seen** with 42 installations in one space, and no WAL message in the log |
| SHOW-28 | `cf save` says only `fault` when compiling takes too long | **Half done.** The server's log now names the deadline. `cf save` still says `"status":"fault"` with no reason |
| SHOW-29 | A part of a page cannot call a verb without arguments | **Still broken,** in both spellings |
| SHOW-32 | A refused signature replaces the page with an error | **Still broken.** Item 27 |
| SHOW-33 | No waiting state inside labeled groups, lists and full-width pages | **Still broken,** in all three. A plain button on the same page shows it |
| SHOW-34 | A board called from another view finds no profile of the caller | **Works** in the same space, three times right after a start of the server and once later. Found on the way: item 25 |
| SHOW-35 | A reader's button cannot send a verb that `cf call` can | **Works** at `db9bcb85f0`. A person who may only read pressed Vote, and the count went from 1 to 2 |
| SHOW-44 | A button cannot use an action of an instance of which the page shows nothing else | **Works** at `db9bcb85f0`, with and without another field shown |
| SHOW-16 | A tab value that a handler writes after reading stored rows is lost | **Works** at `db9bcb85f0` ([`retests/tab-value`](cases/retests/tab-value)) |
| SHOW-17 | A plain input that nothing reads breaks browser handlers | **Works** at `db9bcb85f0` in three cases ([`retests/unused-input`](cases/retests/unused-input) is one). The fix is in the compiler, so a pattern that an older build saved has to be saved again |
| SHOW-18 | A `once` event of a person does not come from the browser | **Works** at `db9bcb85f0` ([`retests/greeting`](cases/retests/greeting)). The greeting is there when a person first opens the page, once for each person. The page still says that the call waits: item 30 |
| SIDE-22 | The message of a handler that throws is not shown in the browser | **Works** at `db9bcb85f0` ([`retests/thrown-message`](cases/retests/thrown-message)). The message appears, and the next good press removes it |
| SHOW-1 | Calls into another space | **Works** at `0c0cebf9be` ([`retests/call-another-space`](cases/retests/call-another-space)). Two people pressed both buttons, one that calls through a handler and one that calls the verb directly. The page and the board both went from 0 to 6 |
| SHOW-25 | Private text in an avatar or a copy button empties the page | **The avatar works** at `0c0cebf9be` ([`retests/private-avatar`](cases/retests/private-avatar)): a baker sees the initials. A person who is not a baker still gets "Pattern subscription refused" for the whole page, and gets the same when the name is plain text, so this is not about the avatar (SHOW-51). A copy button with text that the pattern declares `Confidential` is refused by the compiler, which names the property and the value. **Still broken:** text of another space. Item 31 |
| labs#11099 | A lookup that only a part of a page declares | **Works** at `f034f2df12`. Two people each see their own name, from their home |
| labs#11108 | Letters disappear while a person types | **Works** at `f034f2df12`. 32 letters typed quickly into a tab value, three times, on a computer with a load above 200. None was lost |
| labs#11113 | A reader presses a button that calls another space | **Works** at `f034f2df12`. The person may only read the page's space. The count of the board went from 0 to 1 |
| labs#11115 | A new instance with a changed field closes the space | **Works** at `f034f2df12`. The event is refused with `unavailable`, the log names the pattern, an open page stays, and the next event is saved |
| labs#11199 | An address that a person typed opens as a link | **Works** at `e9e0837d5d` ([`retests/typed-link`](cases/retests/typed-link)) from `cf-input` and `<input>`, in a field and in a row, in a private and in a shared space, and for a second person in a shared one. **Not from `cf-message-input`**, because the verifier's list of text controls lacks it. labs#11212 adds it: run this again after that |
| labs#11023 | A picture from a person's profile on a page in another space | **Works** at `e9e0837d5d` ([`retests/profile-picture`](cases/retests/profile-picture)). The person and a second one both see it. The server must allow files: without `max_file_bytes` in its creation policy, an upload is refused with "Upload is not permitted" |

All finished showcases also compile at `0c0cebf9be`, and all 21 entries at `e9e0837d5d`.

SHOW-52 is new: the text field of a `cf-message-input` with an `aria-label` has no name for a screen reader. A `cf-input` with the
same attribute has one (`e9e0837d5d`, [`retests/typed-link`](cases/retests/typed-link)). Five showcases use the message field.

SHOW-28, 29, 33 and 52 are small and have no item yet. SHOW-35 has an owner, see above. Whoever takes one adds a line to the status table.

### 46. A handler bound directly to `oncf-selection-change` gets the selection, or is refused

**Fault.** An arrow takes single fields of the selection, such as `e.detail.to` (item 6). A handler that is bound without an
arrow gets nothing, because the browser does not send `detail` as a whole. Tried in Chrome at `ffffd9a0c0`: the policy refuses
every selection when it runs, and the compiler says nothing. A message of item 6 even advises "or bind the handler without an
arrow", which is wrong for this event.

**Build.** One of these, whichever is smaller:
- The handler gets the fields that an arrow can take.
- The compiler refuses the binding and names the arrow form.

**Confirm.**
- [ ] A handler bound directly stores the selection, or the source is refused with a message that shows the arrow form.

### 47. A child may read a field that only one handler writes

Test pattern: [`cases/47-child-reads`](cases/47-child-reads).

**Fault.** The page passes `s.title` to a child, and a handler of the child reads it. `title` is
`WriteAuthorizedBy<…, typeof add>`. The compiler refuses the page with PLAN-50, "expected a declared handler on
entry#default.title", although nobody but `add` writes the field. It compiles without `WriteAuthorizedBy`, and when no handler
of the child reads the text. Found by the builder, reproduced with a build of `e9e0837d5d`.

**Build.**
- A child may read such a field in its view and in its handlers.
- A child still cannot write it: neither directly nor through a verb that takes the field. That is refused as today, and the
  message names the child's handler and the handler that may write.

**Confirm.**
- [ ] The test pattern compiles. After "Add", a press on "Use" counts.
- [ ] A copy whose child writes `s.text` is refused.

### 48. A child with a handler may take an object written in place

Test pattern: [`cases/48-object-for-child`](cases/48-object-for-child).

**Fault.** `<Pair both={{ title: s.title, price: "x" }} />` is refused with PLAN-61, "invalid executable:
Invalid(InvalidBinding)", when a handler of `Pair` reads the object. When only the view of `Pair` reads it, it
compiles if the type of the input is a `type`. An `interface` is a reference to a stored row, so an object in its place is refused
in every case. The message says nothing that helps an author.

**Build.** The compiler passes the fields. If that is much work, the message names the line, the input
and the way that works. A handler of the child cannot take a value that the page computes, so the message says to send it with the
event. For an `interface` it says to declare a `type`, or to pass a row.

**Confirm.**
- [ ] The test pattern compiles, and a press counts. Or the message shows the way that works.

### 50. A pattern cannot cover the message of its own refused press

Test pattern: [`cases/50-covered-message`](cases/50-covered-message).

**Files:** `runtime/lib-shell/src/row/mount.ts` and the shell's styles.

**Fault.** When a handler throws, the page shows its message in `main > p[role=alert]`, beside the view and in the same layer. An
element of the pattern that is large and has a position lies over it. The person presses, and sees nothing. A press on the place of
the message presses the pattern's button again. Seen in Chrome at `8fc755ffa5`. The message after a refused space act
(`body > p`) is not covered.

**Build.** The message is above the view, as the navigation is. It stays inside `main` for screen readers, or is
announced as before. It takes no space in the pattern's layout.

**Confirm.**
- [ ] After a press on the large square, "Not today" can be read, and a press on the message does not press the square.
- [ ] The same holds with `transform:scale(50)` in the square's style once item 5 has merged.
- [ ] The message goes away as it does today.

### 51. A value from a row does not get the authorship of the person who presses

Test pattern: [`cases/51-shared-text-in-a-press`](cases/51-shared-text-in-a-press).

**Fault.** `onClick={() => st({ text: s.shared })}` sends a text that somebody else wrote, or a constant of the pattern. The
handler sees it as authored by the person who pressed. The server gives all arguments of an event one label,
`AuthoredBy` the sender (`runtime/core/server/src/exec_core.rs`, `supplied_label`). So `main` does it with a plain arrow too; item 6
only makes more such arrows possible.

**Why it matters.** A policy that accepts only what a person wrote accepts text that the person only saw. Another person can
write that text.

**Build.** The rule is decided in `docs/development/runtime-layers.md`, and the change is part of `docs/plans/runtime-layers/`:
change 5 of plan 3 and changes 1 to 3 of plan 4. The value keeps the label it has in its row, and a text that the person typed in
the same gesture is authored by the person. Nothing is built here. This entry holds the test pattern for those changes.

**Confirm.**
- [ ] One person shares a text. Another presses "Copy shared". The log does not say "authored by the sender".
- [ ] The same for "Copy constant".
- [ ] A typed text is still authored by the person who typed it.

### 52. The answer to a press does not wait for the pages of others

**Files:** `run` in `runtime/core/server/src/session/socket.rs`. `Live::release_frames` in `runtime/core/server/src/directory/routing.rs`
already puts the author's answer into the queue first.

**Fault.** The server puts the author's answer into the queue first, and then computes the pages of the others. But the author's
connection waits until all of that is done before it reads its queue. In the page benchmark on GitHub a vote in Lunch Poll
is answered after 40 ms alone and after 152 ms with ten visitors. It reads 308 or 1,728 rows.

**Build.** The connection sends what is in its queue while the event is still being handled. It still takes one request at a
time, in order. Nothing goes out to a person whose rights have ended in the meantime, and a reader that takes nothing still
holds the work back. labs#11331 reduces the work for pages that a press does not concern.

**Confirm.**
- [ ] "answer ms" of the vote with ten visitors is close to the value without visitors, in a run on GitHub.
- [ ] "visitors ms" is not worse than before.

### 53. A visitor who may not create spaces can sign in, or learns why not

**Fault.** Signing in through the web shell creates the person's Home. On a server where the person may not create spaces this
fails, and the shell gives no reason. Found with the visitors of labs#11368.

**Build.** The person can open the pages that they may read, without a Home. If that is not possible, the shell says that this
server does not let them create a space and whom to ask.

**Confirm.**
- [ ] A person without the right to create spaces opens a page that is shared with them and presses a control in it.
- [ ] Opening Home shows the reason.

### 54. The compiler refuses an element that no renderer has

**Fault.** `runtime/client/src/render/sinks.ts` names `cf-link-preview`, but nothing in `runtime/ui` implements it. The compiler accepts
it and the page shows nothing useful in its place. In Bookmarks the Remove button therefore cannot be reached with the mouse. Seen
in Chrome at `ffffd9a0c0`. Change 6 of plan 4 in `docs/plans/runtime-layers/` replaces the element in Bookmarks by a plain link.

**Build.** Saving a pattern that uses an element without an implementation fails, and the message names what to use instead. First
compile all patterns of the repository and the generated ones against it, and list what it would refuse.

**Confirm.**
- [ ] A pattern with `cf-link-preview` is refused with a message that names the plain link.
- [ ] Every pattern of the repository still compiles.

### 55. A page asks again when the server was too busy for its first view

**Fault.** The server answers `busy` when one computation sees a space at two versions, for example because somebody changes their
profile while a page that shows it opens. The browser took that answer to its first subscription as final. The page stayed empty and
said "Pattern subscription refused" until a reload. CLIENT-25 asks the client to wait the stated time and subscribe again.

**Confirm.**
- [x] With a page that reads 24 spaces, directly after the server started and while such a profile changes, the page appears: 17 of 17
  openings through the view that the server opens, 5 of 5 where the page subscribes itself, 0 of 4 before the change.

### 56. A page that opens slowly says that it is loading

**Fault.** While a page waits for its first view it shows the header and an empty page.

**Build.** If the page is still empty after half a second, the status line of the shell says that it is loading. It goes away with the
first content, and when opening ends without content.

**Confirm.**
- [ ] In Chrome, a page that opens within half a second never shows the line.
- [ ] On a first opening after the server started, the line appears and goes away with the content.

### 57. A press leaves before the page is computed again

**What happens now.** The browser computes the whole page before the event of a
press leaves, if the clock second has changed since the last paint. That is true
for nearly every press. On Two Sleeves this takes about 25 ms, and it changes
nothing, because the browser cannot predict what the press does.

**What it should do.** Time alone changes a page only at a known second: a row
or a label expires, or a date period ends that the page reads. The core already
reports that second to its host. A press that the browser cannot predict
computes the page again only after it.

**Done when** the event of such a press leaves without an evaluation of the
page, and a press after the deadline still sees the new state.

### 58. An answer does not send unchanged parts again

**What happens now.** An answer sends each embedded part of a page again, also
if nothing in it changed. The server can leave these parts out for a browser
that names the feature `mount-reuse`. The shell does not name it.

**What it should do.** The shell names the feature, and the benchmark counts the
bytes per press.

**Done when** a press on a page with embedded parts receives only the parts that
changed.

### 59. A page whose first connection breaks connects again

**What happens now.** If the connection breaks before the first view arrives,
the page stays empty until a reload.

**What it should do.** The page connects again and asks for its view, as a page
with content does.

**Done when** a page whose first connection is cut shows its content without a
reload, and starts no second worker.

### 60. An answer draws only the parts that changed

**What happens now.** After each answer the browser reads, checks and draws
every embedded part of the page again, also a part whose data is the same as
before. On Two Sleeves an answer costs about 24 ms of painting for this reason.

**What it should do.** The browser keeps the drawing of each part. It computes a
part again if its data or its place changed, if something it uses to decide what
the reader may see changed, or if a label or a date period ended since the last
paint.

**Done when** an answer that changes one part computes the page and that part,
independent of the number of parts, and a part whose label ended disappears.

### 61. A style text is checked once

**What happens now.** Each paint checks every computed style text again. The
server does the same when it composes embedded parts.

**What it should do.** The core keeps a limited number of accepted texts and
compares with them first. The check does not change.

**Done when** a second paint of a page checks no style text that the first one
accepted.

### 62. An arm of a condition takes only the values that it uses

**What happens now.** The compiler lowers `if`, `&&` and `?:` so that both arms
receive every value that the function has so far. In a plain function of a
module that a view calls, nothing removes the ones that an arm does not use. The
evaluator copies each of them and joins its label each time the arm runs.

**What it should do.** Each arm and each loop in such a function takes only the
values that it uses, as in a view function.

**Done when** the server executes clearly fewer instructions for a press on a
page whose view calls functions with conditions, and the results and their
labels are the same.

### 63. The evaluator needs fewer instructions for a step

**Fault.** The evaluator of the server and the browser executes about 680 machine instructions for each unit of fuel. About 20% go
into joining labels that are equal or cannot change, and about 20% into allocating and freeing small pieces of memory.
**Build.** Keep used vectors, share the results of common constants, do not copy the path of a frame for each arm, and skip a join
only where the kernel's rules say that it returns the same label. A join of a label with itself drops evidence that is bound to a
value, so equal labels alone are not enough.
**Confirm.** The same values, labels, fuel, bounds and faults in every test. The number of instructions for a press on two large
pages, before and after.

### 64. An equal call of a pure function is not computed twice

**Fault.** On one large page, 56% of the work of a paint is a call whose arguments are equal to those of an earlier call of the same
paint.
**Build.** Within one paint on the server, keep the result of a call that reads nothing, writes nothing and has no mutable argument,
with its labels, its fuel and what it observed. A later equal call takes it and is charged the same fuel. If it is not certain that
the result would be the same, the call is computed.
**Confirm.** A mode for tests computes each kept call again and compares everything. The instructions for a press on the same two
pages.

### 65. A parked space wakes without decoding every stored plan

**Fault.** The first opening after a start of the server, or after 30 s without a visitor, opens the space again. For a large space
that is 442 million instructions, and 60% of them decode and check plans. A third of the whole goes into learning which plan belongs
to which pattern, for which each stored plan is decoded.
**Build.** Store that fact in a column beside the plan. An older server still opens the file, and a plan that it adds without the
column is decoded once. What a plan may do is still decided from the plan.
**Confirm.** Opening a space with 17 plans decodes only the plans that it uses. The first opening of every page of the benchmark
after a start of the server, before and after.

### 66. A press that stores nothing writes nothing, on every route

**Fault.** On a page that reads no other instance, events go through the queue. It stores the outcome of each event, so a press that
changes only a session value makes one transaction and one sync. On a page that reads another instance the same press makes none.
**Build.** First find out who needs the stored outcome of such a press: a page that connects again asks whether its press arrived. If
the session is gone after a restart, its value is gone too, and the outcome says nothing useful.
**Confirm.** 0 transactions and 0 syncs on both routes. A press whose answer is lost is still not carried out twice in the same
session.

### 67. A press that changes nothing on another page does not compute that page

**Fault.** Ten people have a page open that shows 20 of 2,000 rows. One of them presses a button that changes only a count of their
own. The server computes the pages of the ten others again and finds that nothing changed. The press costs the server 56 ms instead
of 17 on a busy Mac, and 18 ms instead of 3 on GitHub. The page `long-list` of the page benchmark measures it (labs#11399). The
number of rows read does not show it.
**Build.** Before a page is computed again, compare what changed with what the page read. A value that belongs to one person or one
session can change only that person's pages.
**Confirm.** With ten visitors, "Count for me" costs the server as much as without them. A change that the others do see still
reaches them.

### 68. An opening does not repeat the check of the session and the reading of the lock

**Fault.** The smallest page costs the server about 190 million instructions for each opening, and no page costs less. A profile of 60
openings says what for. 25% reads and parses the file with the registration of the reader's Home, each time the server checks that the
session is still valid. 13% loads the lock of the page's plan from the store again, in five places of one opening, and 7% parses it
again. 6% prepares SQL statements. 3% signs the description of the server.
**Build.** Read each once for as long as nothing changed. The check of the session decides who gets data. So the answer is kept in
memory only if every change of a registration drops it: creation, deletion, restore, mount, unmount and a fence. If that cannot be
shown for a writer, the file is read as today. A lock is kept per running release, so a save cannot leave an old one.
**Confirm.** A revocation, a deletion, an unmount and a fence are answered at the next request of a session that was already checked. A
test counts the files that an opening reads and the locks that it parses. The instructions per opening of the smallest page and of a
large one, before and after.

### 69. Defaults that TypeScript accepts are accepted, or the message says what to write

**Fault.** `Default<number, -1>` is refused with "write a scalar type". Starting rows, `Default<Card[], [{ title: "Ada" }]>`, are refused
with "missing collection default field x" if the field `x` has a default of its own. With `x` written out they are refused again,
because starting rows need plain fields without defaults.
**Build.** Accept a sign before a number in a default. For starting rows, take the field's own default where a row leaves the field
out. If one of the two is not worth it, the message names what to write.
**Confirm.** A test pattern with each of the two, or the two messages.
