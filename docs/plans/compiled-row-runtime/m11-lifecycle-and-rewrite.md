# M11 Lifecycle and the rewrite of the patterns

Milestone 11 of [the implementation plan](README.md). It builds what lets
data and patterns change over time (field evolution, plan upgrades, undo,
branches, and the import of existing spaces) and rewrites every remaining
pattern in the new language.

Specification:
[Lifecycle and migration](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md).

Needs: [M7](m7-compiler.md) and [M8](m8-client.md). Undo, recovery, and
branch-local policy need their rows of
[Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).

## Why the rewrite is held to the originals' tests

A rewritten pattern can pass every new test and still behave differently
from the pattern it replaces: a check on who may act that was implicit in
the old structure is lost, a view is no longer scoped to its room, or a
field can no longer be cleared. The original's tests are the record of what
the pattern did, so each rewrite runs them, including the tests of who may
act and who may see.

## Work packages

M11.1 first. M11.2 to M11.5 own different modules and run at the same time.
M11.6 is many small packages, one per pattern or group, and starts when
M11.1's parity harness exists.

### M11.1 Tests for lifecycle, and the parity harness

- [ ] **Goal.** Tests for each lifecycle operation, and a harness that runs
      an existing pattern's unit and integration tests against its rewrite.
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
    and the location's declared label. It never restores a label.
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
  - An imported space gives, for each pattern, the rows its handlers would
    have written from the same events. Identities are kept byte for byte.
    Each label is compared with the original's and the difference is
    reported with a verdict.
  - For a stated set of viewers with different access, each value the
    source pattern's result exposes on the copy, read through today's
    runtime, equals what the corresponding view returns on the new engine
    (LIFE-35). The comparison is against the source and never against the
    import's own output.
  - An import runs on a copy, offline, and can be repeated.
  - An import made to fail at each of its steps leaves the copy marked as
    not imported and the original byte for byte as it was, and sets no
    engine mark. A retry after the failure succeeds (LIFE-38).
- **Done when.** Each fails for the reason it states.

### M11.2 Field evolution and plan upgrades

- [ ] **Read first.** Lifecycle and migration: "Field identifiers", "Plan
      upgrades".
- **Files owned.** `runtime/core/exec/src/upgrade/` and the compiler's
  field-history file format.

### M11.3 Undo, branches, and recovery

- [ ] **Needs.** The rulings.
- **Read first.** Lifecycle and migration: "Undo and branches". Labels and
  policy: LABEL-51 to LABEL-53.
- **Files owned.** `runtime/core/store/src/history/`.

### M11.4 Import

- [ ] **Goal.** An importer reads a copy of an existing space's database
      and writes a new one, with a report.
- **Read first.** Lifecycle and migration: "Import".
  [The space clone rehearsal procedure](../../development/space-clone-rehearsal.md).
- **Files owned.** `runtime/core/import/`.
- **Rules.** The importer never writes to the space it reads. A value it
  cannot represent stops the import with the value's location. It imports
  nothing as a capability because it looks like one. Its report holds the
  label verdicts and the result of the equivalence check of LIFE-35 for
  the stated viewers, and an import whose check finds a difference is not
  marked as imported. A failure at any step marks the copy as not imported
  and leaves the original unchanged (LIFE-38).
- **Tests.** T-LIFE-5, T-LIFE-6, T-LIFE-7.

### M11.5 The tools

- [ ] **Goal.** The `cf` command, the state inspector, and the filesystem
      mount work against the new engine through its protocol.
- **Read first.** Lifecycle and migration: "Tools".
- **Files owned.** Adapters in `runtime/cli/`, `runtime/state-inspector/`,
  and `runtime/fuse/`.
- **Rules.** An adapter is selected only for a space the directory marks as
  on this engine, so a space on today's runtime takes its existing path
  unchanged. `deno task check-command-docs` and
  `deno task check-completion-slots` hold after each change.

### M11.6 The patterns

- [ ] **Goal.** Every pattern that `deno task cfcheck` compiles has a
      rewrite that passes its original's tests, or a decision by the owner
      that it is retired.
- **Order.** `system`, then `product`, then `apps`, then `examples`,
  `showcase`, and `dev`, which is the order in which the categories may
  import each other.
- **One package per pattern or small group.** Each brief names the
  original, its tests, the census's findings for it, and the parity
  harness's command.
- **Rules.** A rewrite is a new file beside its original, and the original
  stays the one today's runtime loads until the space moves. A rewrite
  keeps every decision about who may act and who may see. Where the
  original's behavior was a defect, the rewrite fixes it and the pull
  request says so. A pattern that needs something the language
  lacks stops and goes to the owner. It is not worked around.
- **Baselines.** `deno task check-baselines-append-only` and
  `deno task check-pattern-tiers` hold.

## Gate

- M11.1 passes.
- Every pattern is rewritten and passes its original's tests, or is
  retired by decision.
- A copy of each of the team's real spaces imports with a report the owner
  has read. Each report shows the equivalence check of LIFE-35 passing for
  its stated viewers.
- The tools work against an imported space.
