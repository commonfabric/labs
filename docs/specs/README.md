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

## Index

- [Protected initialization](cfc-protected-initialization.md) — transaction-scoped initialization of protected cells, new defaulted fields, and references a collection builtin hands a sub-pattern

### Addressing and navigation

- [Random space identities](random-space-identities.md) (proposed; active
  deployment direction)
- [Post-quantum identities](hybrid-identity.md) (active): ML-DSA-65 keys, their
  `did:peer:3` identifiers, principal signatures, and the binding that moves an
  Ed25519 principal onto an ML-DSA-65 key
- [Common Fabric URLs](fabric-urls.md) (concept; no deployment planned)

### Pattern construction and authoring

- [Pattern testing](PATTERN_TESTING_SPEC.md)
- [Pattern update testing](pattern-update-testing.md)
- [Pattern construction](pattern-construction/README.md)
- [Pattern imports](pattern-imports/README.md)
- [TypeScript transformer](ts-transformer/README.md)
- [Schema generator](schema-generator/README.md)
- [Computed-cell identity](computed-cell-identity.md)
- [Content-addressed action identity](content-addressed-action-identity.md)
- [Content-addressed module loading](module-loading.md)
- [Piece source lifecycle](piece-source-lifecycle.md)
- [Hosted pattern authoring](hosted-pattern-authoring.md)
- [Scoped cell instances](scoped-cell-instances.md)
- [Static assets for iframe guests](iframe-static-assets.md) (parts 1–6
  built; part 7 proposed):
  images, fonts and audio a pattern ships, delivered to its guest as `data:`
  URLs, with data-file strings stored by reference

### Agent execution

- [Agent harness](agent-harness/README.md)
- [Agent browsing with separate WebKit sessions](agent-browsing-sessions.md)
  (active): read-only and locked-down browser sessions per run, blind actions
  under checker agents, and the person's data released to a site through
  declassifiers; the rules and contracts shared by CFS, labs and the Weaver

### Data, storage, and execution

- [JSON Schema](json_schema.md)
- [Link-schema precedence](link-schema-precedence.md)
- [Content-addressed schemas](content-addressed-schemas.md)
- [Sigil data model](data-model/sigil.md)
- [Sparse-array preservation](sparse-array-preservation.md)
- [Space model](space-model/README.md)
- [Formal space-model data specification](space-model-formal-spec/README.md)
- [Naming in collections](collection-naming.md)
- [The cell reference grammar](cell-reference-grammar.md)
- [Memory v2](memory-v2/README.md)
- [FUSE filesystem](fuse-filesystem/README.md)
- [SQLite builtins](sqlite-builtin/README.md)
- [Runner child-run ownership](runner-child-run-ownership.md)
- [Scheduler v2](scheduler-v2/README.md)
- [Server-primary execution](server-side-execution/README.md)
- [Verifiable execution](verifiable-execution/README.md)
- [Webhook ingress](webhook-ingress/README.md)
- [Test-run records](test-records.md)
- [Choosing which tests a change runs](test-selection.md)

### The compiled row runtime

- [The compiled row runtime](compiled-row-runtime/README.md) (proposal; not
  implemented) — a rewrite of most of the runtime, as fifteen modules that
  can each be reviewed apart: terms, targets and measurement, the pattern
  language, the compiler and plan, core execution, the data model, store
  and commit, queries and views, labels and policy, the client, effects and
  agents, the server host, spaces and servers, lifecycle and migration, and
  verification. The deployment moves to it once, and nothing in it exists
  for that move. Its implementation plan is in
  [`../plans/compiled-row-runtime/`](../plans/compiled-row-runtime/README.md).

### Contextual flow control and security

Contextual Flow Control is specified in `commonfabric/specs` under `cfc/`. The
documents here describe how this runtime arranges what that specification
requires, and
[`../development/cfc-spec-correspondence.md`](../development/cfc-spec-correspondence.md)
is the procedure for changing either. The change list below is closed to new
entries; a new gap is filed as a specs pull request.

- [CFC conformance statement](cfc-conformance-statement.md) — this runtime's
  answer to the specification's §18.6.4 checklist, with every known
  non-conformance and its direction
- [CFC commit preparation](cfc-commit-preparation.md)
- [Content-addressed CFC labels](content-addressed-cfc-labels.md)
- [CFC enforcement mode matrix](cfc-enforcement-matrix.md)
- [CFC specification change list](cfc-spec-changes.md)
- [Cross-space integrity](cfc-cross-space-integrity.md)
- [Exchange-rule authoring](cfc-exchange-rules-authoring.md)
- [Exchange-rule authoring extensions](cfc-exchange-rules-authoring-extensions.md)
- [Label-metadata confidentiality](cfc-label-metadata-confidentiality.md)
- [Observation classes](cfc-observation-classes.md)
- [Persisted declassification](cfc-persisted-declassification.md)
- [Sealed custody](cfc-custody-seal.md)
- [Range-scoped integrity](cfc-range-scoped-integrity.md)
- [Render-boundary composition](cfc-render-boundary-composition.md)
- [Runner future work](cfc-runner-future-work.md)
- [The stored CFC envelope](cfc-stored-envelope.md)
- [Template population](cfc-template-population.md)
- [Input-witnessed `TransformedBy`](cfc-transformed-by-input-witnesses.md)
- [Value-level provenance](cfc-value-level-provenance.md)
- [Per-write read-prefix provenance](cfc-write-prefix-provenance.md)
- [Write-destination reads](cfc-write-destination-reads.md)
- [Sandboxing](sandboxing/README.md)
- [Toolshed access control](toolshed-access-control.md)

### Shared profiles

- [Shared profile space](shared-profile-space.md)
- [Shared-profile participant rosters](shared-profile-rosters.md)
- [Profile delegation](profile-delegation.md) (design sketch): a profile
  space that owns itself and, before its key is destroyed, delegates to the
  core identity; the delegation is presented as a UCAN proof chain when a
  session opens

### Chat

- [FabriChat](fabrichat/README.md) (implemented, with the departures its
  README lists): a room per conversation, a
  per-user manager, and placements and adapters that show rooms in other
  spaces

### Files

- [FabriFile](fabrifile/README.md) (implemented, with the departures its README
  lists; no root names a store yet): a space's set of
  named files, each a record linking a blob, with its rendering in a module of
  its own
