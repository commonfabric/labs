# M11 Lifecycle and the rewrite of the patterns

Milestone 11 of [the implementation plan](README.md). It builds what lets
data and patterns change over time (field evolution, plan upgrades, undo,
and branches), builds the tool for the one transition from today's runtime,
and rewrites the patterns the owner chooses in the new language.

Specification:
[Lifecycle and migration](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md).

Needs: [M7](m7-compiler.md) and [M8](m8-client.md). M11.7 also needs
[M9](m9-effects-and-agents.md) for a pattern that fetches, calls a model,
or runs an agent. Before M11.4 and M11.7 start, the owner gives the carry
list and the list of patterns to rewrite
([LIFE-29](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md#the-transition)).
Undo, recovery, and branch-local policy need their rows of
[Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).

## Why the rewrite is held to the originals' tests

A rewritten pattern can pass every new test and still behave differently
from the pattern it replaces: a check on who may act that was implicit in
the old structure is lost, a view is no longer scoped to its room, or a
field can no longer be cleared. The original's tests are the record of what
the pattern did, so each rewrite runs them, including the tests of who may
act and who may see.

## Work packages

M11.1 first. M11.2 to M11.6 own different modules and run at the same time.
M11.7 is many small packages, one per pattern or group, and starts when
M11.1's parity harness and M11.6's skill exist.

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
- **Tests.** T-LIFE-1 to T-LIFE-4, and T-LIFE-10.
- **Done when.** M11.1's upgrade tests pass, and T-LIFE-3 holds its bound.

The private operator queue supports an online cutover for installed local
patterns that keep their view, browser descriptor, verb signatures, and
authority. The request names the expected executable digest and lock
revision. The first slice accepts a stable-identifier rename or a typed
defaulted addition. A compatible addition runs in one bounded writer turn,
with up to 512 stored rows, 4 MiB of existing encoded rows, and 16 added
fields. Neighboring spaces keep their independent writer turns. New committed
event batches record their executable digest and lock revision, including
when a rename preserves the digest.

The installed Checklist rehearsal covers concurrent writes, an existing
subscription, a previous event payload and receipt replay, invalid candidates,
the row bound, a neighboring space, parking, and reopen. General transforming
migrations, mixed-version browser contracts, and replay of historical
batches without explicit plan metadata remain open.

The private migration endpoint can transform an existing locked Integer
field in one local public primitive relation. The verified shift writes
a shadow table in logged keyset turns. Triggers record writes and deletes
against the current table in the event transaction. Each turn processes
at most 64 rows and checks a one-millisecond work target between rows.
When the remaining dirty keys fit in one turn, that turn rechecks them
and swaps the table names before admitting the next event. The old table
remains durable for later reclamation. A persisted cursor supports resume.

The 100,000-row rehearsal submits events to the target space during the
transform and compares end-to-end durable-event p95 with an idle-migration
control. Its provisional ratio guard is 10× on the same machine. It checks
every transformed value, live writes and deletes, old receipt replay, and
process kills after a logged turn and after cutover. Arbitrary typed transform
functions, protected relations, dependent indexes and derived relations,
production latency qualification and forced kills
inside every transaction remain open.

In one local debug run, 3,254 same-space HTTP writes completed during
the migration. Durable-event p95 was 5.92 ms without migration and 9.28 ms
during migration (1.57×). The 3,262 backfill turns took at most 1.12 ms
before entering COMMIT, and the final cutover turn took 22.41 ms end to end.

The cross-space rehearsal in `server/tests/migration_fairness.py` measures
durable votes in each of 92 open spaces while a 93rd space transforms
500,000 rows. It samples across the migration and compares each space
with its own control rounds before and after the transform.

The operator host discovers interrupted drain-to-completion jobs at startup
and resumes through the same bounded writer queue. Explicitly paused jobs
keep their durable cursor until requested again. A separate private
reclamation turn removes at most 64 retired rows after the durable batch
floor crosses the cutover and no subscription lease covers the workload.
The retired-layout identity and both audit logs remain. The recovery fixture
kills the host while the transform request is still pending, drives ordinary
events during automatic resume, and kills again after a reclamation turn.
It also checks refusal with a missing or inconsistent floor and with an
active subscriber. Production advancement of the history floor remains a
retention-policy decision.

In the combined debug rehearsal with WAL pressure handling enabled, the
host was killed while the transform request was pending after 17 durable
turns had copied 557 of 8,192 rows. After restart, 321 ordinary HTTP writes
completed during automatic recovery. Reclamation resumed after a second
process kill and completed in 128 further turns, with 16 interleaved
read/write checks. The reclaim audit accounts for all 8,192 retired rows. A separate
100,000-row run on the same build completed 4,667 overlapping same-space
writes in 4,668 migration turns. Durable-event p95 was 20.18 ms in the
control and 57.78 ms during migration (2.86×). The slowest pre-COMMIT
turn took 6.00 ms against the one-millisecond work target, and cutover
took 36.27 ms end to end. The rehearsal allows up to 180 seconds for the
operator request and retains the 10× p95 ratio guard.

The same protocol also supports typed Boolean inversion with
`operation: "invertBoolean"`. It retains the field ID and the original
Integer `offset` request format. The Boolean fixture pauses a 512-row
job, updates a row, kills the host, and checks the full Boolean result,
the original receipt, and the post-cutover reopen. A request naming
both operations or selecting a field of the wrong type is refused.

### M11.3 Undo, branches, and recovery

- [ ] **Goal.** Undo, branches, merge, and recovery do what LIFE-18 to
      LIFE-25 say.
- **Needs.** The rulings.
- **Read first.** Lifecycle and migration: "Undo and branches". Labels and
  policy: LABEL-51 to LABEL-53.
- **Files owned.** `runtime/core/store/src/history/`.
- **Tests.** T-LIFE-8.
- **Done when.** M11.1's tests of undo, branch, merge, and recovery pass.

An operator can checkpoint one selected installed workload with public
primitive writer-owned rows in an unlabeled store. The fork uses the same
source artifact and row identities with fresh credentials and event history.
Comparison reports changes by relation and key, including Checklist and an
independently installed Tool Library. Origin receipts remain with the
original store.

A supported public workload with a verified boolean inverse accepts
`POST /api/{workload}/undo` with an `id` and `originalEventId`. Checklist
and Equipment Inventory exercise this route. The
host keeps receipts for this operation separately from authored verbs.
For Checklist it restores the `done` column through the ordinary `check` handler,
with the undo caller's current writer authorization and its own durable
receipt. A newer patch to the row produces a retained skipped outcome,
even if a later writer put the same value back. The original receipt and
any other rows remain intact. The guard reads at most 257 recent batch
records from the selected partition’s indexed history. New committed changes
record their actual before and after Boolean by admission ingress in that
same transaction. The guard uses that record to undo one direct caller event
from a shared batch, including after restart. Any later same-batch change
to its row causes a skip even if the Boolean has returned to the original
result. Older batches without these records remain eligible only for the
prior singleton rule.

The disposable two-writer HTTP fixture committed 64 distinct updates with
16 concurrent requests. Across two debug-host runs the largest batch had
14–15 updates, the burst took 100–352 ms, and the retained undo took 11–30 ms.
The fixture restarts before and after undo and checks that the undone mark
and its exact receipt survive. A native case exercises same-batch changes away
from and back to the original value.

Labeled stores, rules, remote and fenced admissions, and other plans are
outside this fixture. Physical compaction of retained per-event evidence,
general undo, redo, branch overlays, merge replay, and owner recovery remain
open.

### M11.4 The transition tool

- [ ] **Goal.** A tool reads copies of today's databases and writes the
      kinds on the carry list to the new engine, with a report.
- **Read first.** Lifecycle and migration: "The transition".
  [The space clone rehearsal procedure](../../development/space-clone-rehearsal.md).
- **Files owned.** `runtime/transition/`, a new package that M12.5 removes.
- **Rules.** The tool is a client: it holds a session of the transition
  principal and calls the rewritten patterns' verbs (LIFE-28). It adds
  nothing to the core, the plan format, the store, or the protocol, and a
  pattern gets no verb for its sake (LIFE-27). When a kind cannot be
  carried well through the verbs its pattern has, it is carried less well
  or taken off the list, and the owner decides which. The tool never writes
  to a database it reads. A thing it cannot carry is left out and reported,
  and does not stop the run (LIFE-30). It carries nothing as a reference
  because it looks like one (LIFE-32).
- **Tests.** T-LIFE-5, T-LIFE-6, T-LIFE-7.

### M11.5 The tools

- [ ] **Goal.** The `cf` command, the state inspector, and the filesystem
      mount work against the new engine through its protocol.
- **Read first.** Lifecycle and migration: "Tools".
- **Files owned.** Adapters in `runtime/cli/`, `runtime/state-inspector/`,
  and `runtime/fuse/`.
- **Rules.** An adapter is selected by the kind of server the tool
  connects to, so a tool pointed at today's runtime takes its existing
  path unchanged until M12.5 removes that path.
  `deno task check-command-docs` and `deno task check-completion-slots`
  hold after each change.
- **Tests.** T-LIFE-11.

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
  The four L.1 survey patterns live under `row-patterns/survey/`, beside the
  executable rewrites in `row-patterns/playable/`. The skill gives the loop for one pattern: the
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

## Gate

- M11.1 passes.
- Every pattern on the owner's list is rewritten and passes its original's
  tests.
- The transition has run on a copy of each of the team's real spaces, with
  a report the owner has read. The report shows the check of LIFE-35 for
  its stated viewers and lists what was left behind.
- The tools work against a space the transition wrote.
