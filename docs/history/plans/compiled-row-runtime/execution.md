---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# How to execute this plan

This document is for the agent that coordinates
[the implementation plan](README.md), and for the person who directs it. It
says who does what, what a work package brief contains, what counts as done,
how figures are taken, and when to stop and ask.

## Roles

- **The owner** is the person directing the work. The owner decides at each
  gate, answers open questions, and files or obtains CFC rulings.
- **The coordinator** is one agent that holds a milestone. It reads the
  milestone file and the modules it cites, writes each work package's brief,
  starts subagents, checks their output, integrates it, runs the gate, and
  reports to the owner. The coordinator writes no work package's code. It
  writes briefs, integration fixes of a few lines, and the milestone's
  record.
- **An implementer** is a subagent that carries out one work package in its
  own git worktree and returns a branch.
- **A reviewer** is a subagent that is given the specification sections and
  the diff, and not the implementer's summary. It reviews through the
  `cf-review` skill and returns findings.
- **A tester** is a subagent that writes the adversarial tests for a work
  package from the specification alone, before it has seen the
  implementation: the paired-worlds cases, the restart cases, and the cases
  in the module's failure-mode table.
- **The measurer** is a subagent that runs the results script on the
  reference machine and writes the record. It changes no engine code.

An implementer never reviews or measures its own work package.

## Before a milestone starts

1. Read the milestone file, every specification section it cites, and the
   lessons the work packages list.
2. Check that the gate of the milestone before it is recorded as holding.
3. Check each work package's open questions against the modules' "Open
   questions" and "Rulings needed". A work package that depends on an
   open question that states a default builds the default. One that
   depends on an open question with no default does not start, and it is
   reported to the owner. One that
   depends on a parked or an open row of "Rulings needed" starts, builds
   what the row's requirement proposes, and marks the site as rule 7 of
   [the plan](README.md) says. One that depends on a row the owner has
   ruled builds the ruling, with no marker.
4. Create the milestone's integration branch from `main`.

## A work package brief

A subagent knows only what its brief says. Each brief is written by the
coordinator from the milestone file and contains all of the following.

| Part | Content |
| --- | --- |
| Goal | One paragraph: what exists when the work package is done |
| Read first | The specification sections, by path and heading, and the lesson numbers |
| Files owned | The paths the subagent may create or change. Nothing else. |
| Interfaces | The names and signatures it must provide or use, copied from the modules, so two packages built at the same time fit together |
| Requirements | The requirement numbers it implements |
| Tests | The test numbers it must make pass, and where each test file goes |
| Out of scope | What it must not build, and what it must report instead of deciding |
| Done when | The commands that pass, and the counts or figures that hold |
| Report | The format below |

The brief states plainly: follow `AGENTS.md`, read
`docs/development/DEVELOPMENT.md` and
`docs/development/code-comment-style.md` before writing code, and use the
`writing-code` skill.

## What a subagent reports

```text
Work package: <id>
Branch: <name> at <commit>
Requirements implemented: <numbers>
Tests added: <numbers, with file paths>
Commands run and their results: <command, pass or fail, counts>
Not done: <each requirement or test left out, and why>
Decided without the specification: <each choice the specification did not
  make, and what was chosen>
Specification problems found: <each place the module is wrong, unclear, or
  contradicts another module>
```

"Decided without the specification" is never empty by omission. A subagent
that made no such choice says so. The coordinator turns each entry into a
change to the specification in the same pull request, or into a question for
the owner.

## What counts as done

A work package is done when all of these hold. The coordinator checks each
itself.

1. The coordinator ran the listed commands on the branch and they pass.
2. Every listed test exists, fails when the behavior it checks is broken on
   purpose, and passes otherwise. The coordinator breaks at least one
   behavior per test file and watches the test fail.
3. The tester's adversarial tests pass.
4. The reviewer's blocking findings are fixed, and the fix is reviewed again.
5. Each failure in the module's failure-mode table that the package touches
   has its test.
6. Anything that holds in a running process holds after the database is
   closed and reopened.
