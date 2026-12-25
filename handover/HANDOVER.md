# Handover: readable tools for agents, limits of agents, linked notes

State of December 25, about 16:00. Written because of a usage limit. All code is
committed and pushed. No helper and no background task of this session runs.
This file and the texts beside it are on the branch `claude/agent-tools-handover`
(never merge it). The full notes are on Berni's Mac in
`labs-worktrees/agent-tools/tmp/agent-tools/` (start with `side122.md`,
`press.md`, `read-limit.md`, `step67.md`, `step7.md`, `step9.md`, `step10.md`).

Shared rules: `labs/tmp/runtime-features/shared.md` and `docs/development/runtime-layers.md`.
The session "Row-runtime transition research plan" coordinates and orders the
complete runs. The session "Profile patterns and improve performance" reviews.

## Open pull requests

| Pull request | Branch, head | State | Next step |
| --- | --- | --- | --- |
| #11511 verifier check (SIDE-538) | `claude/answer-handler-does-nothing` 75265775d0 | CI green, two reviews agree, no comments | A complete Rust run with Clippy (verify, compiler, exec, server) and the comparison of all plans in the repository are ordered; they run together with those of #11400 and #11402 after #11200. Then put `pr-side538.md` in as the description. The review session merges it. |
| #11482 limits stay after an answer (SIDE-122), draft | `claude/answer-keeps-limits` 720dbcb29a | CI was running when this was written; result not seen | Read the result. See below. |
| #11517 limits stay on calls into other spaces (SIDE-527), draft | `claude/call-keeps-limits` 664a85d23e | Contains #11482. First CI run ever, result not seen | Read the result. Merge after #11482. |
| #11150 press commands (plan change 8.5) | `claude/press-command` 391b515508 | Conflicts with main. The merged state is pushed as `claude/press-command-merged` 83332fe371 | When #11200 is on main: take main in, push ONCE, joint run with #11432 |
| #11432 stable order of `members()` | `claude/members-in-order` 3c05601da7 | CI green, comment answered | Joint run with #11150, then merge |
| #11348 read each linked note once (SIDE-294) | `claude/read-each-reference-once` 1c067359ec; the new state is `claude/follow-only-needed-references` 609cffd6cb | Part 1 and part 2 belong together; not measured on the final head | After #11200: see below |
| specs #169 | `claude/stored-direct-command` e95a74f5 | Berni merges it | |

## #11482

- The run before (e1a3bf8171) compiled and had one failing test,
  `what_follows_an_answer_keeps_the_limits_of_the_session_that_asked`: the test
  registered its services twice. 720dbcb29a repairs that.
- 720dbcb29a also repairs a lost wait that a review found, with the new test
  `a_run_starts_after_its_space_has_parked_without_word_about_a_delegate`.
  Neither has been compiled or run yet.
- The bound on reads of a session applies where somebody receives a value, not to
  what a handler moves between a person's own rows. Tests must not expect more.
- When CI is green: name the head to the coordinator (Clippy, server
  `--lib directory::`, `--lib session`, `--test worker`, store tests, previous
  deployment there and back), to the review session, and to the author of #11154.
  Tell that author that only `acts-for` links stop waiting work. Put in
  `pr-side122.md` as the description (replace `@TESTS@`), take it out of draft,
  comment on #11154, which its author then closes.
- Merge after #11168, #11150, #11176 and #11200.
- Open question to Berni: should work that an agent has started stop when its
  access expires or is withdrawn, or finish? It stops now. The decision is in one
  place, `Verified::kept_withdrawn` in `session/chain.rs`.
- EFFECT-88 could say more exactly "can only compute its result from the
  response". Change it after #11511 is on main.

## #11150 and #11432

- `claude/press-command-next` d1b9fe557a has the resolved
  `server/tests/support/socket.rs` for the merge with #11200. Check the third
  argument of `Inbox::new`.
- Joint run: Clippy, `--lib directory::routing`, `--lib directory::catalog`,
  `--lib answers`, `--test gesture_delivery`, `--test d52_live_burst_and_recovery`,
  `--test worker`, `cargo test -p cf-harness`.
- Descriptions: `pr-press.md` (replace `@SHORT@`, name what #11112 changed),
  `pr-members-in-order.md` (replace `@TESTS@`, `@SIZE@`). Remove change 8.5 from its plan.

## #11348

- Take main in once, with #11112, #11176 and #11200. Expect conflicts in
  `compose.rs`, `exec_core/provider.rs`, `tests/support/wished_instances.rs`.
- Name three heads for the runs of the chain test
  `a_page_follows_every_instance_that_passes_its_values_on`: the head,
  `claude/chain-without-stored` and `claude/chain-without-looked-up` with the same
  main. Remove lines that no test needs.
- Complete run with Clippy, loads and the TypeScript tests with a server.
- Measure with `measure-linked-notes.py` on `claude/read-once-measure`: none, once,
  6, 8, 10, 14 notes and the ring, three rounds, against main. No shape may be
  slower. Part 1 alone does not help in the ring (16.88 s against 13.69 s on main;
  both parts 0.04 s).
- Move the result into `claude/read-each-reference-once`, answer the five review
  comments (texts in `replies/`), one edit of the description from `pr-both.md`.

## After these

1. SIDE-539 (low), in two releases: a branch event stores the limits of its
   session, and a later release uses them.
2. A limit on the work of one read, and SERVER-2 for reads and page updates
   (SIDE-320, points 1 and 2; `read-limit.md`).
3. XSPACE-59 per export, after #11140.
4. Change 6.7 part 2 with SIDE-442, after #11187 and #11207; it merges with or
   after the daily limit of model calls and SIDE-433. Then the rest of steps 7, 9, 8
   and 10 of `docs/plans/language-and-runtime-features.md`.
5. With the next change of the harness: say in its README that a second copy of an
   archive is written when the archive is valid and `remove_closed` fails.
6. At the end: delete `runtime/core/target` and the worktrees `agent-tools`,
   `request-limits`, `read-once`, `read-once-measure`, `harness-retention`,
   `person-requests`, and the branches that this file calls never to merge.

## Questions to Berni that are open

- The one about an agent's started work, above.
- Where an author sees that a rule never runs (recommended: `cf rules <instance>`).
- `agent(...)` in a handler: the proposal is in `agent-in-handler.md` on the Mac. No
  code before the answer.
