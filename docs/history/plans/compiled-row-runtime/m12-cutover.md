---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M12 Cutover

Milestone 12 of [the implementation plan](README.md). The deployment moves
from today's runtime to the new engine once, with every space, and the
packages the new engine replaces are removed.

Specification:
[Lifecycle and migration](../../../specs/compiled-row-runtime/13-lifecycle-and-migration.md),
"The transition", and the table of what is replaced and what is kept in
[the specification's overview](../../../specs/compiled-row-runtime/README.md).

Needs: [M11](m11-lifecycle-and-rewrite.md), and
[M9](m9-effects-and-agents.md) and [M10](m10-two-servers.md) for whatever
the rewritten patterns use.

## Why there is one cutover

Today's runtime has not been launched to the public, so the deployment can
stop for the length of the transition and can lose what is not on the carry
list. That makes one move of everything the simplest move there is: no
space is ever linked to a space on the other engine, no gateway translates
reads between the engines, and nothing in the new engine exists for the move
(LIFE-26, LIFE-27). The cost is that a mistake reaches every space. What
limits it is that the transition is rehearsed on copies of every space
until the owner accepts its report (LIFE-38), that today's databases are
never written and today's runtime resumes if the owner says no (LIFE-36),
and that the databases are kept as an archive afterward (LIFE-37). The
order is therefore: rehearsals on copies, the deployment made ready, the
switch, then removal.

## Work packages

Each package here changes something outside the repository or removes
something others depend on. Each is confirmed by the owner before it runs.

### M12.1 Rehearsal on copies

- [ ] **Goal.** The whole transition runs on copies of every space on the
      team's deployment. Each space with carried data is opened in a
      browser on the new engine and compared with the original by a
      script: the carried entities, their visible values for each member,
      and the targets met on the real data.
- **Read first.** Lifecycle and migration: "The transition".
  [The space clone rehearsal procedure](../../../development/space-clone-rehearsal.md).
- **Role.** The measurer runs it. The record lists every difference and
  everything left behind, per kind.
- **Rules.** A rehearsal is repeated after each change to a carry map or to
  a rewritten pattern. Nothing is added to the engine to remove a
  difference (LIFE-27): the carry map changes, the kind is taken off the
  list, or the owner accepts the difference.
- **Done when.** The owner has read the record of the last rehearsal and
  accepted it.

### M12.2 The deployment

- [ ] **Goal.** The server host is installed in the deployment, serving no
      client, with backup, monitoring, and the counts of work visible to an
      operator.
- **Read first.**
  [Server host](../../../specs/compiled-row-runtime/11-server-host.md):
  configuration, deployment, backup, "Observability". The deployment
  documents indexed in `docs/development/README.md`.
- **Rules.** A backup is restored once, as a test, before the switch.
- **Tests.** T-SERVER-14's backup and deployment-restore cases.

### M12.3 The switch

- [ ] **Goal.** The deployment is served by the new engine, by the steps of
      LIFE-36.
- **Read first.** Lifecycle and migration: "The transition".
- **Rules.** In order: today's runtime stops admitting events for every
  space, runs every event it has admitted to an outcome, and syncs. The
  transition tool reads copies taken at that position and writes to the
  new engine through sessions of the transition principal. The new
  engine's host admits no other session yet. M12.1's script checks the
  result and the report is printed. The owner reads the report and says
  whether the new engine opens. If the owner says no, today's runtime
  resumes with its databases as they were, and what the tool wrote is
  discarded. After the new engine opens there is no moving back (LIFE-37).
  Today's databases are kept, unwritten, as an archive, and a defect found
  afterward is repaired on the new engine.
- **Tests.** T-LIFE-12.

### M12.4 Live documentation

- [ ] **Goal.** Every live document that describes today's runtime in a
      part the new engine replaces is rewritten for the new engine or
      archived, in the pull request that makes it untrue.
- **Read first.** `docs/README.md`.
- **Rules.** `deno task docs-links --orphan`, `deno task check-docs`, and
  `deno task check-skill-facts` hold. Skills and `AGENTS.md` files that
  name replaced paths are updated.

### M12.5 Removal

- [ ] **Goal.** The packages and code paths the new engine replaces are
      removed, with their tests, flags, and continuous-integration lanes.
- **Read first.** The overview's table of what is replaced.
  `docs/development/EXPERIMENTAL_OPTIONS.md` for the flags.
- **Rules.** One pull request per package. Nothing is removed before the
  switch. The patterns that were not rewritten, the originals of those
  that were, and M11.4's transition tool are removed here.
  `base/pattern-compiler/` supplies plain evaluation and the plan codec.
- **Names at cutover.** Merging `compiled-row/v2` selects the Rust `cf`
  binary through `bin/cf`, with `CF_*` settings and `~/.cf/` state.
  The shell serves Home at `/`, invitations at `/join` and canonical
  addresses as single path components. The active tree is `patterns/`.
  Keep `patterns-legacy/` as read-only porting material outside live gates.
- **Checks.** `deno task check-dependency-direction`,
  `deno task check-package-cycles`, and `deno task check-unused-deps` hold
  after each.

### M12.6 The plan is archived

- [ ] **Goal.** This plan is archived with its milestone records, and the
      specification's status changes from proposal to a description of the
      system.
- **Read first.** `docs/README.md`, "Moving a document from live to
  historical". `docs/history/README.md`.
- **Rules.** The plan's directory moves with `git mv` to
  `docs/history/plans/compiled-row-runtime/`. Each moved file gets the
  metadata header. Links to the plan from elsewhere in the repository are
  repointed, links inside the moved files are fixed, and the plan's entry
  in `docs/plans/README.md` is removed. `docs/history/INDEX.md` gets a
  single-line entry that covers the directory.
  `deno task check-docs-history-index` and `deno task docs-links --orphan`
  hold afterward.

## Gate

- No marker names a row of "Rulings needed" that has no ruling, or the
  owner has recorded for each such row that it moves as built.
- The deployment is served by the new engine, and the record lists what
  was carried and what was left behind.
- The targets hold on real spaces in the deployment.
- The replaced packages are gone, and the gates pass.
- Every surface in
  [Surfaces](../../../specs/compiled-row-runtime/24-surfaces.md) has passed
  the conformance kit of [the contracts lane](contracts-lane.md), or the
  owner has recorded for that surface that the deployment moves without
  it.
- Every person and profile to be carried has a binding in the record
  that decides it, or is in the report as left behind (LIFE-76).
- No client of the replaced runtime can open a session: the server has
  one form and accepts the handshake of module 17 and no other (CONN-23,
  T-CONN-13).