7. The repository's gates pass: `deno fmt --check`, `deno lint`,
   `deno task check`, the gates listed in `AGENTS.md`, and for Rust code
   `cargo fmt --check`, `cargo clippy` with warnings as errors, and
   `cargo test` for both builds.
8. Live documents the change touches are updated in the same pull request.
9. From M1 on, the marker script of [M0.8](m0-controls-and-floors.md)
   passes: every site built on an unruled row is marked, and no marker
   names a requirement that no unruled row cites. The packages of M0
   write no engine code and have no site to mark.

A subagent's statement that something works is not one of these.

## Tests a work package does not name

A work package writes the tests of the module passages it reads. Where a
package's entry names no identifier for a test, this table says which
package writes it. The script of T-VERIFY-4 fails when a `T-` identifier
of the specification is named neither by a work package nor here.

| Test | Written in |
| --- | --- |
| T-READ-9 | C.6 for the description and M8.6 for the trusted gesture |
| T-EFFECT-18 | M9.6 for proposals and M8.6 for signed decisions |
| T-EFFECT-19 | M9.3 for the local connector and M9.6 for the worker verbs |
| T-VERIFY-1 | M1.3 for the string comparison, with M1.9 for the two builds. M3.1 for the branch label and the batch. M4.1 for the capped window and the missing input. M10.1 for the mirror. |
| T-VERIFY-2 | M1.5, and M7.7 for the checks it adds |
| T-VERIFY-3 | M1.4 |
| T-VERIFY-4 | M0.4, as a task beside the Rust checks |
| T-LANG-2, T-LANG-3 | The language lane's L.7 on plain evaluation alone, and M7.1 against the engine |
| T-LANG-16 | M11.1, with its parity harness, for the four workloads. M11.7 for each other pattern on the owner's list. |
| T-LANG-17 | The language lane's L.11 for the compile errors, and M8.2 for the bakery example in a browser |
| T-LANG-23 | The language lane's L.11 for the compile errors, L.7 for plain evaluation, and M7.6 for the plan's wishes |
| T-LANG-24 | The language lane's L.11 for the compile errors, M5.11 for a site owned by an instance, M7.6 for the lowering, and M8.2 for the slot in a browser |
| T-LANG-22 | The language lane's L.11 for the compile errors, M7.6 for the events through an input, and M8.2 for the button in a browser |
| T-VIEW-25 | M4.7 for the operator, and M7.3 for the lowering of `concat` and of a spread |
| T-PLAN-23 | M1.1 |
| T-CORE-17 | M5.1 writes it. M3.3 owns the point read in the executor, and M7.8 the plan's statement of how a handler reads each collection (PLAN-89). |
| T-CORE-14 | The package that first adds a compiled function. No milestone of this plan adds one, so the test is written with that change. |
| T-SERVER-12 | M3.6, with the setup tool that seeds the slice |
| T-LABEL-11 | M8.6 |
| T-LANG-26 | The language lane's L.11 for the compile errors, the contracts lane's C.8 for the `me` view, and M8.2 for the view in a browser |
| T-SHARE-13 | The contracts lane's C.10 |
| T-SHARE-14 | The contracts lane's C.17 for the run and the room's protocols, and M8.6 for the shell's surface |
| T-SPACE-3, T-SPACE-5, T-SPACE-7, T-SPACE-8, T-SPACE-12 | The contracts lane's C.8 for role checks, multi-owner rules, backup-and-restore journal reconciliation, and SPACE-25 evidence, with C.9 for T-SPACE-5's statement removal and T-SPACE-7 and T-SPACE-12's delegations, C.10 for T-SPACE-3 and T-SPACE-12's `sender` and invitation cases, M7.12 and C.11 for T-SPACE-5's `save`, C.12 for T-SPACE-12's terminal prompt, M8.6 for T-SPACE-7's shell surface, and M11.3 for point-in-time recovery |
| T-SPACE-13 | The contracts lane's C.8 for the view and its refusals (with C.10 for `sender` and invitation views), the language lane's L.7 for plain evaluation, and M8.2 for the roster in a browser |
| T-CLIENT-27 | M8.6 |
| T-LANG-28 | The language lane's L.11 for the compile errors and L.7 for plain evaluation, M7.4 and M7.5 for the lowering, and M8.12 in a browser |
| T-LABEL-41 | M8.12 |
| T-LANG-30 | The language lane's L.11 for the compile errors and L.7 for plain evaluation, and M7.3 and M7.4 for the lowering |
| T-VIEW-27 | M9.4, with the rule that runs as its writer |
| T-LANG-31 | The language lane's L.11 for the compile errors and L.7 for plain evaluation, and M7.3 for the lowering |
| T-CLIENT-31 | M8.14 |
| T-LABEL-42 | M8.14 |
| T-EFFECT-21 | M9.4 for the issue, M9.6 for the request, and H.13 for the worker |
| T-LANG-29 | The language lane's L.11 for the compile errors and L.8 for the flow check, M7.5 for the guest node, and M8.13 |
| T-PLAN-26 | M7.10 for files in a bundle, and M7.7 for the verifier |
| T-EFFECT-20 | M9.3, with the blob connector's upload, receipt, and fetch |
| T-LABEL-40 | M9.3 |
| T-CLIENT-26 | M8.3 for the controls, after M9.3 |
| T-LANG-25 | The language lane's L.11 for the compile errors, L.7 for plain evaluation, M5.6 for the read of a label, and M6.2 for a profile in another space |
| T-LABEL-39 | M5.6, with the paired worlds of M3.4's harness |
| T-CLIENT-25 | M8.3 |
| T-XSPACE-15 | M6.2 on one server, and M10 for the server that is stopped |
| T-LABEL-38 | The language lane's L.8 for the compile error, M7.7 for the verifier, and M8.6 for the commit check |
| T-CLIENT-24 | M7.5 for the mark and the compile errors, and M8.6 for zero-round-trip gesture evidence and disclosure recomputation |
| T-CLIENT-32 | M8.6 for key-indexed signatures, speculative burst overlays, and revert on missing seal |
| T-CONN-6, T-CONN-7, T-CONN-14 | The contracts lane's C.2 for direct-principal generation changes, renewal, tokens, and person-session multiplexing, C.8 for T-CONN-6's sender-only `outcome`-first restore case, C.9 for delegation-chain expiry bounds and profile control statements (T-CONN-7, T-CONN-14), M8.6 for T-CONN-6's reviewed-action gesture-claim restore case, and M9.2 for its effect-dispatch restore assertion |
| T-CALL-2, T-CALL-3, T-CALL-6, T-CALL-8, T-CALL-9, T-CALL-11, T-CALL-14 | The contracts lane's C.7 for single-owner outcome records, label-access withdrawal, contract comparison on hand-written plans, and wire reason encodings, C.8 for authorized second-principal and space member-removal cases (T-CALL-2, T-CALL-3, T-CALL-6), M7.12 and M11.2 for live plan upgrades (T-CALL-9, T-CALL-11), M8.6 for live reviewed-gesture and speculative-burst cases (T-CALL-8, T-CALL-11, with M9.2 for T-CALL-11's effect-dispatch restore assertion), and M10.5 for the live remote freshness fence (T-CALL-14) |
| T-CONN-16 | The contracts lane's C.2 |
| T-STORE-30 | M8.6 for interned signers and sealed bursts |
| T-STORE-31 | M6.4 for read-only wakes and watermarks, and M8.6 for speculative live-root isolation and deadline revert |
| T-VIEW-28 | M6.7 for unified wish and link views, and M8.6 for provisional deltas |
| T-LABEL-43 | M6.2 for point space membership against the role function, C.8 (after M6.4) for the 10,000-member grant and revocation wave, and M8.6 for speculative micro-frame bounds |
| T-SERVER-18 | M6.4 and M6.5 for wave scheduling, wake policy, and cold-chain telemetry |
| T-XSPACE-16, T-XSPACE-17 | M6.2 for derived reads and stored references, M6.7 for T-XSPACE-16's dynamic-wish cases, M6.4 for T-XSPACE-17's parked catch-up and read-only wakes, and M10 for the cross-server cases |
| T-XSPACE-18 | M10.1 writes it, for M10.2's parked rule watches, M10.4's multi-hop mirrors, diamond coalescing, and role leases, and M10.5's role-lease commit fence |
| T-TGT-15 | M6.6 for multi-hop waves, viewer-class memory, and zero parked wakes, and M8.7 for zero-round-trip signed actions, burst seals, and wire bounds |
| T-LABEL-18 | M3.4 for the slice's policies, and M5.1 for the rest, until M12 removes today's runtime |
| T-STORE-22 | M2, in the package that writes the event record, and M8.6 for evidence of a gesture |
| T-STORE-23, T-STORE-24 | M2.1 |
| T-VIEW-21, T-VIEW-23 | M4.1 |
| T-VIEW-22 | M4.1, with M3.4 for the audit record |
| T-TGT-13 | M6.6 |
| T-CLIENT-15 | M8.5, for the WebAssembly build and for the JavaScript of the whole client |
| T-CLIENT-20 | M8.3 for a text field, M8.5 for the first screen, M8.6 for evidence |
| T-SEARCH-2 | The language lane's L.6 for the vectors, and M4.9 for the tokenizer in both builds |
| T-SEARCH-11 | M8.4 |
| T-SEARCH-14 | M6.2 |

