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
   depends on a row of "Rulings needed" starts, builds what the row's
   requirement proposes, and marks the site.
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

A subagent's statement that something works is not one of these.

## Tests a work package does not name

A work package writes the tests of the module passages it reads. Where a
package's entry names no identifier for a test, this table says which
package writes it. The script of T-VERIFY-4 fails when a `T-` identifier
of the specification is named neither by a work package nor here.

| Test | Written in |
| --- | --- |
| T-CLIENT-1, T-CLIENT-7, T-CLIENT-13 | M8.3 |
| T-CLIENT-2, T-CLIENT-10 | M8.2 |
| T-CLIENT-3, T-CLIENT-4, T-CLIENT-5, T-CLIENT-19 | M8.4 |
| T-CLIENT-6, T-CLIENT-11, T-CLIENT-14 | M8.1 |
| T-CLIENT-8, T-CLIENT-9 | M8.5 |
| T-CLIENT-12 | M8.6 |
| T-CLIENT-15 | M8.5, for the WebAssembly build and for the JavaScript of the whole client |
| T-CLIENT-17, T-CLIENT-18 | M8.7 |
| T-CLIENT-20 | M8.3 for a text field, M8.5 for the first screen, M8.6 for evidence |
| T-CORE-1 | M1.4 |
| T-CORE-2, T-CORE-3, T-CORE-6 | M1.5, M7.7 |
| T-CORE-4 | M3.3 |
| T-CORE-5 | M3.4 |
| T-CORE-7, T-CORE-12 | M1.9 |
| T-CORE-8 | M6.5, M8.4 |
| T-CORE-9 | M3.8, M8.4 |
| T-CORE-10 | M1.8 |
| T-CORE-11 | M1.3, M1.9 |
| T-CORE-13 | M2.3, M9.2 |
| T-CORE-14 | The package that first adds a compiled function. No milestone of this plan adds one, so the test is written with that change. |
| T-CORE-15 | M2.2 |
| T-CORE-16 | M0.4, M1.9 |
| T-CORE-17 | M3.4, with M7.4 for what the compiler reports about the handler |
| T-EFFECT-1, T-EFFECT-2, T-EFFECT-4 | M9.2 |
| T-EFFECT-3, T-EFFECT-14 | M9.3 |
| T-EFFECT-5, T-EFFECT-6, T-EFFECT-7, T-EFFECT-8, T-EFFECT-9, T-EFFECT-16 | M9.4 |
| T-EFFECT-10 | M9.5 |
| T-EFFECT-11, T-EFFECT-12, T-EFFECT-13, T-EFFECT-15 | M9.6 |
| T-EFFECT-17 | M9.7 |
| T-LABEL-5, T-LABEL-24 | M5.1 |
| T-LABEL-6 | L.3, M7.2 |
| T-LABEL-9, T-LABEL-17, T-LABEL-20, T-LABEL-22, T-LABEL-23 | M2.5, M3.4 |
| T-LABEL-11 | M8.6 |
| T-LABEL-12, T-LABEL-13, T-LABEL-25 | M3.4, M4.1 |
| T-LABEL-16 | M3.6, M8.6 |
| T-LABEL-18 | M3.4 for the slice's policies, and M5.1 for the rest, until M12 removes today's runtime |
| T-LABEL-19 | M11.1 |
| T-LABEL-21 | M2.5, M4.8 |
| T-LABEL-26 | M1.6 |
| T-LABEL-27 | M3.6 |
| T-LANG-1 | L.1, L.3 |
| T-LANG-2, T-LANG-3 | The language lane's L.7 on plain evaluation alone, and M7.1 against the engine |
| T-LANG-4 | L.3 |
| T-LANG-5 | L.7, M7.1 |
| T-LANG-6 | M1.2, M7.4 |
| T-LANG-7 | M3.2, M7.4 |
| T-LANG-8 | M7.4 |
| T-LANG-9 | M7.9 |
| T-LANG-10 | L.2, M7.2 |
| T-LANG-11, T-LANG-13 | M5.1, M8.1 |
| T-LANG-12 | M5.2, M7.6 |
| T-LANG-14, T-LANG-15 | L.3, M7.3 |
| T-LANG-16 | M11.1, with its parity harness, for the four workloads. M11.7 for each other pattern on the owner's list. |
| T-LANG-17 | The language lane's L.3 for the compile errors, and M8.2 for the bakery example in a browser |
| T-PLAN-1 | M7.1 |
| T-PLAN-2, T-PLAN-11, T-PLAN-18 | M7.9 |
| T-PLAN-3, T-PLAN-17 | M7.3 |
| T-PLAN-4, T-PLAN-5, T-PLAN-14 | M7.1 |
| T-PLAN-6 | M1.5 |
| T-PLAN-7 | M7.3, M7.7 |
| T-PLAN-8 | M7.7 |
| T-PLAN-9 | M7.5 |
| T-PLAN-10 | M7.2 |
| T-PLAN-13 | M7.4, M7.8 |
| T-PLAN-15 | M7.4, M9.2 |
| T-PLAN-23 | M1.1 |
| T-SEARCH-2 | The language lane's L.6 for the vectors, and M4.9 for the tokenizer in both builds |
| T-SEARCH-11 | M8.4 |
| T-SEARCH-14 | M6.2 |
| T-SERVER-1, T-SERVER-3, T-SERVER-4, T-SERVER-5, T-SERVER-6, T-SERVER-9, T-SERVER-11 | M3.6 |
| T-SERVER-7 | M6.4 |
| T-SERVER-8 | M6.5 |
| T-SERVER-10 | M6.3, M9.2, M10.3 |
| T-SERVER-12 | M3.6, with the setup tool that seeds the slice |
| T-SERVER-13 | M3.6 |
| T-SERVER-14 | M11.3 |
| T-SERVER-15 | M2.7, M6.5 |
| T-STORE-1, T-STORE-3, T-STORE-6, T-STORE-19 | M2.3 |
| T-STORE-4, T-STORE-5 | M2.2 |
| T-STORE-7 | M2.1 |
| T-STORE-10, T-STORE-18, T-STORE-21 | M2.4 |
| T-STORE-14, T-STORE-15 | M2.7, M11.3 |
| T-STORE-16 | M2.6 |
| T-STORE-17 | M2.1 |
| T-STORE-20 | M2.7 |
| T-STORE-22 | M2, in the package that writes the event record, and M8.6 for evidence of a gesture |
| T-STORE-23, T-STORE-24 | M2.1 |
| T-TGT-2, T-TGT-3, T-TGT-9 | M0.8 |
| T-TGT-5 | M0.6 |
| T-TGT-6, T-TGT-12 | M0.2 |
| T-TGT-10 | M3.3 |
| T-TGT-11 | M0.1, M5.7 |
| T-TGT-13 | M6.6 |
| T-VERIFY-1 | M1.3 for the string comparison, with M1.9 for the two builds. M3.1 for the branch label and the batch. M4.1 for the capped window and the missing input. M10.1 for the mirror. |
| T-VERIFY-2 | M1.5, and M7.7 for the checks it adds |
| T-VERIFY-3 | M1.4 |
| T-VERIFY-4 | M0.4, as a task beside the Rust checks |
| T-VIEW-2, T-VIEW-5 | M4.2 |
| T-VIEW-3, T-VIEW-17 | M4.4 |
| T-VIEW-4, T-VIEW-14 | M4.1, M4.7 |
| T-VIEW-6, T-VIEW-11, T-VIEW-12 | M4.7 |
| T-VIEW-8, T-VIEW-18 | M4.5 |
| T-VIEW-9 | M3.5, M4.1 |
| T-VIEW-15 | M6.3 |
| T-VIEW-16 | M4.8 |
| T-VIEW-19 | M4.6 |
| T-VIEW-21, T-VIEW-23 | M4.1 |
| T-VIEW-22 | M4.1, with M3.4 for the audit record |
| T-XSPACE-2, T-XSPACE-3, T-XSPACE-5, T-XSPACE-10 | M6.2 |
| T-XSPACE-6, T-XSPACE-13 | M6.3 |
| T-XSPACE-7, T-XSPACE-8, T-XSPACE-14 | M10.4 |
| T-XSPACE-11 | M10.2 |
| T-XSPACE-12 | M10.1, M10.6 |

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
  tool ([M11](m11-lifecycle-and-rewrite.md)) is a new module that the tool
  selects only when it connects to a server of this engine. A rewritten
  pattern (M11) is a new file in a root that today's checks skip, and the
  original stays the one today's runtime loads.
