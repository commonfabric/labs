# Specs

Technical specifications of current and intended behavior. Everything here is
live documentation: when the behavior a spec describes changes, the spec must
change in the same commit (see [`../README.md`](../README.md)).

Two kinds of documents graduate out of this tree into
[`../history/specs/`](../history/specs/):

- an implementation plan or work order whose work is complete or abandoned;
- a design document for a change that shipped, where the document describes
  the delta or the decision rather than the resulting system.

Two kinds stay here even when the work behind them is finished: a spec that
remains the best description of the shipped subsystem, and a decision record
whose decision still governs current behavior (archive it only when the
decision is reversed or superseded).

## Compiled row runtime

[The runtime specification](compiled-row-runtime/README.md) defines how the
compiler turns patterns into plans, how the engine executes them, and how
clients and servers exchange labeled rows. The
[implementation plan](../plans/compiled-row-runtime/README.md) tracks the
work for each module.

- [Scoped instances](scoped-cell-instances.md) explains the space, user and
  session partitions that module 05 uses.
- [Static assets for iframe guests](iframe-static-assets.md) describes what
  a pattern supplies to a guest under module 09.

- [Post-quantum identities](hybrid-identity.md) (active): ML-DSA-65 keys, their
  `did:peer:3` identifiers, principal signatures, and the binding that moves an
  Ed25519 principal onto an ML-DSA-65 key
- [Private pattern data files](pattern-index-private-data-files.md) describes
  local storage for private versions in the pattern index.

The [historical index](../history/INDEX.md#runtime-specifications-superseded-at-cutover)
lists the cell runtime, Memory v2, server execution, transformer, schema
generator and related designs in [the archive](../history/specs/). Each
record names its successor in the compiled row specification.

## Contextual Flow Control

The authority for CFC decisions is `commonfabric/specs` under `cfc/`.
[Labels and policy](compiled-row-runtime/08-labels-and-policy.md) describes
where the engine checks them. Follow the
[correspondence procedure](../development/cfc-spec-correspondence.md)
when changing an implementation or filing a gap.

- [Conformance statement](cfc-conformance-statement.md) records the
  reactive-runtime profile against the pinned specification, including
  agent browsing and web fetches.
- [Enforcement matrix](cfc-enforcement-matrix.md) defines the combinations
  of settings that the agent harness audit checks. Its
  [citation table](../../runtime/cf-harness/audit/citations.ts) pins the
  clauses the audit uses.
- [Render-boundary composition](cfc-render-boundary-composition.md) defines
  the display rules referenced by module 09.
- [Specification change list](cfc-spec-changes.md) tracks open rulings
  until each has a specs pull request. File new gaps directly in specs.

## Agent execution

- [Agent harness](agent-harness/README.md) defines the contracts for runs,
  tools and policy enforcement.
- [Agent browsing](agent-browsing-sessions.md) covers separate WebKit
  sessions, checked actions and the release of data to a site.
- [Sandboxing](sandboxing/README.md) covers execution boundaries, clocks
  and browser isolation.

## Products and filesystem

[Surfaces](compiled-row-runtime/24-surfaces.md) describes client access to
rows. The [launch plan](../plans/compiled-row-runtime/launch-path.md) covers
the mount's client. The [historical index](../history/INDEX.md#runtime-specifications-superseded-at-cutover)
includes the Cell contracts for FabriChat, FabriFile and FUSE.

## Test infrastructure

- [Test-run records](test-records.md) defines what a run reports.
- [Test selection](test-selection.md) defines which tests a change runs.
