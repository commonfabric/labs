# Handover of the confirmer, 25 December 2026

The confirmer stopped on the afternoon of 25 December, before a usage limit. All code is pushed. No helper, build,
measurement or server of the confirmer is running, and nobody follows the Topic top/4885 now. The status table in
[README.md](README.md) has one row per item, and [the builder's handover](handover-builder.md) has the builder's work. This
file has the latency work and the open confirmations, in the order in which to go on.

The goal: every page opens in less than 0.3 s, and a click feels instant.

## 1. Pull requests that wait for a test run

Every head below had no conflict with `main` at `cb4bea1018`. Take `main` in only when a pull request merges next.

| Pull request | Head | State | Missing until the merge |
| - | - | - | - |
| #11518, typed text is sent by the right press (SIDE-547) | `820bcfc666` | draft, CI green, read and agreed | take it out of draft, look for new comments, merge. Two changes wait behind it: a follow-up on the sign of a press, and #11516 |
| #11393, item 63 | `0973c35907` | CI green, read and agreed | the complete run together with #11387 and #11389, and the answer to section 2 |
| #11387, item 61 | `71a3715096` | CI green, read and agreed | the same run, with Clippy |
| #11389, item 60 | `741c1cd78e` | CI green, read and agreed | the same run, with Clippy |
| #11400 and #11402, item 65 | `abc7d5b32e`, `cf79ea0799` | read and agreed; CI has no failed test, but the coverage check fails | see below; #11200 on `main` first; one complete run of both with Clippy; the check with the previous deployment in both directions, because #11402 adds an index |
| #11373, item 41 | `16dd7a8978` | the run of the tests is green, another check was still running; the Rust part is read without a fault, the browser part is not read | the rest of the review, a complete run with Clippy, the check with the previous deployment |
| #11395, item 64 | `7ff696a215` | draft | #11304 is on `main` now, so count again; finish it only if the gain is clear, or close it |
| #11388, item 62 | `050ffe7a8b` | draft, conflict in `version.rs` | merges alone, after the open compiler changes |

**The coverage check of #11400 and #11402.** The set `cargo/runtime/core/store` rose by the same 57 lines in both (4,537 to
4,594), and `cargo/runtime/core/ir` by 7 in #11402. The equal number suggests that `main` brought these lines and the
baseline is older. That is not checked. Compare with a run of `main` first; if the lines are ours, they need tests.

**Points of #11373 for the reviewer:** what the browser keeps and when it is removed (REPLICA-59), what a false server
learns (CONN-8), and the case of an older build that signs somebody in or out in a browser that cannot hold keys. If one of
them is a tradeoff, the owner decides before the merge.

## 2. The fuel credit in #11393

If a view computes an event argument that holds the same constant twice, the browser can give back its fuel once instead of
twice. The limit can then come earlier in the browser. The description says so.

The branch `claude/evaluator-label-tests` (`cf0c08cb49`, no pull request, base `c0e302d72a`) has a repair, a test for it and
two tests of labels. **Nothing of it was compiled or run.** Take `0973c35907` in, then run the test without the repair, with
it, the tests of the changed files, and Clippy for native and `wasm32`.

**If the server refuses such an event too, repair it before #11393 merges**, because then a press that works on `main` would
stop working. If only the browser refuses it, the repair can follow.

## 3. #11393 and #11470

#11393 merges first. #11470 records the labels that a computation uses, and #11393 skips the join in three places:
`join_ids`, `observe` and `absorbs`. #11470 has the repair at `dc4b0a93fd`; it was read and is right. If #11393 gets another
short cut, #11470 has to know.

Still to measure: what these notes cost. Compare `f61c58fea4` with `dc4b0a93fd`, which differ only by the repair, with a small
program that counts instructions per unit of fuel. Whole pages vary by 4 %, which hides so small a cost.

## 4. Unfinished branches without a pull request

- **Item 68, `claude/opening-floor`, `37703c71f4`.** Code, tests and a paragraph in `BENCHMARKS.md` are written. **Nothing was
  compiled.** It parses a plan's lock once, reads the registration of a person once per request, keeps the last signed
  description of the server, and prepares statements once. Start with `cargo check -p commonfabric-core-server --tests`.
  Then a label and access review by somebody else: a kept answer about a person's access must end with a sign out, a
  deletion, a restore and a failed read.
- **SIDE-529, `claude/linked-space-activity`, `2c27e046cc`.** Parks a linked space 30 seconds after its last read. Not
  compiled. It goes out after #11200 is on `main`.

## 5. Measurements

Counts of the server's instructions for one press, `038fd5155b` against that commit with the open latency changes, on 17
pages: 39, 37 and 27 % less on three of the heaviest pages, and 7 to 27 % less on six others. #11393 alone gives 26, 18, 15
and 15 % on the four heaviest. The rows that a press reads did not change; #11294 has to reduce them.

Times of a build with the changes that were open on that day, at a load of 19 to 29: all 17 pages opened again in 87 to
267 ms, before 152 to 589 ms. The first opening after the
server started took 169 to 475 ms, 11 of 17 below 300 ms. The slowest press took 235 ms. **So the goal is not reached yet** for
first openings and for presses on the largest pages.

Next: build `main` with the open changes, without and with #11294, and count both. Measure times only when the load is below
about 20. The build folders and scripts are on the confirmer's machine.

## 6. Confirmations

- **Done for the builder's present heads:** 7 (`f6fce55e2a`), 33 (`3e07d02777`), 36 (`c94294b468`, merged).
- **Item 50, `aa041001b6`: open.** Look once more in Chrome that each refusal has its own words and that a text of the pattern
  begins with "The pattern says:". It was confirmed at `3dcf4083f7`.
- **Item 47:** it compiles as specified. Its page can be confirmed only after change 12.7c of `docs/plans/runtime-layers`,
  because a page cannot draw a part whose button has a handler of its own. The same holds for pages 2 and 3 of SIDE-419.
- **Item 29 with its second pull request, then item 31,** when the builder hands them over.
- **After their merges:** typed links (#11212), item 9 (#11204), items 26, 30 and 32, and the two showcases rewritten with
  items 7 and 33.