- A new workspace package follows `.claude/rules/workspace-packages.md`.
- Each pull request is reviewed through the `cf-review` skill before it is
  opened and again by a reviewer subagent after.
- A pull request that touches the kernel, or any file the correspondence
  procedure governs, follows
  [the correspondence procedure](../../development/cfc-spec-correspondence.md)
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
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md#how-a-figure-is-taken).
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
without the specification and where it was written into it; and what is not
done. It then checks off the milestone in [the plan](README.md) and each work
package in the milestone file.

A failed gate is recorded the same way. The owner decides what follows.

## Failure modes these rules rule out

The entries are in the ledgers of
[the lessons record](../../history/development/2026-12-09-compiled-relational-runtime-prototype/lessons.md),
and those that begin with `D` are in
[Ledger D](../../history/development/2026-12-10-compiled-row-runtime-specification-review/ledger-d-specification-review.md).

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

## W2-M8-HOST work package report

**Work package** W2-M8-HOST (M8.4 and the generic host portion of M3.7)

**Branch** `crr2/w2-m8-host` at the commit containing this report

**Requirements implemented.** The generic browser host carries opaque row
payloads and applies decoded templates and changes through the existing
renderer. It counts the four core entries externally and supplies the clock
on submit and tick (CLIENT-1 through CLIENT-6 and CLIENT-10). It handles
sequencing, resume positions, reconnect replay, event outcomes, and
subscription retries (CLIENT-14 through CLIENT-17 and CLIENT-23 through
CLIENT-26). The host retains core-produced events, retry identities, and
dependencies. The core owns prediction, confirmation, provisional identity,
and rollback (CLIENT-42 through CLIENT-50).

