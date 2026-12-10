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
check, and a change of which engine answers for it, and it can be undone by
pointing the space back at its untouched original. Moving everything at once
has no such step back. The order is therefore: a rehearsal on copies, then
spaces whose owners agree, then the rest, then removal.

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

- [ ] **Goal.** Spaces move in groups the owner chooses. For each: the
      original is made read-only, imported, checked by M12.1's script, and
      served by the new engine. The original is kept.
- **Rules.** A space whose check shows a difference does not move. Moving
  back is pointing the space at its original, and anything written in
  between is reported and not silently lost.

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

- [ ] **Goal.** This plan moves to `docs/history/` with its milestone
      records, and the specification's status changes from proposal to a
      description of the system.

## Gate

- Every space is served by the new engine, or is listed with the reason it
  is not.
- The targets hold on real spaces in the deployment.
- The replaced packages are gone, and the gates pass.