## Pull requests

- One pull request per work package, into the milestone's integration
  branch, kept small enough to review.
- The integration branch merges into `main` when the milestone's gate holds.
  New code sits in new packages and new files that nothing in production
  imports, so it can merge without a flag until
  [M12](m12-cutover.md). Three planned kinds of work touch existing
  packages before then, and each stays out of production's reach. A
  binding for an existing component ([M8](m8-client.md)) changes the
  component only where today's renderer sees no difference. An adapter in a
  tool ([the contracts lane](contracts-lane.md)) is a new module that the tool
  selects only when it connects to a server of this engine. A rewritten
  pattern (M11) is a new file in a root that today's checks skip, and the
  original stays the one today's runtime loads.
- A new workspace package follows `.claude/rules/workspace-packages.md`.
- Each pull request is reviewed through the `cf-review` skill before it is
  opened and again by a reviewer subagent after.
- A pull request that touches the kernel, or any file the correspondence
  procedure governs, follows
  [the correspondence procedure](../../../development/cfc-spec-correspondence.md)
  and says which class of change it is.
- Use a `ci:` label only as `AGENTS.md` describes.
- The integration branch is merged with `main` at least once a day, so it
  is never far behind.
- A generated artifact that is committed, such as a WebAssembly build, is
  produced by a pinned toolchain in continuous integration and compared
  with the committed one. It contains no path from the machine that built
  it.
