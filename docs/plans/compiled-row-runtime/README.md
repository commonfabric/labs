# Implementation plan: the compiled row runtime

Status: not started.

This plan builds what
[the compiled row runtime specification](../../specs/compiled-row-runtime/README.md)
describes. It is written to be executed by one coordinating agent that
delegates work packages to subagents, with a person deciding at each gate.
[How to execute this plan](execution.md) says how that works: who does what,
what a work package brief contains, what counts as done, and when to stop and
ask.

The specification says what the system is. This plan says in what order it is
built, in what pieces, and what has to be true before the next piece starts.
Where the two disagree, the specification is right and this plan is fixed.

## Milestones

Each milestone is one file. It lists its work packages, which of them can run
at the same time, and its gate. A milestone starts when the gate before it
holds. The language lane is the exception: it needs no engine and runs beside
milestones 0 to 6.

- [ ] [M0 Controls, floors, and the reference machine](m0-controls-and-floors.md).
      Today's runtime measured under the target conditions, each operation
      written by hand with no engine, and the hardware named. No engine code.
- [ ] [M1 Core foundations](m1-core-foundations.md). The Cargo workspace, both
      builds in continuous integration, the function representation, the
      operation library, identity, the reference interpreter, the structural
      plan verifier, and the first kernel functions under the correspondence
      gate.
- [ ] [M2 Store and commit](m2-store-and-commit.md). The SQLite layout, the
      sequencer and its batches, event identity, the memory image, durability,
      and restart.
- [ ] [M3 One vote, end to end](m3-one-vote.md). The first slice: a
      hand-written plan, labels enforced, the recomputing evaluator, deltas, a
      minimal server host, a minimal browser host, three browsers. The
      paired-worlds test starts here.
- [ ] [M4 Views and demand](m4-views-and-demand.md). Incremental operators
      where a count requires them, parked and cold views, the change index,
      text and vector search, kept collections, the board and search
      workloads, and the server read targets.
- [ ] [M5 Rows that own state, and composition](m5-rows-and-composition.md).
      Sub-patterns per row, collections of instances, bindings and overrides,
      the room and Home workloads, and the choice of first screen.
- [ ] [M6 Many spaces on one server](m6-many-spaces.md). Reads and rules
      across spaces, and waking parked spaces.
