---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M11 Lifecycle and the rewrite of the patterns

Milestone 11 of [the implementation plan](README.md). It builds what lets
data and patterns change over time (field evolution, plan upgrades, undo,
and branches), builds the tool for the one transition from today's runtime,
and rewrites the patterns the owner chooses in the new language.

Specification:
[Lifecycle and migration](../../../specs/compiled-row-runtime/13-lifecycle-and-migration.md),
and for M11.9
[Releases and following](../../../specs/compiled-row-runtime/25-releases-and-following.md).

Needs: [M7](m7-compiler.md) and [M8](m8-client.md). M11.7 also needs
[M9](m9-effects-and-agents.md) for a pattern that fetches, calls a model,
or runs an agent. Before M11.4 and M11.7 start, the owner gives the carry
list and the list of patterns to rewrite
([LIFE-29](../../../specs/compiled-row-runtime/13-lifecycle-and-migration.md#the-transition)).
Undo, recovery, and branch-local policy each have a row of
[Rulings needed](../../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed)
with no ruling. Each is built as its row's requirement proposes, and each
site is marked.

## Why the rewrite is held to the originals' tests

A rewritten pattern can pass every new test and still behave differently
from the pattern it replaces: a check on who may act that was implicit in
the old structure is lost, a view is no longer scoped to its room, or a
field can no longer be cleared. The original's tests are the record of what
the pattern did, so each rewrite runs them, including the tests of who may
act and who may see.

## Work packages

M11.1 first. M11.2 to M11.6 own different modules and run at the same time.
M11.8 needs M11.2. M11.9 needs M11.8, and its cases on two servers need
[M10](m10-two-servers.md).
M11.7 is many small packages, one per pattern or group, and starts when
M11.1's parity harness and M11.6's skill exist.

### M11.1 Tests for lifecycle, and the parity harness

- [ ] **Goal.** Tests for each lifecycle operation, and a harness that runs
      an existing pattern's unit and integration tests against its rewrite.
- **Needs.** [C.20 of the contracts lane](contracts-lane.md), whose
  command runs each counterpart. C.20 uses no branch, so it does not wait
  for M11.3.
- **Role.** Tester.
- **Files owned.** `runtime/core/tests/lifecycle/` and the parity harness
  under `patterns/`.
- **Tests to write.**
  - The second case of T-SERVER-2: while one space runs a migration, the
    95th percentile of every other space's commits stays within its bound.
  - A field added, renamed, and removed across three plan versions: rows
    written under each version read correctly under the last.
  - A plan upgrade on a populated space keeps the state of every site whose
    identifier is unchanged. State owned through a site the new plan lacks
    is kept for the retention period, is counted in the upgrade's report,
    and is read by nothing (LIFE-11). The upgrade is refused, with nothing
    changed, for each reason LIFE-12 lists: an identifier used with an
    incompatible type and no migration function, a loosened label, a
    changed export that a bound consumer does not accept, a missing or
    foreign lock, a migration function that fails verification, and a
    version of the function representation the core lacks.
  - One upgrade event moves every instance of a pattern in a space to the
    new plan, and no command upgrades one instance alone (LIFE-15).
  - An upgrade that raises an integrity floor verifies existing rows or
    checks them at read. It never treats them as meeting the new floor.
  - Undo restores a value as a fresh write under the join of its old label
    and the location's declared label. It restores no integrity that was
    bound to the earlier value (LIFE-19).
  - A branch tests a tightened policy without changing the main line, and a
    revocation on the main line applies in the branch.
  - A merge replays the branch's events on the main line in order, through
    the ordinary commit path. An event that is refused there is reported
    with its outcome, and the events after it still run and apply their
    writes through that commit path. The branch's row state is never
    copied to the main line (LIFE-23).
  - A recovery writes rows back to their values at an earlier position,
    leaves grants and revocations as they are, and leaves out rows whose
    expiry has passed. A grant made and a revocation made after that
    position are both still in force afterward. When one row would fail a
    floor raised since, the whole recovery is refused with a report and
    nothing is written (LIFE-24).
  - A transforming migration over 100,000 rows while events commit
    (T-LIFE-3), and each case of the migration table (T-LIFE-10).
  - The transition, for each kind on the carry list, on copies of real
    spaces: T-LIFE-5, T-LIFE-6, and T-LIFE-7. A carried entity has a new
    identifier and the transition principal as its issuer, and its rows
    equal what the same verb writes for any client.
  - For a stated set of viewers with different access, the fields of each
    carried entity, read through today's runtime on the copy, are compared
    with what the rewritten pattern's views return on the new engine
    (LIFE-35). The comparison is against the source and never against the
    tool's own output.
  - The transition runs on copies, offline, and can be repeated. A run
    made to fail at each of its steps leaves the originals byte for byte as
    they were (LIFE-38).
  - T-LIFE-12, against a test deployment of today's runtime.
  - T-LIFE-9 and T-LANG-16 for the four workload patterns, whose rewrites
    exist since the language lane: the parity map is complete, and each
    counterpart passes with no browser and through the rendered control.
- **Done when.** Each fails for the reason it states.

### M11.2 Field evolution and plan upgrades

- [ ] **Goal.** A schema change and a plan upgrade on a populated space do
      what the schema-change table and LIFE-10 to LIFE-17 say.
- **Read first.** Lifecycle and migration: "Field identifiers", "Schema
  changes", "Plan upgrades".
- **Files owned.** `runtime/core/exec/src/upgrade/` and the compiler's
  field-history file format.
- **Tests.** T-LIFE-1 to T-LIFE-4, T-LIFE-10, and the live plan-upgrade
  queue and restart cases of T-CALL-9 and T-CALL-11.
- **Done when.** M11.1's upgrade tests pass, and T-LIFE-3 holds its bound.

### M11.3 Undo, branches, and recovery

- [ ] **Goal.** Undo, branches, merge, and recovery do what LIFE-18 to
      LIFE-25 say.
- **Needs.** [C.8](contracts-lane.md) for `recover` evidence and space
  membership records. Its rows have no ruling and are built as proposed.
- **Read first.** Lifecycle and migration: "Undo and branches". Labels and
  policy: LABEL-51 to LABEL-53. Spaces and membership: SPACE-9, SPACE-20,
  SPACE-25.
- **Files owned.** `runtime/core/store/src/history/`.
- **Tests.** T-LIFE-8, and the point-in-time recovery cases of T-SPACE-5,
  T-SPACE-8, and T-SPACE-12.
- **Done when.** M11.1's tests of undo, branch, merge, and recovery and the
  point-in-time recovery cases of T-SPACE-5, T-SPACE-8, and T-SPACE-12 pass.

### M11.4 The transition tool

- [ ] **Goal.** A tool reads copies of today's databases and writes the
      kinds on the carry list to the new engine, with a report.
- **Needs.** [The contracts lane](contracts-lane.md): C.0 for the identity
  library, C.2 for the session it opens, C.4 for the addresses it writes
  for each person, C.7 for the outcome of each event it sends, C.8 for
  `create`, `grant`, `leave`, and evidence of the kind `terminal`, C.9
  for a profile's control statement, and C.11 for saving the rewritten
  patterns.
- **Read first.** Lifecycle and migration: "The transition".
  [The space clone rehearsal procedure](../../../development/space-clone-rehearsal.md).
- **Files owned.** `runtime/transition/`, a new package that M12.5 removes.
- **Rules.** The tool is a client: it holds a session of the transition
  principal and calls the rewritten patterns' verbs (LIFE-28). It adds
  nothing to the core, the plan format, the store, or the protocol, and a
  pattern gets no verb for its sake (LIFE-27). When a kind cannot be
  carried well through the verbs its pattern has, it is carried less well
  or taken off the list, and the owner decides which. The tool never writes
  to a database it reads. A thing it cannot carry is left out and reported,
  and does not stop the run (LIFE-30). It carries nothing as a reference
  because it looks like one (LIFE-32). It carries a principal as the
  identifier of its bound ML-DSA-65 key (LIFE-76), and it makes each
  carried space with `create`, `grant`, and `leave` (LIFE-77). The
  identity library's check of an earlier statement is called from this
  package and from nowhere in the engine.
- **Tests.** T-LIFE-5, T-LIFE-6, T-LIFE-7, T-LIFE-23.

### M11.5 The tools

- [ ] **Goal.** The `cf` command, the state inspector, and the
      file-system mount work against a space the transition wrote, and
      the transition tool itself connects, creates spaces, and writes
      through the same contracts.
- **Needs.** [The contracts lane](contracts-lane.md), which builds the
  tools (C.12, C.13) and what they connect through. This package builds
  no tool.
- **Read first.** Lifecycle and migration: "Tools", "Administration".
  [Surfaces](../../../specs/compiled-row-runtime/24-surfaces.md).
- **Files owned.** The cases that run each tool against a transitioned
  copy, beside the transition tool's tests.
- **Rules.** The transition tool sends `create` for each space it makes
  (SPACE-4) and holds no other way to make one.
- **Done when.** The conformance kit of C.18 passes against a server that
  holds a transitioned copy, for the command line, the mount, and the
  inspector's reading of that copy's file.

### M11.6 Where rewrites live, and the rewrite skill

- [ ] **Goal.** A rewritten pattern has a place in the tree that today's
      checks skip and the new checker covers, and an agent skill describes
      how one pattern is rewritten.
- **Files owned.** `tasks/pattern-files.ts`, `tasks/typecheck.ts`,
  `tasks/package-layout.ts`, and `skills/pattern-rewrite/`.
- **Rules.** `deno task cfcheck` collects every source file under
  `patterns/` for today's compiler, so a rewrite cannot sit beside its
  original there. This package chooses a parallel root for rewrites,
  excludes it from today's collection, and adds it to the new checker's.
  The four application patterns of the language lane's L.1 move there from
  the language package. The skill gives the loop for one pattern: the
  checker, the static flow check, the plain evaluation, and then the
  parity harness against the original's tests. It is written under
  `docs/development/skill-authoring.md`.
- **Done when.** `deno task cfcheck` and the new checker both pass with one
  rewritten pattern in the new root, and the skill has been used for that
  pattern by a worker that had not seen it.

### M11.7 The patterns

- [ ] **Goal.** Every pattern on the owner's list has a rewrite that passes
      its original's tests. A pattern that is not on the list is not
      rewritten, and M12.5 removes it with today's runtime.
- **Order.** `system`, then `product`, then `apps`, then `examples`,
  `showcase`, and `dev`, which is the order in which the categories may
  import each other.
- **One package per pattern or small group.** Each brief names the
  original, its tests, the census's findings for it, M11.6's skill, and
  the parity harness's command.
- **Rules.** A rewrite is a new file in M11.6's root, and the original
  stays the one today's runtime loads until the transition. A rewrite
  keeps every decision about who may act and who may see. Where the
  original's behavior was a defect, the rewrite fixes it and the pull
  request says so. A pattern that needs something the language
  lacks stops and goes to the owner. It is not worked around.
- **Tests.** T-LIFE-9 and T-LANG-16 for each pattern. The parity map lists
  every test of the original with its counterpart or with a recorded
  decision that it has none, and each counterpart passes with no browser
  and through the rendered control.
- **Baselines.** `deno task check-baselines-append-only` and
  `deno task check-pattern-tiers` hold.

### M11.8 Recompilation, and trust in a successor

- [ ] **Goal.** A plan is compiled again from the bundle its space holds
      and installed as an upgrade, the space records each lineage's
      succession, and a statement that names a plan holds for its
      successors where `successor_trust` is on.
- **Needs.** M11.2.
- **Read first.** Lifecycle and migration: LIFE-59 to LIFE-62. Labels and
  policy: LABEL-97, "Settings for proposed relaxations", and the open row
  on trust in a successor.
  [The correspondence procedure](../../../development/cfc-spec-correspondence.md),
  to classify the change before writing it.
- **Files owned.** `runtime/core/exec/src/upgrade/succession/`, and the
  kernel's check of a chain of succession statements.
- **Rules.** LABEL-97 has no ruling. It is built as proposed, each site is
  marked `RULING-PENDING(LABEL-97)`, and it is behind `successor_trust`,
  which is off unless a deployment sets it. No plan is recompiled because
  a space opened or a server started (LIFE-61). The decision of who may
  install a successor is made at one site (LIFE-60). This package admits
  an owner there, and M11.9 adds the follow.
- **Tests.** T-LIFE-15 and T-LABEL-32.

### M11.9 Releases and following

- [ ] **Goal.** A pattern's owner publishes a lineage and its releases. A
      space whose owner follows the lineage installs each later release
      whole, as one upgrade event that no session sends, with what it
      adds recorded. Each grant of
      [the table of FOLLOW-36](../../../specs/compiled-row-runtime/25-releases-and-following.md#what-carries-to-a-successor)
      carries to the successor as its row's check allows, and what
      FOLLOW-38 lists does not carry. A replacement map passes the grants
      of FOLLOW-58 to the pattern that replaces another.
- **Needs.** M11.8, [C.11](contracts-lane.md), and the statement vectors
  of [C.1](contracts-lane.md). The cases on two servers need
  [M10.4](m10-two-servers.md).
- **Read first.** Releases and following, all of it. Lifecycle and
  migration: LIFE-10 to LIFE-17 and LIFE-59 to LIFE-62. Labels and policy:
  LABEL-24, LABEL-97, LABEL-99, and the open rows that name a follow.
  Identity and delegation: IDENT-13 and IDENT-25. Across spaces and
  servers: "Mirrors and leases".
  [The correspondence procedure](../../../development/cfc-spec-correspondence.md),
  to classify the change before writing it.
- **Files owned.** `runtime/core/server/src/follow/` for occasions,
  staging, the material request, and the upgrade event the server
  submits. `runtime/core/exec/src/upgrade/follow/` for the admission of
  that event, the reach of a plan, and the difference between two. The
  relations for publications, releases, and follows in the monotone
  plane, and the directory's rows for the follows of a parked space. The
  one
  site of M11.8 that decides who may install a successor gains the follow
  case and stays one site.
- **Rules.** The package is built in this order, and each step lands with
  its tests: publication and release statements (FOLLOW-1 to FOLLOW-8).
  The follow record and its states (FOLLOW-9 to FOLLOW-15). Occasions and
  staging on one server (FOLLOW-16 to FOLLOW-20). The upgrade event, its
  acting principal, and the upgrade record (FOLLOW-21 to FOLLOW-30). Reach
  and its record (FOLLOW-31 to FOLLOW-35). What carries (FOLLOW-36 to
  FOLLOW-38). Two servers (FOLLOW-39 to FOLLOW-44). Recovery,
  deprecation, and the views and verbs (FOLLOW-45 to FOLLOW-52). The
  standing follow and the operator's command (FOLLOW-54, FOLLOW-55). The
  replacement map (FOLLOW-56 to FOLLOW-58). The rows of
  [Rulings needed](../../../specs/compiled-row-runtime/25-releases-and-following.md#rulings-needed)
  that the owner ruled are built as ruled and carry no marker: who
  records a follow (FOLLOW-10), a follow whose issuer left (FOLLOW-12),
  the acting principal (FOLLOW-27), whole installation (FOLLOW-32), the
  installer of a rule (FOLLOW-34), the standing follow (FOLLOW-55), and
  the replacement map (FOLLOW-56 to FOLLOW-58), except the one part of
  FOLLOW-58 named below. Each open row is built as proposed, and each
  site is marked with its requirement, as `RULING-PENDING(FOLLOW-28)` is
  for what a follow conveys. The follow relaxes nothing and has no
  setting. The parts of FOLLOW-37 and FOLLOW-58 that let a statement by
  hash hold for another plan are LABEL-97. Their sites are marked
  `RULING-PENDING(LABEL-97)` and stay behind `successor_trust` until
  that row is ruled. With the setting off, a follow still installs
  releases, and a replacement map still passes the binding of each
  paired sink and lets a delegation's scope admit each paired verb,
  and no sink or verb without a pair. No occasion compiles, fetches,
  verifies, or migrates on the path that opens a space (FOLLOW-18). The
  event holds the statements and the material it installs, so a replay
  of the log sends no message (FOLLOW-21). The server signs the upgrade
  record with its own key and holds no key of the issuer (FOLLOW-29). A
  `save` and a recompilation of a followed lineage are refused at the
  site that admits a save, and a `save` with `check` is not (FOLLOW-13).
- **Tests.** T-FOLLOW-2 to T-FOLLOW-15, T-LABEL-34, and T-IDENT-15.
  T-LIFE-14's case of a release with no follow.
- **Done when.** The tests pass, T-FOLLOW-5 holds its bound on the work
  at open, and T-FOLLOW-6 shows one upgrade event for ten sessions that
  open the space at once.

## Gate

- M11.1 passes.
- A plan recompiled from its stored bundle is installed as an upgrade with
  its succession recorded (T-LIFE-15). A statement that names a plan
  holds for its successors with `successor_trust` on and does not with it
  off (T-LABEL-32).
- A release its publisher signed reaches a following space on a second
  server and installs as one upgrade event that no session sent, acting
  as the follow's issuer (T-FOLLOW-6, T-FOLLOW-7, T-FOLLOW-11). A release
  that adds to what its pattern sends and admits is installed whole, with
  the difference in its record (T-FOLLOW-9). With no follow, a release
  installs nothing (T-LIFE-14).
- Every pattern on the owner's list is rewritten and passes its original's
  tests.
- The transition has run on a copy of each of the team's real spaces, with
  a report the owner has read. The report shows the check of LIFE-35 for
  its stated viewers and lists what was left behind.
- The tools work against a space the transition wrote.