**Tests added.** [Protocol tests](../../../runtime/row-client/test/protocol.test.ts)
cover the eight wire messages, five outcomes, canonical plan sets, malformed
frames, and UTF-16 code units. [Host tests](../../../runtime/row-client/test/host.test.ts)
cover bridge entry counts, clocks, immediate gesture rendering, a 50-item
batch, duplicates, queued frames at a gap, confirmed positions, reconnect,
all outcomes, provisional rekeying, busy windows and subscriptions, and
cleanup. The host tests exercise the host portions of T-CLIENT-3 through
T-CLIENT-5 and T-CLIENT-19 through a deterministic core fixture.

**Commands run and their results.**

- `deno fmt --check runtime/row-client`, `deno lint runtime/row-client`,
  `deno fmt --check`, and `deno lint` passed.
- `deno check runtime/row-client/src/mod.ts runtime/row-client/test/*.test.ts`,
  `deno check runtime/row-client/src/worker/core-worker.ts`,
  `deno run -A tasks/typecheck.ts runtime/row-client`, and `deno task check`
  passed.
- `deno task --cwd runtime/row-client test` passed five suites and 98 steps.
  The UTF-16 test failed with a lossy decoder mutant, and the duplicate
  delivery test failed with the duplicate guard removed.
- `deno task check-package-cycles`, `deno task check-dependency-direction`,
  and `deno task check-test-shuffle` passed.
- `deno task test-gap --base HEAD` against the starting commit `4dfc58e3c2`
  passed the one selected unit, with 32 recorded tests passing.
- `deno bundle --platform browser` built the main and worker modules. A
  dedicated worker ran all four entries against an ABI fixture in Deno and
  headless Chrome. The Chrome run loaded the fixture over HTTP with the
  WebAssembly MIME type.

**Decided without the specification.** The protocol uses CRAB v1 envelopes,
64-bit sequence numbers and positions, raw identifiers exposed as lowercase
hex, sorted raw 32-byte plan hashes, and numeric request IDs for subscription
and window replies. Events retain their original time for STORE-17. A new
socket starts at sequence one. During a gap, the first reply correlated to a
fresh subscribe establishes a sequence boundary. Peers must place any
superseded server output before that reply. A per-subscription delta can
advance positions with an empty row payload. The worker ABI packs the host
clock as little-endian binary64 immediately after the header and uses a
tagged unsubscribe target. The host schedules a paint after
accepted server deliveries.

**Specification problems found and work outstanding.** SERVER-8 assigns the
wire format to the Rust ABI crate. The checked-in ABI specifies the M1 scalar
entries, with no Rust definitions for the browser message envelopes, the
browser row exports, or the render payload. `RowClientHost` takes a
`HostCoreCodec` for gestures and render payloads and an already-authenticated
transport from its opener. The fixtures verify host routing, replay, and
rendering. Applying those fixtures does not establish real handler prediction,
allocation matching, policy checks, authentication, the early first-screen
paint, or the two-browser M3.7 milestone.