- [ ] **Gate A.** Every target in
      [Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md#the-gate)
      holds on hand-written plans, apart from the targets across servers,
      the large-store targets, and the signed-interaction and
      speculative-burst targets of D52. The first need a second server host
      and are decided at [M10](m10-two-servers.md)'s gate, the second are
      decided at the gate of [the large-store lane](large-store-lane.md),
      and the third are decided at [M8](m8-client.md)'s gate, as the
      specification's gate says.
      The result is recorded, and a person decides whether the work
      continues.
- [ ] [The language lane](language-lane.md), beside M0 to M6. The language
      survey, the transition checker and its static flow check, with
      their diagnostics for patterns on today's runtime, the compiler's
      own checker in Rust, and the language's definition. It emits no
      plans before Gate A.
- [ ] [The contracts lane](contracts-lane.md), beside M3 to M11. What a
      client other than the browser connects through: sessions and
      features, addresses, describing and reading, outcomes, spaces and
      members, delegation, and invitations. It moves the command line,
      the mount, the inspector, the shell, and the agent harness onto
      them, and gives clients outside this repository a kit.
- [ ] [The harness lane](harness-lane.md), beside M1 to M12. The agent
      harness in Rust: the controls and floors, the records and their
      schemas, the conformance kit with its first scenarios passing
      against today's harness, the loop, the model gateway, the host
      protocol, the providers, the worker, and the console as a client.
      Most of it needs no engine. It replaces today's harness at the
      cutover.
- [ ] [M7 The compiler](m7-compiler.md). Lowering to plans, the complete plan
      verifier, the plain-evaluation test, the four workload patterns
      compiled from source and holding Gate A's targets, and a pattern
      saved to a server as its source and compiled there.
- [ ] [The large-store lane](large-store-lane.md), after M7. One space
      holds a mirrored store of a million rows and ten gigabytes of text,
      with every figure of the large-store targets held at each size from
      1,000 rows to that one, within the ratio TGT-42 states.
- [ ] [M8 The client](m8-client.md). Templates from JSX, bindings for the
      existing components, pending events, and trusted actions.
- [ ] [M9 Effects and agents](m9-effects-and-agents.md). Sinks, requests
      issued by derived values, embeddings for search, streaming, dialogs,
      and the agent harness.
- [ ] [M10 Two servers](m10-two-servers.md). Mirrors and leases, remote
      stages, the freshness fence, and revocation.
- [ ] [M11 Lifecycle and the rewrite of the patterns](m11-lifecycle-and-rewrite.md).
      Evolution, upgrades, undo, branches, releases and following, the
      transition tool, and the patterns the owner chooses rewritten
      against their originals' tests.
- [ ] [M12 Cutover](m12-cutover.md). The deployment moves to the new engine
      once, with every space, and the replaced packages are removed.

## What may run at the same time

| Lane | Milestones | Needs |
| --- | --- | --- |
| Measurement | M0, then the benchmark work packages of each milestone | Today's runtime, then each milestone's output |
| Core | M1, M2, M3, M4, M5, M6 in order | The lane's previous milestone |
| Language | The language lane, then M7 | The Cargo workspace of M0 for the compiler's checker, then Gate A |
| Client | The browser part of M3, then M8 | The entry points from M1 |
| Outside | M9, M10 | Gate A, and M7 for compiled workloads |
| Lifecycle | M11, M12 | M7 and M8 |
| Contracts | The contracts lane | M1 for its vectors and the address codec, M3 for sessions, then the milestone each package names |
| Harness | The harness lane | M0.4 for the workspace, M1.7 for the kernel crate, then the packages of the contracts lane that H.7 names and the milestone that H.13 names |
| Large stores | The large-store lane | M7 for the compiled workload, and C.1 and C.7 for the row client |

Within a milestone, work packages that own different files run at the same
time. Two work packages never write the same file.

The first aim is that every pattern can be written, CFC included, and that
the workloads hold their targets. M10, M11, and M12 come after that, and so
do the cases where access changes while work is in flight. The rulings
those need are parked
([Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed)).

No ruling holds up a milestone. A row with no ruling is built as the
specification proposes and marked. When the workloads hold their targets,
and again before [M12](m12-cutover.md), the owner goes through every row
that has no ruling, with the measurements, the survey's findings, and the
list of marked sites, and rules on each. Code that a ruling contradicts is
changed then. The cutover does not start while a marker names a row with
no ruling, unless the owner records for that row that it moves as built.

## Rules that hold for every milestone

These come from
[the lessons record](../../history/development/2026-12-09-compiled-relational-runtime-prototype/lessons.md).
[How to execute this plan](execution.md) gives the procedure for each.

1. **One slice at a time.** In a milestone that builds a workload, which is
   M3 and every milestone after it, the later work packages do not start
   until the first slice passes its meaning tests and holds its targets.
   M0, M1, M2, and the language lane build no workload. Their work packages
   run in the order, and at the same time, that each of those files states.
2. **Meaning before speed.** No latency is reported for a workload before the
   paired-worlds test, the recomputation test, and the batch test pass for
   it.
3. **A figure comes from the results script.** No one copies a number into a
   document, and every figure is printed beside its floor and its control.
4. **Counts are instrumented, not reported.** The code under test does not
   count its own work.
5. **Nothing is replaced silently.** A compiler or a verifier that cannot
   handle a case fails with a message, and the transition tool reports each
   thing it leaves behind. None substitutes a default.
6. **Nothing is keyed on a name.** No behavior depends on how an author
   spelled an identifier, named a relation, or ordered declarations.
7. **A CFC decision without a ruling is built as proposed and marked.**
   Work does not stop for a ruling. This holds for the rows of "Rulings
   needed" that are parked or open. A row the owner has ruled is built as
   ruled and carries no marker. A site built on an unruled row carries
   `RULING-PENDING(` and the identifier of the proposed requirement `)`,
   never admits what the proposal would refuse, and is behind a setting
   that is off by default where the proposal relaxes a rule. The marker
   script of [M0.8](m0-controls-and-floors.md) runs at every gate, and a
   gate does not hold when it fails. The owner rules on every such row
   after the build, with the measurements and the patterns written by
   then, and each ruling is filed under the correspondence procedure.
8. **A subagent's report is not evidence.** The coordinator runs the tests
   and reads the diff before a work package is marked done.
9. **The specification changes in the same pull request** as the code that
   shows it was wrong, with the reason.
10. **Each restart is a test.** Anything that holds in a running process is
    also checked after closing and reopening the database.

## Accepted proposals

- [How an instance is launched](launch-path.md) gives the form in which a
  person starts a server and serves the shell from this repository: one
  `cf` binary that is also the server host, browser files that Deno
  bundles at build time and a release build embeds, one command for a
  developer, what a first run sets up, and how the agent harness is pointed
  at a server. It is built before the cutover decision.
