# M12 Cutover

Milestone 12 of [the implementation plan](README.md). Spaces move from
today's runtime to the new engine, the deployment follows, and the packages
the new engine replaces are removed.

Specification:
[Lifecycle and migration](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md),
"One engine per space", and the table of what is replaced and what is kept
in [the specification's overview](../../specs/compiled-row-runtime/README.md).

Needs: [M11](m11-lifecycle-and-rewrite.md), and
[M9](m9-effects-and-agents.md) and [M10](m10-two-servers.md) for whatever
the spaces being moved use.

## Why cutover is per space

A space is served by one engine at a time. Moving one space is an import, a
check, and a change of which engine answers for it. Until that change the
original serves the space, and a failed import or a failed check leaves the
space where it was. The change itself sets the engine mark, which is never
cleared (LIFE-45), so after it there is no moving back. Spaces that link
to each other move as one group (LIFE-54), so the unit is the group, and
moving one group at a time limits a mistake at that step to that group.
The order is therefore: a rehearsal on copies, then spaces whose owners
agree, then the rest, then removal.

## Work packages

Each package here changes something outside the repository or removes
something others depend on. Each is confirmed by the owner before it runs.

### M12.1 Rehearsal on copies

- [ ] **Goal.** Every space on the team's deployment is imported from a
      copy, opened in a browser on the new engine, and compared with the
      original by a script: the same pieces, the same visible values for
      each member, and the targets met on the real data.
- **Read first.**
  [The space clone rehearsal procedure](../../development/space-clone-rehearsal.md).
- **Role.** The measurer runs it. The record lists every difference.
- **Done when.** The owner has read the record.

### M12.2 The deployment

- [ ] **Goal.** The server host runs in the deployment beside today's
      server, with backup, monitoring, and the counts of work visible to an
      operator.
- **Read first.**
  [Server host](../../specs/compiled-row-runtime/11-server-host.md):
  configuration, deployment, backup, "Observability". The deployment
  documents indexed in `docs/development/README.md`.
- **Rules.** A backup is restored once, as a test, before any space moves.

### M12.3 The groups that move together

- [ ] **Goal.** Every space is in a group that is imported together, and no
      link crosses from a group that has moved to one that has not.
- **Read first.** Lifecycle and migration: "One engine per space". There is
  no gateway between the engines (LIFE-47).
- **Rules.** The import tool's report of crossing links is empty for each
  group before the group moves. A group that cannot be made closed is
  brought to the owner, and nothing is built to translate reads between the
  engines.

### M12.4 Spaces move

- [ ] **Goal.** Spaces move in groups the owner chooses, each by the steps
      of LIFE-54. The original is kept.
- **Read first.** Lifecycle and migration: "Import", "One engine per
  space".
- **Rules.** A group of M12.3 moves whole or not at all: admission stops
  for every member before any is imported, the marks and the routing of
  all members change in one directory transaction, and if any member's
  import or check fails, every member resumes on today's runtime and no
  mark is set. For each space, in order: today's runtime stops admitting
  events for it, runs every event it has admitted to an outcome, and
  syncs. The importer reads a copy taken at that position. M12.1's script
  checks the import. The directory then sets the engine mark and changes
  which engine answers for the space in one transaction. An event that
  arrives between the stop and the switch is refused with an outcome that
  tells the client to send it again, and it runs once, on the new engine.
  A space whose import fails or whose check shows a difference does not
  move, and neither does the rest of its group: admission resumes on
  today's runtime, and no mark is set. After
  the mark is set there is no moving back (LIFE-55). The original database
  is kept, unwritten, for comparison, and a defect found afterward is
  repaired on the new engine.
- **Tests.** T-LIFE-12.

### M12.5 Live documentation

- [ ] **Goal.** Every live document that describes today's runtime in a
      part the new engine replaces is rewritten for the new engine or
      archived, in the pull request that makes it untrue.
- **Read first.** `docs/README.md`.
- **Rules.** `deno task docs-links --orphan`, `deno task check-docs`, and
  `deno task check-skill-facts` hold. Skills and `AGENTS.md` files that
  name replaced paths are updated.

### M12.6 Removal

- [ ] **Goal.** The packages and code paths the new engine replaces are
      removed, with their tests, flags, and continuous-integration lanes.
- **Read first.** The overview's table of what is replaced.
  `docs/development/EXPERIMENTAL_OPTIONS.md` for the flags.
- **Rules.** One pull request per package. Nothing is removed while a
  space still depends on it. `deno task check-dependency-direction`,
  `deno task check-package-cycles`, and `deno task check-unused-deps` hold
  after each.

### M12.7 The plan is archived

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

- Every space is served by the new engine, or is listed with the reason it
  is not.
- The targets hold on real spaces in the deployment.
- The replaced packages are gone, and the gates pass.