- Hashing, serialization, cloning, and identity use the packages the
  `cf-review` skill names as their one home. A new implementation of any of
  them needs the owner's decision.
- A name, a comment, or a test title claims only what the code does. A type
  called single-assignment is single-assignment, and a check called a
  signature verifies a signature.
- A change made for speed states the measurement that asked for it.
- Every example in a README or a document that the pull request touches is
  compiled or run.

## Figures

Every figure follows the rules in
[Targets and measurement](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#how-a-figure-is-taken).
In practice:

1. A milestone's benchmarks belong to the measurement lane. They may be
   split over several work packages, each owning its own benchmark files.
   Every one of them adds its benchmarks to the one results script, and a
   benchmark work package changes no engine code.
2. The measurer runs the script at the integration branch's head, on the
   reference machine, and writes a record under
   `docs/history/development/performance/` with the header that
   `docs/history/README.md` defines and an entry in `docs/history/INDEX.md`.
3. The record prints each figure beside its floor and its control, with its
   counts, and says for each what it exercises and what it leaves out.
4. No figure appears in a pull request description, a milestone file, or a
   module unless it is copied by the script's own output from that record.
5. A figure more than five times its floor stops the milestone until its
   cause is known.

## The order inside a milestone

1. The tester writes the meaning tests for the first slice.
2. Implementers build the first slice. Packages that own different files run
   at the same time.
3. The coordinator integrates, and runs the meaning tests until they pass.
4. The measurer takes the slice's figures.
5. Only then do the milestone's remaining work packages start.

An operator is given an incremental form, a cache is added, or a fused path
is written only after a count of work or a missed target shows the need, and
the recomputation test covers it from its first commit.

## When to stop and ask the owner

Stop, report, and wait when any of these happens. Do not choose and go on.

- A gate does not hold.
- A work package needs something that a module lists under "Open
  questions" with no default. A row of "Rulings needed" is not a reason
  to stop.
- Two modules contradict each other.
- A requirement cannot be met as written.
- A figure is more than five times its floor and the cause is not found
  within the milestone.
- A test from the failure-mode tables cannot be made to pass without
  changing what the specification says the system does.
- A change would touch a package that production imports, before
  [M12](m12-cutover.md), and is not one of the three planned kinds that
  "Pull requests" lists.
- Anything would be published, deployed, or run against a space that holds
  real data.

## The record of a milestone

When a gate holds or fails, the coordinator writes a record under
`docs/history/` that states: what was built, by work package; which tests
exist; the figures, by reference to the performance record; every choice made
without the specification and where it was written into it; the marker
script's list of sites built on unruled rows; and what is not done. It then checks off the milestone in [the plan](README.md) and each work
package in the milestone file.

A failed gate is recorded the same way. The owner decides what follows.

## Failure modes these rules rule out

The entries are in the ledgers of
[the lessons record](../../development/2026-12-09-compiled-relational-runtime-prototype/lessons.md),
and those that begin with `D` are in
[Ledger D](../../development/2026-12-10-compiled-row-runtime-specification-review/ledger-d-specification-review.md).

| Failure | Prevented by | Evidence |
| --- | --- | --- |
| A little of every subsystem is built at once, most with no caller, and no scenario runs end to end | One workload per milestone; "The order inside a milestone" | C-192, C-137, C-175, C-187 |
| Latency is compared before correctness is established | "What counts as done"; standing rule 2 | B-130, C-186 |
| A change to what CFC decides is written before it is classified | "Pull requests", the correspondence procedure; standing rule 7 | B-150, C-080 |
| The plan document reports measurements and lessons, and four documents give different values for one quantity | "Figures", items 2 and 4; the milestone record goes to `docs/history/` | C-198, C-199, B-117, B-118, A-446 to A-463 |
| A review's request for changes is answered by widening the scope and not by closing the named gates | "When to stop and ask the owner"; a failed gate is recorded and decided | B-151 |
| A committed binary embeds local paths, and no toolchain is pinned | "Pull requests", generated artifacts; M0.4 | B-152, C-196 |
| A README or an example documents a signature the package does not have | "Pull requests", examples compiled | B-153 to B-156 |
| Names, comments, and test titles claim properties the code lacks | "Pull requests", names | C-200, C-048, C-049 |
| The branch falls hundreds of commits behind `main` | "Pull requests", daily merge | C-201 |
| Core machinery is re-implemented in the new package | "Pull requests", one home | C-193, B-085 |
| A micro-optimization is made with no measurement | "Pull requests", speed; "The order inside a milestone" | B-084, B-088 |
| A seeder or a harness swallows the failures of what it drives | "What counts as done"; TGT-14 | B-095 |
| A memory figure is taken from a baseline recorded after the work started | "Figures"; the results script records its baseline before the first event | B-125 |
| A subagent's summary is taken as evidence | Standing rule 8; "What counts as done" | C-190, C-191 |
| A server's target is timed through a browser's drawing, and a floor sums work that runs at the same time | "Figures"; M3.8 and M0.7 state where each clock ends | D-013, D-015 |
| A test compares an implementation with itself | "What counts as done"; M3.3 names an independent expected side and two copies that must fail | D-014 |
| A test is assigned to no work package, and packages said to run at once share files or need one another | "Tests a work package does not name"; each milestone's order | D-030 |
