# Experimental Flags Registry

This is the single central registry of experimental flags in the repository. An
experimental flag is a toggle that gates the incremental rollout of an
in-progress feature: it lets the new behavior ship in a dormant state, be
enabled deliberately for testing or dogfooding, and be graduated to always-on
(or removed) once the feature is finished.

There is no single place in the code that enumerates every flag, because flags
live in different layers (the runner, the memory protocol, the storage layer,
and the shell). This document is the human-maintained index that ties them
together. If you add, change, graduate, or remove a flag, update this document
in the same change.

> **Maintaining this document.** Each section records who added the flag, what
> it gates, its current default, its intended end state, and the concrete path
> to removing it. When you touch a flag, update its section and the summary
> table, and move the date and status line forward. When you delete a flag, move
> its section to
> [Appendix A: Removed and never-shipped
flags](#appendix-a-removed-and-never-shipped-flags) rather than deleting the
> record, so the history stays discoverable.

**Last reviewed:** 2026-10-15. Each flag's section carries the date its status
was last checked against the code.

## Summary table

| Flag                                                                        | Toggle via                                                                                                                                      | Default today                                                                        | Originally added by                                   | Planned end state                                                                                                                                                                                                                 | Status                                                                          |
| --------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ----------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| [`modernCellRep`](#moderncellrep)                                           | `EXPERIMENTAL_MODERN_CELL_REP` env, or `RuntimeOptions.experimental`                                                                            | off                                                                                  | Dan Bornstein (#3818)                                 | graduate to always-on, then delete flag                                                                                                                                                                                           | implemented, off by default                                                     |
| [`contentAddressedSchemas`](#contentaddressedschemas)                       | `EXPERIMENTAL_CONTENT_ADDRESSED_SCHEMAS` env / shell build define, or `RuntimeOptions.experimental`                                                                  | on                                                                                   | Robin McCollum (PR #5833)                             | finish the spec's Phase 3 (retire transport schema compression for link positions), then delete flag                                                                                                                              | implemented, on by default                                                      |
| [`commitPreconditions`](#commitpreconditions)                               | `RuntimeOptions.experimental` only (mapped `null` — programmatic rollback override — in the canonical env registry)                             | on                                                                                   | Bernhard Seefeld (#4090)                              | fold into base scheduler semantics, then delete flag                                                                                                                                                                              | implemented, on by default                                                      |
| [`plainResultReceipts`](#plainresultreceipts)                               | `EXPERIMENTAL_PLAIN_RESULT_RECEIPTS` env, or `RuntimeOptions.experimental`                                                                      | on                                                                                   | Mike Salisbury (verb contract WS-C)                   | fold into receipt semantics and delete flag after a bake period                                                                                                                                                                   | implemented, on by default                                                      |
| [`computedCellIds`](#computedcellids)                                       | `EXPERIMENTAL_COMPUTED_CELL_IDS` env, or `RuntimeOptions.experimental`                                                                          | on                                                                                   | Robin McCollum (#4659)                                | graduate to unconditional behavior, then delete flag                                                                                                                                                                              | implemented, on by default                                                      |
| [`lazyMaterialization`](#lazymaterialization)                               | `EXPERIMENTAL_LAZY_MATERIALIZATION` env, or `RuntimeOptions.experimental`                                                                       | on                                                                                   | Bernhard Seefeld                                      | fold into base read semantics, then delete flag                                                             | implemented, on by default                                         |
| [`readerSchemaPrecedence`](#readerschemaprecedence)                         | `EXPERIMENTAL_READER_SCHEMA_PRECEDENCE` env, or `RuntimeOptions.experimental`                                                                   | on                                                                                   | Robin McCollum (#6338)                                | graduate to unconditional behavior, then delete flag                                                                                                                                                                              | implemented, on by default                                                      |
| [`viewScopedReplication` / `webViewScopedReplication`](#viewscopedreplication--webviewscopedreplication) | `EXPERIMENTAL_VIEW_SCOPED_REPLICATION` / `EXPERIMENTAL_WEB_VIEW_SCOPED_REPLICATION`, or `RuntimeOptions.experimental`; the shell adopts both from its deployment, and an explicit build define overrides it | on for a web client under server execution, no effect without it; web inherits global | Bernhard Seefeld (2026-09-09) | validate view selection and guarded previews, then graduate per client class | experimental, on by default under server execution |
| [`viewScopedReplicationV1`](#viewscopedreplicationv1) | Memory hello capability | available when server execution is on | Bernhard Seefeld (2026-09-09) | retain as protocol negotiation until older clients and servers retire | optional capability |
| [`serverExecution`](#serverexecution) | `EXPERIMENTAL_SERVER_EXECUTION` env, or `RuntimeOptions.experimental`; the shell adopts it from its deployment, and an explicit build define overrides it | **on** (`SERVER_EXECUTION_DEFAULT_ENABLED = true`; explicit `false` selects the other arm) | Bernhard Seefeld (#5339, server-execution v2 plan Phase 1 stage A; Phase 7 flip-ready #5849) | soak on main at the ON default, then delete the flag and OFF path | Serving stack and OW28 scoped compilation have direct coverage; the ON soak runs on main; the section's dated entries carry each flip; stable `default`/`opposite` CI roles keep both postures guarded and make a default flip data-only |
| [`localSessionDocuments`](#localsessiondocuments) | `EXPERIMENTAL_LOCAL_SESSION_DOCUMENTS` env / shell build define, or `RuntimeOptions.experimental`; clients adopt the deployment value | off | Bernhard Seefeld (#8919) | validate local session semantics and performance, then graduate for client execution | implemented, opt-in; requires validation-only commit support |
| [`sharedMemoryConnection`](#sharedmemoryconnection) | `EXPERIMENTAL_SHARED_MEMORY_CONNECTION` env, or `RuntimeOptions.experimental`; the shell adopts it from its deployment, and an explicit build define of the same name overrides it | off | Bernhard Seefeld (2026-09-29) | turn on once a deployment's routing serves a connection carrying several spaces, then delete the flag and the connection-per-space path | implemented, off by default |
| [`localFold`](#localfold) | `EXPERIMENTAL_LOCAL_FOLD` env / shell build define, or `RuntimeOptions.experimental` | off | Robin McCollum (2026-10-14) | decide between the fold and reverting a refused derived write, then delete the flag and the losing arm | implemented, off by default |
| [`pieceCreatorRecord`](#piececreatorrecord) | `EXPERIMENTAL_PIECE_CREATOR_RECORD` env, or `RuntimeOptions.experimental`; the shell adopts it from its deployment | on | Bernhard Seefeld (2026-11-01) | graduate once the ruling that binds an update-added owner field to the piece's creator merges, then delete the flag | implemented, on by default |
| [`cfcCommittedSubjectCandidates`](#cfccommittedsubjectcandidates) | `EXPERIMENTAL_CFC_COMMITTED_SUBJECT_CANDIDATES` env, or `RuntimeOptions.experimental`; the shell adopts it from its deployment | on | alex-claude (2026-11-26) | graduate once [specs pull request 110](https://github.com/commonfabric/specs/pull/110) merges and the kernel is re-derived at the reconciled pin, then delete the flag | implemented, on by default |
| [`cfcPatternReclassification`](#cfcpatternreclassification) | `EXPERIMENTAL_CFC_PATTERN_RECLASSIFICATION` env, or `RuntimeOptions.experimental`; the shell adopts it from its deployment; has effect only beside `pieceCreatorRecord` | on | alex-claude (2026-11-25) | graduate once specs pull requests 87, 112 and 111 merge, then delete the flag; releases nothing against a store that does not enforce access lists | implemented, on by default |
| [`cfcLabelTableEnvelopes`](#cfclabeltableenvelopes) | `EXPERIMENTAL_CFC_LABEL_TABLE_ENVELOPES` env, or `RuntimeOptions.experimental`; the shell adopts it from its deployment; has effect only beside `cfcContentAddressedLabels` | off | Bernhard Seefeld (2026-12-08) | turn on once every deployed reader reads version 3, then delete the flag | implemented, off by default |
| [`instanceNames`](#instancenames) | `RuntimeOptions.experimental` only (mapped `null` in the canonical env registry); the shell adopts it from its deployment | off | Dan Bornstein (2026-10-23) | make it reachable on servers, turn deployments' posture on, turn it on, then delete the flag and the positional compile of `const`-bound instances | implemented, off by default, with a runtime whose naming mode differs from its space's refused that space; must not turn on before deployments' posture names instances |
| [`connectionAuth`](#connectionauth) | Memory hello capability | advertised by a host that verifies `connection.auth`; toolshed does under `sharedMemoryConnection` | Bernhard Seefeld (2026-09-29) | retain as protocol negotiation until signed `session.open` retires | optional capability |
| [`sessionOpenProofs`](#sessionopenproofs) | Memory hello capability; toolshed withholds it under `MEMORY_ACL_DELEGATIONS=false` or `0` | on | Robin McCollum (2026-10-26) | retain as protocol negotiation while deployments may contain servers that admit no chain | implemented end to end and on by default; a profile space owns itself and its owner's runtime presents the chain Home records |
| [`agentBuiltin`](#agentbuiltin) | `EXPERIMENTAL_AGENT_BUILTIN` env, or `RuntimeOptions.experimental` | on | Bernhard Seefeld (agent requests stage 3) | delete the flag after the default-on posture soaks | implemented, on by default |
| [`cfcEnforcementMode`](#cfcenforcementmode)                                 | `RuntimeOptions.cfcEnforcementMode` (`CF_CFC_MODE` in the cf-harness / fuse)                                                                    | `enforce-strict`                                                                     | Bernhard Seefeld (#3263)                              | the ladder stays; the default is at its top rung                                                                                                                                                                                  | implemented, on by default at the strictest rung                                |
| [`cfcFlowLabels`](#cfcflowlabels)                                           | `RuntimeOptions.cfcFlowLabels`                                                                                                                  | `persist`                                                                            | Bernhard Seefeld (#4011)                              | move toward `persist`                                                                                                                                                                                                             | implemented, on by default at `persist`                                         |
| [`cfcWriteFloor`](#cfcwritefloor)                                           | `RuntimeOptions.cfcWriteFloor`                                                                                                                  | `enforce`                                                                            | Bernhard Seefeld (#4479)                              | move toward `enforce`                                                                                                                                                                                                             | implemented, on by default at `enforce`                                         |
| [`cfcTriggerReadGating`](#cfctriggerreadgating)                             | `RuntimeOptions.cfcTriggerReadGating`                                                                                                           | `true`                                                                               | Bernhard Seefeld (#4488)                              | move toward `true`                                                                                                                                                                                                                | implemented, on by default                                                      |
| [`cfcDecomposedEnvelopes`](#cfcdecomposedenvelopes)                         | `RuntimeOptions.cfcDecomposedEnvelopes`                                                                                                         | `false`                                                                              | Robin McCollum (CT-2062)                              | move toward `true` once every deployed reader resolves the references a stored root carries                                                                                                                                      | implemented, off by default                                                     |
| [`cfcContentAddressedLabels`](#cfccontentaddressedlabels)                   | `RuntimeOptions.cfcContentAddressedLabels`                                                                                                      | `true`                                                                               | Bernhard Seefeld                                      | retire the dial once the default has soaked, so the persist path no longer writes version 1                                                                                                                           | implemented, on by default                                                      |
| [`cfcPolicyEvaluation`](#cfcpolicyevaluation)                               | `RuntimeOptions.cfcPolicyEvaluation`                                                                                                            | `enforce`                                                                            | Bernhard Seefeld (#4566)                              | move toward `enforce`                                                                                                                                                                                                             | implemented, on by default at `enforce`                                         |
| [`cfcDeclaredMonotonicity`](#cfcdeclaredmonotonicity)                       | `RuntimeOptions.cfcDeclaredMonotonicity`                                                                                                        | `observe`                                                                            | Bernhard Seefeld (#4647)                              | `observe` first, then `enforce` (must soak before the §8.12.7 route 2b event ships)                                                                                                                                               | implemented, on by default at `observe`                                         |
| [`cfcPrefixProvenanceStats`](#cfcprefixprovenancestats)                     | `RuntimeOptions.cfcPrefixProvenanceStats` (per-deployment; not env-wired)                                                                       | `false`                                                                              | Bernhard Seefeld (#4623)                              | stays a measurement opt-in; fold in or remove after Stage 0                                                                                                                                                                       | implemented, off by default, measurement only                                   |
| [`cfcLabelMetadataProtection`](#cfclabelmetadataprotection)                 | `RuntimeOptions.cfcLabelMetadataProtection`                                                                                                     | `enforce`                                                                            | Bernhard Seefeld (#4638)                              | `observe` (divergence counting) first, then `enforce`                                                                                                                                                                             | implemented, on by default at `enforce`                                         |
| [`conflictAdmissionMode`](#conflictadmissionmode)                           | `CF_CONFLICT_ADMISSION` env, or `setConflictAdmissionMode()`                                                                                    | `off`                                                                                | William Kelly (#4237); `hold` removed CT-1925 (#5110) | keep `preempt` as a tuning dial or remove after re-measurement                                                                                                                                                                    | implemented, off by default, measured net-negative                              |
| [`syncSchemaTableV2`](#syncschematablev2)                                   | `setSyncSchemaTableConfig()` (negotiated per connection)                                                                                        | on                                                                                   | Ben Follington (#4292)                                | retire the negotiation once every peer speaks v2                                                                                                                                                                                  | implemented, on by default                                                      |
| [`messageCompressionV1`](#messagecompressionv1)                             | `setMessageCompressionConfig()` (negotiated per connection)                                                                                     | on                                                                                   | PR #6474                                             | retire the rollback switch after the binary WebSocket envelope has field-soaked                                                                                                                                                   | implemented, on by default                                                      |
| [`MEMORY_RETIRE_BARE_DID_LABELS`](#memory_retire_bare_did_labels) | `MEMORY_RETIRE_BARE_DID_LABELS` env on toolshed (the memory `Server`'s `retireBareDidLabels` option) | on | alex-claude (top/3324) | once deployed stores hold the `store_migration` row, delete the flag and the respelling | implemented, on by default |
| [`MEMORY_WATCH_WALK_YIELD`](#memory_watch_walk_yield) | `MEMORY_WATCH_WALK_YIELD` env on toolshed (the memory `Server`'s `watchWalkYield` option) | off | Bernhard Seefeld (2026-11-29) | measure a large board's load with the response going in parts, give the routed host split tracking by session so that a routed session's response can go that way too, turn it on, then delete the flag and the walks and sends in one piece | implemented, off by default |
| [`syncCidReferencesV1`](#synccidreferencesv1) | server: `MEMORY_SYNC_CID_REFERENCES` env on toolshed (the memory `Server`'s `syncCidReferences` option); client: `EXPERIMENTAL_SYNC_CID_REFERENCES` env, or `RuntimeOptions.experimental` (negotiated per connection) | server on, client off | Dan Bornstein (#9719) | measure the bandwidth saved against the extra round trip, then graduate or remove | implemented; servers on, clients off by default |
| [`ownWriteEcho`](#ownwriteecho)                                             | `setOwnWriteEchoConfig()` (server-side only, not negotiated)                                                                                    | on                                                                                   | Robin McCollum (CT-1965)                              | remove the switch once the echo has field-soaked                                                                                                                                                                                  | implemented, on by default                                                      |
| [`experimentalConcurrentWatchRefresh`](#experimentalconcurrentwatchrefresh) | `IRemoteStorageProviderSettings`; in the shell, the `commonfabric.concurrentWatchRefresh()` console command (localStorage, per browser profile) | off                                                                                  | Ben Follington (#4937; shell toggle #4974)            | graduate to always-on after live measurement, or remove if superseded                                                                                                                                                             | off by default; acquisition/removal ordering tested; real-latency measurement pending |
| [`cfcRenderCeiling`](#cfcrenderceiling)                                     | `commonfabric.cfcRenderCeiling()` in the browser (localStorage)                                                                                 | on                                                                                   | Bernhard Seefeld (#4550)                              | graduate to an unconditional ceiling                                                                                                                                                                                           | implemented, on by default; per-profile opt-out                                 |
| [`SERVER_EXECUTION_STORE_READ_THROUGH`](#server_execution_store_read_through) | `SERVER_EXECUTION_STORE_READ_THROUGH` env on toolshed, or `SpaceServerPolicy.storeReadThrough` | on in toolshed; off in the test harness's serving memory server | Bernhard Seefeld (store read-through) | soak with the default on, then delete the knob and the home-space session read path | implemented, on by default in toolshed |
| [`SERVER_EXECUTION_WORKER`](#server_execution_worker) | `SERVER_EXECUTION_WORKER` env on toolshed | on in toolshed over a file store; off in the test harness's serving memory server | Bernhard Seefeld (the serving loop off the request thread) | soak with the default on, then delete the knob and the in-process arm | implemented, on by default in toolshed |
| [`SERVER_EXECUTION_OWNER_ROUTING`](#server_execution_owner_routing) | `SERVER_EXECUTION_OWNER_ROUTING` env on toolshed | on in toolshed | Bernhard Seefeld (serve each space from the process that owns it) | delete the knob and the in-process crossings once every process keeps the lease in memory | implemented for every crossing, on by default in toolshed |
| [`SERVER_EXECUTION_OVERLAP_COMMIT`](#server_execution_overlap_commit) | `SERVER_EXECUTION_OVERLAP_COMMIT` env on toolshed, or `SpaceServerPolicy.overlapWaveCommit` | off | Bernhard Seefeld (the wave commit overlapped with the next cycle) | measure under the worker, flip on where it pays, then delete the knob and the inline arm | implemented, off by default |
| [`SERVER_EXECUTION_CURRENCY_INDEX`](#server_execution_currency_index) | `SERVER_EXECUTION_CURRENCY_INDEX` env on toolshed (`skip`, `start-upstream`, `record`, `off`), or `SpaceServerPolicy.currencyIndex` | `skip` on toolshed; none for a policy that sets no mode | Bernhard Seefeld (the currency index of a space's store) | make `start-upstream` the only behavior once deployed spaces have run under it with `currency.falseClean` at zero | implemented, `skip` by default on toolshed |
| [`SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS`](#server_execution_flush_deadline_max_ms) | `SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS` env on toolshed, or `SpaceServerPolicy.flushDeadlineMaxMs` | off (a fixed deadline) | Bernhard Seefeld (the flush deadline that grows after a cut settle) | measure the vote burst and the seed with a cap, pick a default cap where it pays, then delete the knob | implemented, off by default |
| [`fuseNfsCacheTuning`](#fusenfscachetuning)                                 | `cf fuse mount --attrcache-timeout <whole seconds; 0 = untuned>` or `--noattrcache`                                                             | cf adds `attrcache-timeout=1` (one second) to FUSE-T mounts                          | Ian Hickson                                           | keep the default; shrink the exec.ts listing-recheck delay once the default has field-soaked                                                                                                                                      | implemented, on by default for FUSE-T, soak-validated                           |

Removed or never-shipped flags that documentation elsewhere still references are
recorded in [Appendix A](#appendix-a-removed-and-never-shipped-flags). Toggles
that look like flags but are operational, debugging, or test controls rather
than experimental-feature gates are listed in
[Appendix B](#appendix-b-related-toggles-that-are-not-experimental-flags).

---

## Category 1: Runtime experimental options

These flags make up the `ExperimentalOptions` interface in
[`runtime/runner/src/runtime.ts`](../../runtime/runner/src/runtime.ts). They
are passed as `new Runtime({ experimental: { ... } })`. Each flag defaults to
`undefined`, which means "take the built-in default". `commitPreconditions`,
`contentAddressedSchemas`, `plainResultReceipts`, `computedCellIds`,
`lazyMaterialization`, `readerSchemaPrecedence`, `agentBuiltin`, and
`cfcCommittedSubjectCandidates` default on;
`serverExecution` resolves an unset flag to the ONE first-party default
`SERVER_EXECUTION_DEFAULT_ENABLED` in the deployed-topology presets (the
summary table above states its current value and its section carries the
dated history), with an explicit value selecting either arm regardless (the
single-process presets read no default and stay OFF — the section says how);
the other flags in
this category default off unless their section says otherwise.

The mapping from environment variable to flag is defined once, canonically, as
`EXPERIMENTAL_ENV_VARS` in
[`runtime/runner/src/experimental-posture.ts`](../../runtime/runner/src/experimental-posture.ts),
and read by `experimentalOptionsFromEnv(envReader)`. The toolshed and the CLI
both go through that one mapping, so their wirings cannot drift; the shell
reads the same variables from its build-time defines through the same canonical
parser, for the flags it defines;
`runtime/shell/felt.config.ts` and `runtime/shell/src/lib/env.ts` are the
authority on which those are, and `SHELL_FLAG_SOURCES` in
`runtime/runner/src/deployment-meta.ts` on which of them the shell adopts
from its deployment instead (see
[Browser-side](#browser-side-build-time-defines)). A CI lane builds the binaries it caches with
every define's variable unset unless `cachedBinaries()` in
[`tasks/ci-capabilities.ts`](../../tasks/ci-capabilities.ts) sets it, so a lane
that needs a flag in its baked shell names it there.
`EXPERIMENTAL_ENV_VARS` itself is the authority on
which flags are env-reachable — a flag that deliberately is not,
`commitPreconditions` today, is mapped to `null` there, which records the
decision rather than leaving an omission. The mapping accepts exactly `"true"`
and `"false"`; any other value is ignored with a warning rather than coerced.
See [How flags propagate](#how-flags-propagate).

A client that is not built alongside the server it talks to — the `cf` binary
among them — starts from the posture that deployment publishes rather than
from its own environment, with an explicit `EXPERIMENTAL_*` still winning per
flag. Which flags it takes that way is the second registry in the same file,
`EXPERIMENTAL_FLAG_AUTHORITY`; see
[Clients that are not built alongside their
server](#clients-that-are-not-built-alongside-their-server). The shell is
built alongside its toolshed but served by every deployment, so it takes a
third registry's word, `SHELL_FLAG_SOURCES` in `deployment-meta.ts`, on which
flags it adopts from the deployment it runs against.

### `modernCellRep`

- **Toggle via.** `EXPERIMENTAL_MODERN_CELL_REP` environment variable (through
  the canonical mapping described in the category note above), or directly
  through `RuntimeOptions.experimental.modernCellRep`. The ambient control point
  is `setModernCellRepConfig` in
  [`base/data-model/src/cell-rep.ts`](../../base/data-model/src/cell-rep.ts).
- **Added by.** Dan Bornstein, in "Define a new 'modern cell representation'
  experiment flag" (#3818, 2026-06-02).
- **Purpose.** Switches the data model over to the new "cell representation"
  classes and their serialized form. In the modern form a link serializes as a
  `FabricHash`; in the legacy form it serializes as the older
  `{ "/": "<tag>:<hash>" }` object. The flag lets both encodings coexist while
  the format transition happens.
- **Current default and planned end state.** Off by default. The plan is to
  graduate it to always-on once every client and server produce and accept the
  modern encoding, and then delete the flag along with the legacy object-form
  code paths.
- **Status on 2026-07-08.** Implemented and gated on both sides: the data-model
  dispatch reads the ambient flag, and the memory wire protocol carries a
  `modernCellRep` capability that peers must agree on
  (`compatibleMemoryProtocolFlags` requires the two sides to match). Off by
  default. The dedicated plumbing test
  (`runtime/runner/test/experimental-options.test.ts`) passes.
- **Path to removal.** Turn the default on and let it soak; confirm every peer
  in the fleet negotiates `modernCellRep` true; then delete the flag, the legacy
  `{ "/" }` serialization branches in `cell-rep.ts`, and the protocol-capability
  negotiation for it.

### `contentAddressedSchemas`

- **Toggle via.** `EXPERIMENTAL_CONTENT_ADDRESSED_SCHEMAS` environment variable
  (through the canonical mapping described in the category note above), the
  shell build define of the same name (baked at build time through
  `runtime/shell/felt.config.ts` and read by `runtime/shell/src/lib/env.ts`),
  or directly through `RuntimeOptions.experimental.contentAddressedSchemas`.
  The ambient control point is `setContentAddressedSchemasConfig` in
  [`runtime/runner/src/schema-doc-config.ts`](../../runtime/runner/src/schema-doc-config.ts).
- **Added by.** Robin McCollum (PR #5833).
- **Purpose.** Phases 1 and 2 of
  [content-addressed schemas](../specs/content-addressed-schemas.md), which
  deploy together: link writers replace inline schemas with
  `{ "$ref": "cid:<hash>" }` references to content-addressed schema
  documents, whose closure is installed into the destination space in the
  same transaction as the reference, and a result document's `schema`
  metadata (the result schema a piece's setup writes, a receipt's shape)
  takes the same reference form through the same staging; `$alias`
  bindings stamp the same
  references at pattern serialization, resolving through the realm
  registry (an alias is a binding only by context — the storage layer
  treats `$alias`-shaped records as plain data); and watch/sync selectors
  normalize for the wire — the reference form only when the client
  confirmed the whole closure persisted in the target space
  (server-confirmed replica presence implies server presence), and the
  fully inline form otherwise, recomposed through the realm registry when
  the schema itself carries references (a live pattern's binding schema
  reaches selectors before any document holds it). Gates emission only —
  readers and the server accept both forms unconditionally, so old data
  keeps reading throughout the rollout, and the server answers an
  unresolvable selector reference with a loud QueryError, which a
  compliant client never provokes; a schema decomposition refuses stays
  inline exactly as with the flag off. A reference in `schema` metadata
  is delivered like a link's: the server ships its closure with the
  document, and a client validates the member on arrival, so a server
  deploys this behavior before the clients that write the reference. The
  rollout is one-way: the flag
  turns on only once every deployed client is a reader, and references
  written under it persist, so turning it back off stops emission without
  un-writing anything.
- **Interaction with `syncSchemaTableV2`.** Both mechanisms dedupe the same
  link-schema positions, and they compose: the table encoder skips
  reference-only positions (`{ "$ref": "cid:…" }` is already smaller than
  a table ref), so over reference-bearing frames the table approaches a
  no-op, while stored links minted before this flag still carry inline
  schemas that only the table compresses in flight. A Runtime therefore
  leaves the table's negotiation untouched; the table retires through the
  spec's Phase 3 — by ceasing to match once reference-bearing links
  dominate — not by a construction-time switch.
- **Current default and planned end state.** On by default, everywhere.
  An explicit `false` (env for servers and CLI, build define for the
  shell) is the rollback override: it stops emission without un-writing
  anything, and old inline links keep reading forever, aging out through
  pattern re-instantiation. Phases 1 and 2 both ship behind this flag;
  what remains is the spec's Phase 3 (retiring transport schema
  compression for link positions), then deleting the flag.
- **Status on 2026-08-19.** Phases 1 and 2 implemented (#5878, #6011), on
  by default. The flag-off behaviors stay pinned by runner tests that pass
  `false` explicitly, which is also the rollback override.
- **Status on 2026-09-11.** A result document's `schema` metadata takes the
  reference form under the flag (#7299), delivered and validated like a
  link position; the flag-off path keeps it inline.

### `plainResultReceipts`

- **Toggle via.** `EXPERIMENTAL_PLAIN_RESULT_RECEIPTS` env var, or
  `RuntimeOptions.experimental.plainResultReceipts`. The env mapping accepts
  exactly `"true"` and `"false"` (the category's canonical parsing: any other
  value — `1`, `yes`, `TRUE` — is ignored with a warning, leaving the built-in
  default in place), so the opt-out while the flag exists is an explicit
  `EXPERIMENTAL_PLAIN_RESULT_RECEIPTS=false`.
- **Added by.** Mike Salisbury, verb-contract WS-C
  (`docs/history/plans/pattern-verb-contract-implementation.md`).
- **Purpose.** A handler's return value containing reactives/cells projects into
  its per-event receipt cell via the result-pattern path, but a **plain JSON
  return is discarded** — the receipt-only branch writes `{}`. Under this flag
  the receipt carries the (already-normalized) return instead, so a caller — or
  a same-id retry that collides on the create-only receipt — can read the verb's
  result back by receipt address. `{}` remains the shape for value-less
  handlers. The value goes through the receipt cell's standard write flow (`set`
  → `diffAndUpdate`), the same conversion any cell write gets: plain JSON
  persists as-is and a live `Cell` handle converts to a link — so a one-line
  setter verb (`action(() => cell.set(...))`, whose expression body implicitly
  returns the cell `set()` hands back for chaining) records a link to the
  mutated cell in its receipt. Receipts reflect what was returned. Requires
  `commitPreconditions` (the receipt write itself) to be active, which it is by
  default.
- **Current default and planned end state.** On by default. The gate the plan's
  governing decision 2 set — the integration suite proving readback end to end —
  was satisfied by the three-topic fixture (#5244): caller-supplied event id, a
  dropped-response retry and a same-id replay with a different payload, both
  reading the ORIGINAL declared result back off the receipt, cross-process
  against an isolated toolshed. An explicit `false` (env or programmatic)
  remains a rollback override while the flag exists. After a bake period the
  behavior folds into base receipt semantics and the flag is deleted.
- **Status on 2026-08-03.** Implemented, on by default (default flipped after
  #5244's proof; the receipt write's standard-flow conversion landed separately
  in #5262). Both flag states are pinned in
  `runtime/runner/test/scheduler-event-receipts.test.ts` and
  `runtime/runner/test/declared-result-e2e.test.ts`; the flag-off cases pass
  `plainResultReceipts: false` explicitly.
- **Path to removal.** Let the default-on behavior soak; then delete the flag
  and make the projection unconditional in `handleJavaScriptHandlerResult`'s
  receipt-only branch, remove the env mapping and the explicit-off tests, and
  update the receipt content note in `docs/specs/scheduler-v2/README.md` §7.6.

### `commitPreconditions`

- **Toggle via.** `RuntimeOptions.experimental.commitPreconditions` only. It has
  no environment variable today: it is mapped to `null` in the canonical
  `EXPERIMENTAL_ENV_VARS` registry, which puts "not env-reachable" on the record
  as a deliberate choice rather than leaving it absent from one wiring. The
  built-in behavior is enabled; an explicit `false` is a programmatic rollback
  override while the flag remains. The ambient control point is
  `setCommitPreconditionsConfig` in
  [`runtime/memory/v2.ts`](../../runtime/memory/v2.ts).
- **Added by.** Bernhard Seefeld, in "speculation lineage for event-launched
  work (scheduler-v2 E1)" (#4090, 2026-06-12).
- **Purpose.** Attaches origin-committed preconditions to scheduler-v2 lineage
  commits, so that event-launched follow-up work commits only against the state
  it was speculated from; create-only preconditions to durable event result
  receipts so competing runners cannot overwrite an existing terminal receipt;
  and, since #4649, create-only consumption receipts for **single-use CFC
  grants** (`docs/specs/cfc-persisted-declassification.md` §2.2).
- **Current default and planned end state.** On by default as part of
  scheduler-v2 speculation lineage and receipt enforcement. An explicit
  programmatic `false` remains a rollback override; under that override,
  single-use grants fail closed rather than silently becoming multi-use, and no
  handling publishes a receipt address on its transaction
  (`tx.handlingReceiptLink` stays absent) — nothing creates or create-only marks
  that cell while the flag is off, so an address would name a witness that does
  not exist. The planned end state is to remove the rollback flag and make the
  behavior unconditional.
- **Status on 2026-07-10.** Implemented for lineage commits and event-result
  receipts, single-use grant consumption, and the memory protocol; on by
  default, with explicit programmatic opt-out retained temporarily.
- **Path to removal.** This exists to serve scheduler-v2 speculation lineage,
  durable event receipts, and single-use CFC grant consumption. It can be
  deleted only when lineage and create-only receipt enforcement are
  unconditional base semantics. At that point remove the flag, the lineage and
  receipt precondition attachment, the storage transaction wiring, and the
  server-side precondition check in the memory engine. The single-use grant path
  then drops its availability check (`cfcGrantReceiptsAvailable` in
  `runtime/runner/src/cfc/grants.ts`), not the receipts themselves.

### `computedCellIds`

- **Toggle via.** `EXPERIMENTAL_COMPUTED_CELL_IDS` environment variable (through
  the canonical env registry) or `RuntimeOptions.experimental.computedCellIds`.
- **Added by.** Robin McCollum, in #4659 (spec:
  [`docs/specs/computed-cell-identity.md`](../specs/computed-cell-identity.md)).
- **Purpose.** Mints kind-schemed entity ids (`computed:fid1:<hash>`, the
  `computed:` URI scheme replacing `of:`) for derived internal cells. The
  builder classifies written internals as computed by default, then applies
  conservative writer- and input-side disqualifiers. These include streams;
  handler, effect, opaque, and non-replayable writers; and roots
  handed writable to handlers, sub-patterns, sub-pattern operations, or
  non-replayable builtins. The linked spec is the exhaustive classifier
  reference. The flag gates minting only; readers accept both id forms
  unconditionally, so it can flip either way without a migration — but see the
  version-skew note below.
- **Current default and planned end state.** On by default. An explicit `false`
  remains a rollback override for version skew while the flag soaks; clients
  predating the `computed:` scheme throw on such ids arriving via sync (old
  servers are safe — an unknown scheme parses as no kind and stays strict). Once
  the rollout is stable, make minting unconditional and delete the flag. The
  computed-cell write-conflict policy (ack-and-drop for stale all-computed
  commits) remains a separately gated follow-up.
- **Status on 2026-07-23.** Kind-schemed minting landed in #4659 and is on by
  default. Readers accept both schemes unconditionally, and explicit `false`
  retains the legacy `of:` minting behavior as a temporary rollback path.
- **Path to removal.** Confirm all syncing clients carry `computed:`-aware
  readers and the default-on rollout has soaked; then remove the environment
  mapping, runtime option, builder guard, and legacy rollback tests.

### `serverExecution`

- **Toggle via.** `EXPERIMENTAL_SERVER_EXECUTION` environment variable (through
  the canonical mapping described in the category note above), or
  `RuntimeOptions.experimental.serverExecution`. The browser shell takes it
  from the deployment it runs against, as `"deployment"` in
  `SHELL_FLAG_SOURCES`
  ([`runtime/runner/src/deployment-meta.ts`](../../runtime/runner/src/deployment-meta.ts)):
  a toolshed publishes its resolved arm in the page it serves and on
  `/api/meta`, and the shell adopts it unless the shell build define of the
  same name pins it
  ([`runtime/shell/felt.config.ts`](../../runtime/shell/felt.config.ts) /
  [`runtime/shell/src/lib/env.ts`](../../runtime/shell/src/lib/env.ts)). The
  ambient control point is `setServerExecutionConfig` in
  [`runtime/memory/v2.ts`](../../runtime/memory/v2.ts): the runner owns the
  feature, but the per-class commit admission rows are enforced by the memory
  server under the flag, so the value lives beside the memory protocol flags.
  It is not a handshake capability — admission enforcement is server-local and
  nothing about it is negotiated per connection. A memory server does report,
  in every `hello.ok`, whether server execution is attached to it
  (`serverExecution`), as a fact a client reads before opening any session
  rather than a capability the two agree on. A server that predates the flag
  sends no `serverExecution` at all, and a client receiving none does not know
  whether server execution is on. A Mode A router also omits it: the owning
  toolsheds can differ or change posture when their links are replaced, so
  routed clients treat execution posture as unknown.
- **Added by.** Bernhard Seefeld, in server-execution v2 Phase 1 stage A
  (#5339;
  [`docs/plans/server-execution-v2.md`](../plans/server-execution-v2.md);
  spec:
  [`docs/specs/server-side-execution/`](../specs/server-side-execution/README.md)).
- **Purpose.** The single flag of server-execution v2 — servers do all the
  compute that is stored; clients commit nothing but intent. Exactly two
  states, no shippable intermediates (spec README §3.4); deliberately named
  unlike v1's `SERVER_PRIMARY_EXECUTION` so the archived v1 documents never
  alias it. Both states, defined:
  - **OFF (explicit `false` selects it regardless of the constant): client
    execution.** Each client runtime runs derivations and handlers. Documents
    of all scopes synchronize by default. The opt-in
    [`localSessionDocuments`](#localsessiondocuments) flag keeps session
    documents local while preserving mixed-transaction rollback. Every
    client commit is `authored`-class. Commit class metadata is written, but
    server-execution admission is disabled. `stream-data` runs on the client.
  - **ON (explicit `true` selects it regardless of the constant): the v2
    posture.** With stages A–F landed
    this means: the per-class admission rows of protocol.md §2 are enforced
    — the `derived` row is the stage-B lease equality check PLUS stage F's
    derived-envelope defense-in-depth (the producing session must BE the
    holder's own service session), reads may name an explicit
    `entity_scope_key` (lease-holder-only; refused for anyone else), the
    delegated authored row validates its acting-identity + capabilityRef
    carriage, and the `authored`/`system` rows equal today's checks — the
    deferred `stream-data` built-in is disabled with a runtime error naming
    builtins.md §5 — AND the serving loop actually SERVES: toolshed
    constructs an ExecutorHost over its memory server, spaces activate on
    session open / authored admission, one SpaceServer per active space
    holds the lease, runs demanded derivations through the
    seal-into-wave machinery, commits ONE derived transaction per wave
    carrying the watermark (protocol.md §4; `waitForSettled` rides it),
    hosts the pattern-update watcher server-side (serving-loop.md §3e),
    runs the pattern-lifecycle verbs a `cf` client sends it — `cf piece
    new` compiles and materializes on the space's serving runtime rather
    than in the client
    ([`server-pattern-lifecycle.md`](../features/server-pattern-lifecycle.md)),
    serves a bounded client's `db.query` under the read ceiling that client
    declared in its signed `session.open` descriptor (a flag-ON client
    runtime hands its `cfcReadMaxConfidentiality` to its sessions, and
    the serving loop stamps it onto every run served as one of them —
    `docs/specs/sqlite-builtin/06-cfc.md`, "Runtime read ceiling"),
    and exposes the §7 `servingLoop` counters on `/api/health/stats`.
    Narrowing writes chain the eager via-user hop (scopes.md §2's MUST).
    Since Phase 2 (speculation.md), a flag-ON CLIENT no longer commits
    derivations at all: derivation runs divert into the process-local
    speculation overlay (the echo), and the store's only derivation
    results are the SpaceServer's derived-class commits — the
    two-deriver interim is over. Since Phase 3 (events-down;
    events.md), client HANDLER runs divert to the overlay too and the
    fire's ONE authored act is the EVENT APPEND to the stream's sidecar
    doc (fired-order offline queue, LT9): the server drains undelivered
    events, runs handlers authoritatively as the event's stamped actor,
    marks consequences + advances the per-stream `eventWatermark` in the
    same derived commit, and the client's echo retires on the
    consequence signal (the client handler-write commit path — the old
    F10 interim — is DELETED). Later stages add their surfaces under
    this same flag; both halves of any coupled behavior move together
    on it.
- **Current default and planned end state.** The summary table's cell
  states the current value of the ONE first-party default,
  `SERVER_EXECUTION_DEFAULT_ENABLED` in
  [`runtime/memory/v2/server-execution-default.ts`](../../runtime/memory/v2/server-execution-default.ts)
  (a test pins the cell to the constant); the dated status entries below
  carry its history (landed flip-ready dark at `false` 2026-08-16; flipped
  ON 2026-08-28; rolled back 2026-09-03; flipped ON again 2026-11-11; each
  flip has its own entry). OW28's served
  `compileAndRun` lifecycle has direct acceptance coverage. The Phase-7
  ordered gates still apply; a flip record does not establish their
  current verdicts. The default
  is read by every deployed-topology entry point — the `productionServer` / `remoteClient` construction presets
  (toolshed's operator runtime, the CLI, every pieces controller and
  integration harness against a toolshed),
  toolshed's serving-host gate, its indexed-collection host, and its memory
  ACL principal lists (under the flag, the DELEGATING class since OW31's
  build — the process identity is no longer an implicit-OWNER service
  principal there; OFF the flag the process identity is an OWNER-class
  service principal, for the sessions of the indexed-collection host that
  keeps every space's
  [indexed collections](../features/indexed-collections.md#which-runtime-maintains)
  current on that arm), and the browser
  shell where neither its build define nor its deployment states an arm. An
  UNSET flag resolves to it; an explicit
  `EXPERIMENTAL_SERVER_EXECUTION=false` (or `experimental.serverExecution:
  false`, or the shell define `"false"`) selects the OFF arm and an explicit
  `true` the ON arm, regardless of the constant; whichever arm is not the
  default is the per-deployment lever (the rollback lever whenever the
  default is ON). CI resolves stable `default` and `opposite`
  roles through `tasks/server-execution-ci.ts`: `default` leaves the flag
  unset, while `opposite` explicitly selects the inverse and bakes that same
  value into its toolshed shell. Web view-scoped replication is on by default
  under server execution, so the ON arm is exercised with it while CI sets no
  variable for it. Therefore changing the default is exactly:
  `SERVER_EXECUTION_DEFAULT_ENABLED`, the summary cell above, a dated status
  entry here, and a delta in the plan's live coordination block; workflow
  job topology, probes, skip placement, coverage ownership, test record
  variants, and every other document follow automatically.
  A bare `new Runtime` and the `patternTest` / `localDev` / `unitTest`
  presets do not read the constant: they have no serving host, so they
  resolve the ambient baseline (OFF) by construction, and the unit suites
  run the derive-and-commit model. A single-process harness that hosts a
  serving loop does read it. `cf test` builds its runtimes with
  `patternTest`, but resolves the posture itself as a deployed entry point
  does, and hosts a serving loop beside its memory server when that is ON.
  The integration runner sets the flag OFF for its `pattern-tests` and
  `generated-patterns` targets, which is why the flip does not reach the
  pattern-tests lane and its `apps/topics/multi-user.test.tsx`, the lane-posture
  item the topics measurement report recorded for the flip decision. A test
  that runs ON in one process needs a serving loop beside its memory
  server, or the events its clients append are admitted and never
  delivered;
  `@commonfabric/runner/executor/serving-memory-server.deno` supplies one,
  in-process (`startServingMemoryServer`) or on a localhost websocket for
  `remoteClient` runtimes (`listenServingMemoryServer`), with its serving
  runtimes built by the factory toolshed uses
  ([TESTING.md](TESTING.md#the-on-topology-in-one-process)). The ON
  posture's unit coverage sets the flag explicitly on clients of such a
  server (the `executor-*` suites, the served-lifecycle verbs); the pattern
  `MultiRuntimeHarness` and the CLI's agent-connections test resolve the
  posture as a deployed entry point does and host a serving server when it
  is ON, so they follow the default and the CI role; the rest of the
  integration coverage is whichever CI role resolves ON. In CI (testing.md §2), `default`
  follows the constant and `opposite` is its explicit inverse; both are
  probed through the shared role
  resolver; the opposite suites use the `toolshed-baked-opposite` capability,
  whose shell define is baked from the resolved inverse, and the
  `binaries-opposite` suite compiles that toolshed. The `deployed-topology`
  suite exercises cf-harness's fabric session at the default resolution, and the
  CLI suites probe the server their `cf` adopts its posture from — with ON-arm
  skips and OFF-arm authored coverage following the resolved arm. Skips are only
  through `tasks/server-execution-on-skips.ts`. The test topology declares each
  entry unavailable in the ON suite, and the selection manifest records it with
  its phase and reason. The registry was EMPTY at the flip, its stated
  precondition. End state: after a soak on main at the ON default, the flag
  retires and the OFF code path is removed — a separate post-soak PR (the plan's
  Phase 7 task 2; it also removes the opposite suites and the
  `toolshed-baked-opposite` capability).
- **Status on 2026-11-11 (the re-FLIP).** The constant is `true` again, by
  the owner's rollout decision. This is the data-only change the 2026-09-02
  hygiene provides for: the constant, this entry and the summary cell, and a
  delta in the plan's coordination block, with no workflow, test, role, or
  build-job edit. The CI roles resolve `default` = ON and `opposite` = OFF:
  the default lanes run the ON arm with the ON-arm skip registry, the
  opposite lanes are the explicit-`false` OFF guard on the
  `toolshed-baked-opposite` build with the `server-execution-off` record
  variant, and authored-pattern coverage rides the opposite lanes. An
  explicit `false` selects OFF per deployment and is the rollback lever.
  The ON soak resumes at this change's merge.
- **Status on 2026-10-31 (the verbs on the space's memory session).** Under
  ON, the toolshed's memory server runs the verbs as `pattern.lifecycle`
  requests and advertises `patternLifecycle`, and
  `cf piece new` and `cf piece setsrc` send each verb on the space's memory
  session, which reaches the process serving the space. The session request
  is the only way a verb is sent
  ([`server-pattern-lifecycle.md`](../features/server-pattern-lifecycle.md)).
  OFF is unchanged.
- **Status on 2026-10-27 (the shell follows its deployment).** The first-party
  default is unchanged. The browser shell takes the arm from the toolshed that
  serves it, where its build define leaves the flag unset, so a deployment
  that sets `EXPERIMENTAL_SERVER_EXECUTION` runs its browsers on the same arm
  as its serving loop. Before, a release build carried no define and its
  shell ran the first-party default against any deployment.
- **Status on 2026-09-11 (the served source update).** Under ON,
  `setsrc` runs on the space's serving runtime as well, and `cf piece
  setsrc` requests it: the update's setup transaction commits directly to
  the store, outside the wave, since a source update's module authority
  needs a transaction that commits to storage itself
  ([`server-pattern-lifecycle.md`](../features/server-pattern-lifecycle.md)).
  `cf piece setsrc --check` stays client-side. OFF is unchanged.
- **Status on 2026-09-10 (the lifecycle verbs).** Under ON, `upload` and
  `instantiate` run on the space's serving runtime as steps of a wave cycle
  and `cf piece new` requests them
  ([`server-pattern-lifecycle.md`](../features/server-pattern-lifecycle.md)).
  OFF is unchanged.
- **Status on 2026-09-10.** The first-party default remains OFF and
  the ON soak is paused. OW28's served `compileAndRun` outbox/completion and
  scoped child selection have direct lifecycle coverage. The Phase-7 gate
  dispositions govern a renewed ON rollout. The
  [coverage register](../specs/server-side-execution/verification-coverage.md#current-status)
  carries the current scope and the audit's evidence boundaries.
- **Status on 2026-09-03 (the ROLLBACK).** The rollback PR (#6840)
  returned the constant to `false` — the first data-only flip: this value
  and this registry's current-status prose, with no workflow, test, or role
  edits (the 2026-09-02 hygiene's promise, exercised). Everything the flip
  PR built stays: the serving-side machinery, the deployed-topology gates,
  and the two-arm lanes, whose roles now resolve `default` = OFF and
  `opposite` = ON (an ON-built shell, carrying the EMPTY ON-arm skip
  registry and the `server-execution` record marker; authored-pattern
  coverage rides the default lanes). Explicit `true` selects ON per
  deployment. Re-flipping is the same two-surface change back.
- **Status on 2026-09-02 (toggle hygiene).** The default remained ON and runtime
  behavior is unchanged. CI now expresses the two postures as stable roles
  derived from the one default constant. A rollback-default PR can therefore
  be a constant change plus its status documentation; it does not duplicate or
  mechanically invert the workflow.
- **Status on 2026-08-28 (the FLIP).** The flip PR set the constant `true`
  after every ordered gate was met on main (the ON-skip registry EMPTY
  across all four suites — the ruled-3b-close lift #6528; OW31's ruled
  write/read-authority posture BUILT; the first-ON-CI gate's owed rows
  OW45–OW53 CLOSED; the OW38(ii) performance bar RULED met by the owner
  on the topics measurement). It carried the lane-role swap (default
  lanes = the ON arm, probed; explicit-`false` lanes = the OFF guard on
  the then-named `build-toolshed-off`), the deployed-topology gates (the
  `bg-piece-service` binary and cf-harness's fabric session at the
  default resolution; the CLI lanes probed as `cf`'s gate;
  `PiecesController` hosts riding the default lanes), and the
  env-else-default posture resolution for the Deno-side integration
  clients. The soak on main runs from its merge; the OFF path, the OFF
  guard lanes, and this flag retire in the post-soak removal PR.
- **Status on 2026-08-16 (Phase 7 flip-READY, landed DARK).** Phases 1–6
  landed; Phase 7 landed the flip's mechanism — the one constant and its
  readers, OW27 per-stream send pacing in the event-append queue
  (pace-never-drop, per-stream independence — README §3.8), the LT9
  simplification (process-lifetime queue), served-wish read authority
  (AT THE TIME: the process identity as a memory service principal —
  implicit OWNER for its ordinary session traffic; that posture was
  RULED away and RETIRED by OW31's build 2026-08-21 — the process
  identity is now a DELEGATING principal whose serving sessions read as
  the space's owner via the `actingAs` binding, and the operator's
  service-DID list is used verbatim on both arms:
  verification-coverage.md OW31), the demand-root chain in
  the run supply (nested pieces, result-as-pattern children, and the list
  builtins' element pieces) — with the constant `false`. Known ON-arm gaps,
  carried on the plan's Phase 7 section and the register: the two-browser
  journeys stall on an UNATTRIBUTED client-side scheduler-non-settling
  loop (OW32, first gate); the serving replica's scope-name collapse at
  scoped cardinality ≥ 2 (OW17, a bounded architectural leg with a known
  fix shape); fresh `compile-and-run` inert until its serving port (OW28);
  the ON-posture Deno-client family surfaced by the uniform ON lanes
  (OW33); the topics-navigation / two-browser / lunch gates and three
  package-suite items are ON-skip-listed with loud reasons.
- **Status on 2026-08-05.** Phase 1 stages A–F landed (E re-keyed the
  vocabulary per instance; F landed the serving loop itself): the
  ExecutorHost + SpaceServer host one committing runtime per active space
  — lease renewed on stage B's cadence, waves through stage D's machinery,
  the watermark doc + `derivedThrough` + `waitForSettled`, M1 per-run
  identity seams, M4 instance-keyed push, the read-row and
  derived-envelope and delegated admission checks, the eager via-user
  hop, the server-side pattern-update posture, and the §7 counters. All
  still dark: OFF by default and byte-identical to today; the ON arm now
  actually serves (with the documented two-deriver interim). Stage G
  (effects + outbox) remains.
- **Path to removal.** Soak on main at the ON default; then the post-soak PR
  retires the flag, removes the OFF path (and the opposite regression-guard
  suites and the `toolshed-baked-opposite` capability), and closes out this
  entry.

---

### `viewScopedReplication` / `webViewScopedReplication`

- **Added by:** Bernhard Seefeld, 2026-09-09.
- **Toggle:** `EXPERIMENTAL_VIEW_SCOPED_REPLICATION` sets the global default;
  `EXPERIMENTAL_WEB_VIEW_SCOPED_REPLICATION` sets the web client override. Both
  are available through `RuntimeOptions.experimental`, deployment metadata, and
  the shell's build defines. Both have server authority in the experimental flag
  registry; explicit environment values still take precedence when adopting
  deployment defaults. Both are `"deployment"` in `SHELL_FLAG_SOURCES`, so the
  browser shell runs what the toolshed serving it publishes, and a shell build
  define pins either flag over the deployment.
- **Default:** both unset, which is on for a web client under server execution.
  A web runtime resolves
  `webViewScopedReplication ?? viewScopedReplication ?? true`, and only under
  `serverExecution: true` (`Runtime.viewScopedReplicationRequested`). An
  explicit web `false` turns it off, and so does a global `false` where the web
  override is unset; an explicit web value outranks the global one either way.
  Without server execution neither flag does
  anything, whatever its value: the runtime requests no view replication, and
  the memory server advertises `viewScopedReplicationV1` only under server
  execution. CI sets neither flag on either arm, so its ON arm runs the
  default, and the ON arm's posture probe fails a toolshed that publishes it
  off.
- **Scope:** requires `serverExecution: true`, the browser-worker
  `clientClass: "web"` preset, and a server advertising
  `viewScopedReplicationV1`. Other client classes retain ordinary replication.
  Every browser tab owns its own runtime and authenticated view interests.
- **Behavior:** piece opening reads the name and opaque UI tip; mounted views
  register renderer demand. The server selects supporting documents from
  observed execution reads and shared component contracts. Client JavaScript
  runs only with admitted, resident inputs and current producer/source evidence.
  Unavailable attempts abort without implicit pulls; server-only nodes retain
  their confirmed outputs.
- **End state and removal:** validate selection, reconnect behavior, component
  coverage, and speculative currency for each supported client class. Graduate
  classes deliberately, then remove their overrides and the global switch once
  every supported class uses this protocol.
- **Status (2026-09-09):** experimental and off by default. See
  [view-scoped client replication](../features/view-scoped-client-replication.md)
  for the current bounds and
  [the implementation plan](../plans/view-scoped-client-replication.md) for
  follow-up work.
- **Status (2026-10-22):** off by default. Under the served vote burst at
  5x5, with the flush deadline capped at 1000 ms, the benchmark with the flag
  on reads faster than with the serving loop off on the main thread, 3.4 s
  against 4.3 s, and about the same in the worker, 3.5 to 3.6 s against 3.7
  to 3.8 s, a difference within the half second its readings vary by between
  runs. Under the FabriChat send burst the worker arm with it on reads 3.8 to
  5.1 s against 3.0 s with the loop off. The
  planner plans a wave the deadline cut over its last UI walk; a
  plan whose delivery is unchanged reaches the session without a watch-set
  evaluation, and one whose delivery only grew without a full re-evaluation
  of the session, its added roots evaluated and its support graph extended
  by them; the committed documents reach the sessions before the planner
  walks; and a walk after a change reads again only the cells whose recorded
  reads it touched, for a plan of 220 to 266 ms where it was 442 ms. What
  remains is a plan per session carrying about 320,000 characters of roots
  and producer bases. A client that runs nothing of a piece itself shows an
  event's consequence a wave before the derivations that read it whenever a
  flush deadline comes between them, the trade
  [the events specification](../specs/server-side-execution/events.md) states
  in §2
  ([read-through record](../history/development/performance/2026-10-22-served-chat-burst-event-view-under-read-through.md),
  [chat record](../history/development/performance/2026-10-22-served-chat-burst-and-the-deferred-settle.md),
  [vote record](../history/development/performance/2026-10-22-served-vote-batching-and-planner-reads.md),
  [the earlier record](../history/development/performance/2026-10-22-view-scoped-replication-vote-burst.md)).
- **Status (2026-10-23):** off by default. With the serving loop in the worker
  and the store read-through on, the vote burst at 5x5 reads 2.4 and 2.5 s with
  the flag on against 2.9 and 3.4 s with the loop off, an end that on the flag's
  arm is every client's vote list, which the tallies the server derives can
  follow by a wave; the FabriChat send burst 3.0 and 3.1 s against 2.0 and 2.2
  s; and the Topics navigation benchmark is faster in four segments and slower
  on the board, 2.6 s against 1.7 s, for a journey of 4.9 s against 4.6 s. One
  rendered lunch vote at 296 votes takes about 1.1 s against 0.7 s. The plan's
  read index is held per producer and a selection is resolved over the roots it
  adds, which took the serving worker's plan to 307 ms a vote and the memory
  server's selection handling to 41 ms without moving the vote: the browser's
  runtime worker, re-proving producers at each committing run's read validation,
  is that vote's critical path ([three-realm
  record](../history/development/performance/2026-10-23-one-served-vote-across-three-realms.md),
  [plan and selection
  record](../history/development/performance/2026-10-23-served-vote-plan-and-selection.md),
  [chat
  record](../history/development/performance/2026-10-23-served-chat-burst-per-session-rows.md)).
- **Status (2026-10-27):** off by default. The browser shell takes both flags
  from its deployment rather than from its build, so a toolshed started with
  `EXPERIMENTAL_WEB_VIEW_SCOPED_REPLICATION=true` turns it on for the browsers
  it serves, where the shell's resolved `serverExecution` is on as well (the
  scope above). A shell build define still pins either flag, and
  `serverExecution` too.
- **Status (2026-11-01):** on by default for a web client under server
  execution, with no effect without it. CI's ON arm had set the web override
  `true` on its servers, baked shells and integration suites; it now sets
  nothing and runs the default. A deployment that runs server execution and
  wants the old posture sets `EXPERIMENTAL_WEB_VIEW_SCOPED_REPLICATION=false`.


### `lazyMaterialization`

**Last checked:** 2026-09-15. **Status:** implemented, on by default.

- **Toggle via.** `EXPERIMENTAL_LAZY_MATERIALIZATION` environment variable, or
  `new Runtime({ experimental: { lazyMaterialization: false } })` for the eager
  posture, subject to the validation limits below. The flag is server-authoritative for deployed clients
  (`EXPERIMENTAL_FLAG_AUTHORITY`), so a server's `false` carries the `cf`
  clients it serves. The browser shell has no build-time define for this
  flag, so a shell build runs the runtime default and the override does not
  reach it: a server rolled back serves browsers running the other arm.
- **Purpose.** Materialize a lift's argument lazily. The runner marks the
  action's transaction (`markLazyMaterialize`), and `Cell.get()` on a marked
  transaction hands back a schema-observing view instead of building everything
  the schema selects in one pass. The body reads the paths it touches and
  nothing else; a reader that touches data the schema no longer describes
  refuses, and the run is disposed of as an argument that did not resolve.
  Unmarked transactions read exactly as they did before.
- **Behavior.**
  [`../features/lazy-cell-materialization.md`](../features/lazy-cell-materialization.md)
  — what a view checks, where it diverges from an eager read, and where a
  schema-less read takes over.
- **Design, measurements and staging.**
  [`../history/plans/lazy-cell-materialization.md`](../history/plans/lazy-cell-materialization.md).

**Validation and rollback limits.** Off is not qualified as an equivalent
rollback. Eager reads can hand `undefined` to a body whose schema promises a
value, producing a TypeError where the lazy read refuses. The focused
`unresolved-input-lift.test.ts` pins the missing followed-document case; the
served notebook scenario also exposes an unavailable nullable edit input.
The corrected notebook reload renders all seven notes in both postures, but
the eager run fails on those browser errors. Keep these failures visible when
qualifying a rollback route; rendering alone is not a successful run.

Direct Runtime construction does not read the environment variable. An eager
comparison must set the runtime option or temporarily change the built-in
default, including the browser constructor. Selected runner, runtime-client,
and shell integration results are in the
[integration evidence](../history/development/performance/2026-09-14-lazy-off-integration.md).
The [rollout evidence](../history/development/performance/2026-09-11-lazy-materialization-f3-rollout-evidence.md)
distinguishes eager unit failures from lazy-specific dependency/count
expectations and assertions of the built-in default. The
[reload diagnosis](../history/development/performance/2026-09-15-lazy-reload-diagnosis.md)
and [navigation-policy follow-up](../history/development/performance/2026-09-15-notebook-reload-navigation-policy.md)
separate nullable-read errors from a test's assumption about the selected page.
The flag owner decides whether and when to retire the switch. The
[fast-follow record](../history/plans/lazy-materialization-fast-follow.md) contains
pinned measurements and their limits. Use the [benchmark guidance](BENCHMARKS.md)
for new comparisons; neither the measurement record nor read-count equality
qualifies an operational rollback.

One behavior difference is deliberate rather than a defect, and it is the point
of the mode: a lift that FORWARDS its argument onward without reading through it
takes no dependency on the values inside, so it does not re-run when they
change. That is safe because forwarding passes a LINK — whatever the value is
written into re-reads through it and re-runs — and because a change to the
REFERENCE still re-triggers the reader, since link resolution registers its own
probe reads. `Pattern Runner - Lift` pins both halves: the forwarding lift runs
once instead of twice, while the inner lift still runs and still produces the
new result.

A view describes the instant its `.get()` fixed, so a reader iterating a list
while writing into it walks the list as it stood, and a lift that writes into a
`Writable` input reads back what it wrote by taking the read again. Both
readings on a marked transaction pin — the schema view and the schema-less
proxy; unmarked reads are untouched, so the standing handle long-lived consumers
rely on keeps tracking current state.

Handlers materialize eagerly by decision: the [handler context
record](../history/development/performance/2026-09-11-lazy-handler-context-prototype.md)
holds the measurements and the conditions for revisiting.

### `readerSchemaPrecedence`

- **Toggle via.** `EXPERIMENTAL_READER_SCHEMA_PRECEDENCE` environment variable
  (through the canonical env registry) or
  `RuntimeOptions.experimental.readerSchemaPrecedence`; browser-side, the
  build define of the same name
  ([`runtime/shell/felt.config.ts`](../../runtime/shell/felt.config.ts) /
  [`runtime/shell/src/lib/env.ts`](../../runtime/shell/src/lib/env.ts),
  parsed by the one canonical parser) — baked at build time, so a browser
  rollback ships with a redeploy. The ambient control point is
  [`runtime/runner/src/reader-schema-precedence-config.ts`](../../runtime/runner/src/reader-schema-precedence-config.ts).
  Server-authoritative in `EXPERIMENTAL_FLAG_AUTHORITY`: a server publishes
  its resolved posture at `/api/meta` and a deployed CLI adopts it (an
  explicit `EXPERIMENTAL_*` override still wins), because the server's
  traversal decides what a subscription ships and both sides must resolve
  hops under the same combine rule.
- **Added by.** Robin McCollum, in #6338.
- **Purpose.** Resolves the schema at a link crossing by reader precedence
  (`combineSchemaForLink` in
  [`runtime/runner/src/traverse.ts`](../../runtime/runner/src/traverse.ts)):
  the reader's schema is used as it stands, and the link's stored schema is
  adopted only where the reader is agnostic — a true or empty reader adopts it
  under the reader's own `asCell` wrapper, and a false reader stays false. A
  link routinely describes (and requires) more of its target than the reader
  asked for; under the legacy strict pseudo-intersection those extras widened
  what a read loaded and tracked, and a link-only `required` entry could void
  the reader's narrower view. `default` is the exception that crosses the
  precedence line: a value's default is inherited from the last crossed
  schema that declares one. Spec:
  [`docs/specs/link-schema-precedence.md`](../specs/link-schema-precedence.md)
  (consolidated), with
  [`docs/specs/memory-v2/05-queries.md`](../specs/memory-v2/05-queries.md)
  §5.3.4 for the query-pipeline context.
- **Current default and planned end state.** On by default; an explicit
  `false` restores the strict pseudo-intersection (`combineSchema`) at link
  crossings as a rollback override, and a read addressed at a link slot then
  projects by the link's stored schema rather than resolving it against the
  reader's. The rollback is plain ambient
  last-construction-wins state: each Runtime construction sets it from its
  resolved option, and dispose deliberately does NOT reset it — a server
  runs one serving runtime per space and disposes idle ones while the rest
  live, so a teardown reset would lift a rollback out from under them.
  Successive runtimes in one test process still get differing flag states,
  because every construction sets (an unset option setting the default). Compatibility: a server
  posture that DECLARES no `readerSchemaPrecedence` predates the flag and
  necessarily runs the strict combine, so adoption treats absence as the
  legacy `false` until the compatibility window closes
  (`parseServerExperimentalOptions`); an unreachable server leaves the
  built-in default. The flag gates only the combine rule: the cfc relevance
  marking off link schemas (`schemaHasIfc` at the read entry point and at
  traversal hops) is unconditional in both arms.
- **Status on 2026-08-27.** Landed on by default in #6338; the rollback arm,
  the ambient lifecycle (construction set, no teardown reset, throwing
  construction), and the default inheritance are covered by unit tests in
  `runtime/runner/test/combine-schema.test.ts` and
  `runtime/runner/test/experimental-options.test.ts`.
- **Path to removal.** Soak the default; then remove the env mapping, the
  runtime option and its authority entry, the ambient config module, the
  rollback branch in `combineSchemaForLink` and its unit tests, and the
  combine-mode bit in the link-hop selector memo key.

### `agentBuiltin`

- **Toggle via.** `EXPERIMENTAL_AGENT_BUILTIN` environment variable (through
  the canonical env registry) or `RuntimeOptions.experimental.agentBuiltin`.
  Server-authoritative in `EXPERIMENTAL_FLAG_AUTHORITY`: under server
  execution the server runs the builtin and creates the record, so a client
  on the other value would stage requests the deployment never picks up, or
  refuse ones it would. A client connecting to an older server that publishes
  no value for this flag adopts that server's legacy off posture.
- **Added by.** Bernhard Seefeld, agent requests stage 3
  ([`docs/history/plans/agent-requests-implementation.md`](../history/plans/agent-requests-implementation.md)).
- **Purpose.** Gates the `agent` builtin
  ([`docs/common/capabilities/agent.md`](../common/capabilities/agent.md)):
  a pattern's request for an agent run, staged as a sink request under the
  `agent` sink and handed to a runner through an `AgentRun` record. With the
  flag set to `false`, the builtin stays registered — a pattern naming it
  compiles — but every request settles with `pending: false` and an error
  naming this flag; nothing is staged and no record is written.
- **Current default and planned end state.** On by default. Set
  `EXPERIMENTAL_AGENT_BUILTIN=false` or pass
  `RuntimeOptions.experimental.agentBuiltin: false` to refuse requests while
  the rollback flag exists. A queued request needs a configured runner for the
  requester's home space to claim it. After the default-on posture soaks,
  delete the flag and the refusal branch in
  `runtime/runner/src/builtins/agent.ts`.
- **Status on 2026-09-21.** Implemented behind the flag; the builtin's
  staging, memo, abandonment, tool check, and record derivation are covered
  by `runtime/runner/test/agent-builtin.test.ts`, and its sink governance by
  `runtime/runner/test/agent-sink-governance.test.ts`.
- **Path to removal.** Remove the env mapping, the runtime option and its
  authority entry, and the refusal branch after the default-on posture soaks.

### `localSessionDocuments`

- **Toggle:** `EXPERIMENTAL_LOCAL_SESSION_DOCUMENTS=true`, or
  `RuntimeOptions.experimental.localSessionDocuments: true`. Server-authoritative
  for deployed clients; the shell adopts the deployment value unless its build
  define explicitly overrides it.
- **Default:** off. An omitted option or explicit `false` synchronizes session
  documents. `serverExecution: true` always synchronizes them, regardless of
  this flag.
- **Added by:** Bernhard Seefeld (#8919).
- **Purpose:** in client-execution mode, keep the replica's own session instance
  local. Its reads create no remote watches, and outgoing commits omit its
  operations and read dependencies. Explicitly named foreign session instances
  use server reads and admission; they are not treated as locally absent.
  Transactions whose reads, writes, and preconditions are entirely local settle
  without opening a connection. A commit whose writes are all local but that
  read a shared document travels as a validation-only commit, because its
  session writes are only as good as those reads: a rejected verdict rolls
  them back, and it is what runs a handler again against fresh state, since
  no later frame does. Mixed commits roll back session writes on rejection.
  Runtimes sharing a storage manager must agree on the effective
  session-storage policy.
- **Toolshed:** publishes the deployment's flag for clients but keeps its own
  webhook runtime's session documents synchronized, so their values remain in
  the server store across runtime recreation.
- **Rollout:** deploy memory-server support for validation-only commits before
  enabling the flag. Older servers reject session writes that require
  shared-read validation. Leave the flag off until that support is deployed.
- **Removal path:** validate rollback, route replacement, scoped reactivity,
  and the performance benefit with the flag enabled; then graduate local
  session storage for client execution and remove the flag. Server execution
  retains session synchronization.
- **Tests:** `runtime/runner/test/storage/local-session-documents.test.ts`
  covers omitted, false, and true values in both execution modes. Cross-runtime
  session fixtures run with the flag off and are explicitly skipped when it is
  on; their user-scope counterparts run in both settings.
- **Status (2026-10-16):** implemented, off by default. On the FabriChat
  room cold load it removes the session writes from a load's commits and
  spares the three commits a load makes that read nothing shared, while 167
  of the 168 it empties still carry shared reads and travel for validation;
  the load's other counts and its wall time stay where they were
  (`docs/history/development/performance/2026-10-16-fabrichat-room-cold-load-local-session-documents.md`).
  Settling those commits on the client without the round trip cuts the
  server's commits to one a load and leaves the client's counts and wall time
  unchanged, so the round trip is not on the load's critical path; the
  validation stays for rollback. The remaining cost of the flag is the server
  recording a commit for each validation-only round trip.

### `sharedMemoryConnection`

- **Toggle via.** `EXPERIMENTAL_SHARED_MEMORY_CONNECTION` environment variable
  (through the canonical env registry) or
  `RuntimeOptions.experimental.sharedMemoryConnection`. Server-authoritative in
  `EXPERIMENTAL_FLAG_AUTHORITY`: whether a connection may carry several spaces
  is a property of how the deployment routes connections, so a client follows
  what the deployment publishes. The shell follows it too, unlike its other
  flags: `SHELL_FLAG_SOURCES`
  ([`runtime/runner/src/deployment-meta.ts`](../../runtime/runner/src/deployment-meta.ts))
  gives it to the deployment,
  so a compiled toolshed publishes its value in the
  `<meta name="cf-deployment">` element of every page it serves, beside the
  memory URL, and the shell adopts it from there, or from `/api/meta` when the
  page states nothing or came from another origin, under
  `adoptServerExperimentalOptions` (`experimentalForDeployment` in
  [`runtime/shell/src/lib/env.ts`](../../runtime/shell/src/lib/env.ts)). The
  shell build define of the same name is the override: set, it wins over the
  deployment either way, as an explicit `EXPERIMENTAL_*` does for `cf`; a
  release build leaves it unset.
- **Added by.** Bernhard Seefeld, 2026-09-29
  ([`docs/specs/memory-v2/connection-multiplexing.md`](../specs/memory-v2/connection-multiplexing.md)).
- **Purpose.** With the flag on, the runner's storage manager opens one
  memory connection per host, dialed without a space in its address, and
  mounts the session of every space on that host on it. Each key
  authenticates once per connection with `connection.auth`, and its sessions
  open without a signature of their own. Toolshed under the flag verifies
  `connection.auth` and advertises the [`connectionAuth`](#connectionauth)
  capability. With the flag off, each space has a connection of its own
  whose address names the space. Authentication follows the server's
  advertised capabilities in either topology: `connection.auth` when
  advertised, otherwise a signed `session.open`. A routed toolshed
  advertises `connectionAuth` independently of this flag. Direct toolshed
  advertises it under the flag. A client with the flag on against a server
  that does not advertise `connectionAuth` still shares the connection,
  and signs each `session.open` on it, one at a time. One runner does not
  follow the flag: the toolshed's own in-process runtime always dials
  dedicated connections to `MEMORY_URL` (`createToolshedRuntime` in
  `runtime/toolshed/runtime-options.ts`), because under Mode A that address
  routes by the space in it; the posture the toolshed publishes still
  carries the flag.
- **Current default and planned end state.** Off by default. A deployment
  that routes a memory connection to a toolshed by the space its address
  names cannot serve a connection that carries several spaces, so the flag
  stays off there until a router terminates client connections. The Mode A
  router also accepts the dedicated `?space=<DID>` address, so routed-capable
  clients and toolsheds can be installed with sharing off, Memory WebSockets
  moved to the router, and sharing enabled after that path passes acceptance.
  Enabling it is a toolshed restart with the variable set: every client,
  the shell included, adopts the value from the deployment, so one release
  build serves a deployment with sharing on and one that routes by space.
  The end state is always-on.
- **Status on 2026-09-29.** Implemented behind the flag. The server side is
  covered by `runtime/memory/test/v2-server-connection-auth.test.ts`, the
  client library by `runtime/memory/test/v2-client-connection-auth.test.ts`,
  and the runner's connection sharing by
  `runtime/runner/test/remote-session-shared-connection.test.ts`. Three
  server behaviors that a connection carrying one space cannot observe are
  not gated: a connection handles frames for different spaces independently,
  `session.close` ends one session, and a presence membership belongs to a
  session.
- **Status on 2026-10-08.** The shell adopts the flag from its deployment,
  from the `cf-deployment` element of the page a compiled toolshed serves or
  from `/api/meta`, with the build define as the override; a release build
  leaves the define unset. Covered by `runtime/shell/test/deployment.test.ts`
  and `env.test.ts`, `runtime/toolshed/routes/shell/shell.test.ts` and
  `runtime/runner/test/deployment-meta.test.ts`.
- **Path to removal.** Turn the default on once every deployment serves
  shared connections, and point every toolshed's `MEMORY_URL` at its router
  (infra#244) so the toolshed's own runtime no longer needs the
  connection-per-space path; then remove the env mapping, the runtime option
  and its authority entry, the shell define and its `SHELL_FLAG_SOURCES`
  entry, the toolshed's override in `createToolshedRuntime`,
  `RemoteSessionFactory`'s connection-per-space path, and the `?space=`
  address parameter.

### `localFold`

- **Toggle via.** `EXPERIMENTAL_LOCAL_FOLD` environment variable (through the
  canonical env registry) or `RuntimeOptions.experimental.localFold`;
  browser-side, the build define of the same name
  ([`runtime/shell/felt.config.ts`](../../runtime/shell/felt.config.ts) /
  [`runtime/shell/src/lib/env.ts`](../../runtime/shell/src/lib/env.ts)),
  baked at build time. Server-authoritative in `EXPERIMENTAL_FLAG_AUTHORITY`:
  a deployed CLI adopts the posture the server publishes, with an explicit
  `EXPERIMENTAL_*` still winning. The flag is consumed from the Runtime
  instance, at the one place the scheduler marks a reactive run's transaction
  as carrying derived writes
  ([`runtime/runner/src/scheduler/run.ts`](../../runtime/runner/src/scheduler/run.ts));
  there is no ambient control point.
- **Added by.** Robin McCollum, 2026-10-14.
- **Purpose.** Gates the _local fold_ of
  [`docs/specs/memory-v2/03-commit-model.md`](../specs/memory-v2/03-commit-model.md)
  §3.8.3. A principal may read a space it cannot write, and a reactive
  computation it runs there still writes its outputs. With the flag off, a
  write of that kind that the space refuses for lack of a grant is reverted
  like any other rejection, the scheduler takes no retry on it, and the
  revert does not run the computation again; it runs again when an input it
  did not write changes, and is refused again. With the flag on, the replica
  keeps the write as a fold over the document's confirmed value, and the
  re-run the refusal causes reads what it computed and settles.
- **Current default and planned end state.** Off by default. Set
  `EXPERIMENTAL_LOCAL_FOLD=true` or pass
  `RuntimeOptions.experimental.localFold: true` to keep refused derived
  writes as folds. The end state is one arm: either the fold graduates to
  unconditional behavior or the revert does, and the flag goes with the arm
  that loses.
- **Status on 2026-10-14.** Both arms are covered by
  `runtime/runner/test/refused-derived-write.test.ts`, and the plumbing by
  `runtime/runner/test/experimental-options.test.ts`.
- **Status on 2026-10-20.** A refused derived write the replica reverts takes
  no scheduler retry, so a READ principal running a pattern locally settles
  after one refusal per computation. Its derived state is not stored, the
  panel list's result container among it, so such a principal sees a loom's
  root without its panels; `runtime/toolshed/test/loom-cold-reader.test.ts`
  pins that beside the cases that render them: a WRITE viewer under local and
  server execution, a READ viewer under server execution, and a READ viewer
  under local execution with the flag on.
- **Path to removal.** Remove the env mapping, the runtime option and its
  authority and shell-source entries, the shell define, and the gate in the
  scheduler. If the fold loses, the fold machinery in
  `runtime/runner/src/storage/v2.ts`, the `derivedWrites` transaction flag,
  and §3.8.3 go with it.

### `pieceCreatorRecord`

- **Toggle via.** `EXPERIMENTAL_PIECE_CREATOR_RECORD` environment variable
  (through the canonical env registry) or
  `RuntimeOptions.experimental.pieceCreatorRecord`. The shell adopts it from
  its deployment (`SHELL_FLAG_SOURCES` in
  [`runtime/runner/src/deployment-meta.ts`](../../runtime/runner/src/deployment-meta.ts)),
  and it is server-authoritative in `EXPERIMENTAL_FLAG_AUTHORITY`: whether
  pieces carry the record is the deployment's decision, since its serving side
  is what binds an update-added field to it. The flag is consumed from the
  Runtime instance, at the one place a setup writes the record, where it
  brings a piece into being (`#setupInternal` in
  [`runtime/runner/src/runner.ts`](../../runtime/runner/src/runner.ts)); there
  is no ambient control point.
- **Added by.** Bernhard Seefeld, 2026-11-01.
- **Purpose.** Gates the record of a piece's creator
  ([`docs/plans/piece-creator-owns-update-added-fields.md`](../plans/piece-creator-owns-update-added-fields.md)):
  the `creator` meta field a setup writes on a new piece's result document,
  naming the DID of the principal the piece was created for. A child a piece
  instantiates records its parent's creator; a piece a served run creates
  records the run's actor; a run that acts for no one records nothing. The
  runtime never records one for a piece from before the record, and keeps a
  record an earlier build stored: what a later transaction could take as
  evidence of its creator, the stored labels of its
  owner-protected fields or which piece is its space's root, is something
  any other writer of the space can arrange. Such a piece releases nothing,
  and a field an update adds to it binds its first writer, as before the
  record. Commit preparation admits a write to the field only in the
  transaction that installs the piece's first pattern pointer, with the
  runtime's own mark vouching for the value, and refuses every other write to
  it, whatever grant the writer holds. The memory store judges the record
  too, whatever the flag: a session's commit may write one only where none is
  stored and only naming a principal the session authenticated as (its key,
  or the root issuer of the proof chain it presented), and may not
  change or remove a stored one except by deleting the document
  ([`runtime/memory/v2/cfc-creator-record.ts`](../../runtime/memory/v2/cfc-creator-record.ts)).
  Every session is judged alike, one of the deployment's own service or
  delegating identity included; only the commits the server makes itself are
  not, and a serving runtime's writes reach the store as its wave's `derived`
  commit. So a runtime on a client records only its own identity, and logs
  `piece-creator-record-skipped` where it records none: at `info` for a
  child it instantiates under another principal's piece, which every
  participant but the parent's creator does, and at `warn` for a piece it
  creates for another principal. The
  store's check is a stopgap against a forged record, not what makes the
  record trustworthy (`cfcPatternReclassification` below lists what remains). With the flag off, no record is written and a stored one is left as it
  is. The record exists so that a
  field a later release adds with `ownerPrincipal: CurrentPrincipal` is bound
  to the piece's creator rather than to whoever first writes it; that binding
  follows the record wherever one is stored and is gated by nothing else, so
  the flag decides which pieces carry a record and so which bind.
- **Current default and planned end state.** On by default. Set
  `EXPERIMENTAL_PIECE_CREATOR_RECORD=false` or pass
  `RuntimeOptions.experimental.pieceCreatorRecord: false` to stop recording
  creators.
  The record and its admission rule are spec text under the CFC
  correspondence procedure, so they land behind `SPEC-PENDING` markers in
  `runtime/runner/src/cfc/prepare.ts` naming the ruling,
  [specs pull request 87](https://github.com/commonfabric/specs/pull/87), and
  in `runtime/memory/v2/cfc-creator-record.ts` naming the store's ruling
  stacked on it. The
  store's admission refuses more than that ruling does and stores nothing new,
  so it runs unconditionally; the ruling that states it is
  [specs pull request 112](https://github.com/commonfabric/specs/pull/112), stacked on pull request 87. Once those rulings merge, the record becomes unconditional
  and the flag is deleted.
- **Status on 2026-11-30.** Implemented and on. The record and the writes
  refused are covered by `runtime/runner/test/cfc-piece-creator.test.ts`, the
  binding, and the absence of a record on a legacy piece, by
  `runtime/runner/test/cfc-creator-owner-binding.test.ts`, and the plumbing by
  `runtime/runner/test/experimental-options.test.ts`. The store's admission
  (2026-11-27) is covered by `runtime/memory/test/v2-cfc-creator-record.test.ts`.
- **Path to removal.** Remove the env mapping, the runtime option and its
  authority and shell-source entries, the default, and the gate at the write
  site in `#setupInternal`; the meta field, the transaction mark and the
  admission in `prepare.ts` stay.

### `cfcCommittedSubjectCandidates`

- **Toggle via.** `EXPERIMENTAL_CFC_COMMITTED_SUBJECT_CANDIDATES` environment
  variable (through the canonical env registry) or
  `RuntimeOptions.experimental.cfcCommittedSubjectCandidates`. The shell adopts
  it from its deployment (`SHELL_FLAG_SOURCES` in
  [`runtime/runner/src/deployment-meta.ts`](../../runtime/runner/src/deployment-meta.ts)),
  and it is server-authoritative in `EXPERIMENTAL_FLAG_AUTHORITY`: which
  readers a display admits to a value is the deployment's decision. The flag
  is consumed from the worker's Runtime where it builds its render resolver
  (`renderConfidentialityResolverFor` in
  [`runtime/runtime-client/src/backends/runtime-processor.ts`](../../runtime/runtime-client/src/backends/runtime-processor.ts)),
  as the resolver's `committedSubjectCandidates` switch.
- **Added by.** alex-claude, 2026-11-26.
- **Purpose.** Gates one membership candidate at the display boundary. A
  module policy's `subject` is committed (`{digestOf}`) when its label crosses
  a space boundary (spec §4.6.4.1), and spec §4.9.3 then gives it no
  candidate space, so a rule guarding on
  `HasRole(reader, THIS_POLICY.subject, "reader")` fires for no reader. With
  the flag on, `membershipSpacesInConfidentiality` in
  [`runtime/runner/src/cfc/render-ceiling.ts`](../../runtime/runner/src/cfc/render-ceiling.ts)
  also lists each space the label was derived from whose digest a committed
  subject is, and the ACL point query decides as for any other candidate. No
  commitment is opened and nothing is enumerated. The reconciler watches such a
  space's ACL whatever the flag says, which decides nothing.
- **Current default and planned end state.** On by default; off is the kill
  switch that restores spec §4.9.3 as specs pull request 49 states it. The
  rule admits more than §4.9.3 does today, at the strict default, so it is a
  nonconforming semantic gap recorded in
  [`cfc-spec-correspondence.md`](cfc-spec-correspondence.md) and the
  [conformance statement](../specs/cfc-conformance-statement.md) §5. Its
  deciding site carries a `SPEC-PENDING` marker
  naming [specs pull request 110](https://github.com/commonfabric/specs/pull/110),
  stacked on [specs pull request 49](https://github.com/commonfabric/specs/pull/49).
  Once that ruling merges and the change that re-derives the kernel at the
  reconciled pin lands, the rule is unconditional and the flag is deleted.
- **Status on 2026-11-27.** Implemented and on, at Berni's direction to
  build the simpler rule and revise it once the ruling lands. The rule and the switch are
  covered by `runtime/runner/test/cfc-render-ceiling.test.ts`, and the plumbing
  by `runtime/runner/test/experimental-options.test.ts`.
- **Path to removal.** Remove the env mapping, the runtime option and its
  authority and shell-source entries, the default, and the resolver switch;
  the candidate in `render-ceiling.ts` stays.

### `cfcPatternReclassification`

- **Toggle via.** `EXPERIMENTAL_CFC_PATTERN_RECLASSIFICATION` environment
  variable (through the canonical env registry) or
  `RuntimeOptions.experimental.cfcPatternReclassification`. The shell adopts
  it from its deployment, and it is server-authoritative in
  `EXPERIMENTAL_FLAG_AUTHORITY`, as `pieceCreatorRecord` is: the label a
  serving run stores decides who may read the value. The Runtime hands each
  transaction it creates the flag and `pieceCreatorRecord` together
  (`setCfcPatternReclassification` in `#newTransaction`, in
  [`runtime/runner/src/runtime.ts`](../../runtime/runner/src/runtime.ts)), so
  with `pieceCreatorRecord` off the flag has no effect.
- **Added by.** alex-claude, 2026-11-25, for the share-space experiment
  ([`patterns/dev/test/share-space-declassify/PROPOSAL.md`](../../patterns/dev/test/share-space-declassify/PROPOSAL.md)).
- **Purpose.** Gates the reclassification a pattern declares with
  `Reclassified<T, Rules>` on a computation's result (`ifc.reclassify`).
  Commit preparation replaces each clause of the flow join that is a `User`
  clause the written piece's recorded creator alone may release
  (`clauseReleasableBy`) with that clause or `PolicyOf<Rules>`, the policy's
  subject resolved to the written document's space, before the join is
  measured against the target and stamped. Every other clause and all
  integrity are kept. A declaration is honored only from a schema a writer
  brought, where one declaration covers every path the transaction wrote on
  the document and every writer there is the module the piece's
  `patternIdentity` names. It is honored only where the access list of the
  piece's space, and of the written document's space, lets the creator and no
  one else write (readers may hold READ; a missing list fails closed), only
  where the store serving each of those spaces said, when the session opened,
  that it enforces the space's access list (`accessListsEnforced` in the
  `session.open` result, which a server sets when `MEMORY_ACL_MODE` is
  `enforce`), and only in a run acting for no one or for
  the creator. Otherwise, with the flag
  off, with no recorded creator, with no such clause, in a space another
  principal may write, against a store that does not enforce access lists, or
  in another principal's run, the join is stored as
  derived, and a
  diagnostic says why. Whatever the flag, a malformed declaration refuses
  the write, and so does one that covers a value written on a document the
  transaction did not create, unless that document stored the same
  declaration at that path. Also whatever the flag, a lift whose result schema declares a
  reclassification stores its result as a copy rather than as references into
  its inputs, whose labels a reference keeps.
- **Current default and planned end state.** On by default, and releasing nothing
  against a store that does not enforce access lists. The rule is a
  semantic gap under the CFC correspondence procedure, and its deciding site
  in `runtime/runner/src/cfc/prepare.ts` carries a `SPEC-PENDING` marker naming
  [specs pull request 111](https://github.com/commonfabric/specs/pull/111)
  (SC-58). The store admits a session's `creator` record only when it names
  the principal the session authenticated (`pieceCreatorRecord` above), so a
  modified client can no longer write a piece naming another principal as its
  creator. A member with WRITE on the piece's space, or on the written
  document's space, who could repoint the piece, rewire its argument or write
  a document there that it reads releases nothing, because a release is
  honored only where the creator alone may write those two spaces; a
  multi-writer share space is not supported. A space a release reads from
  beyond those two is not checked, so a member who may write one of those can
  still change what it holds. The deployment's service principals, which hold
  an implicit OWNER on every space, are trusted runtimes and are not counted
  as other writers. A piece created before the creator record has none and
  releases nothing. The flag is on ahead of the rulings, which stand between
  it and its removal: the creator record
  ([specs pull request 87](https://github.com/commonfabric/specs/pull/87)),
  the store's admission of it
  ([specs pull request 112](https://github.com/commonfabric/specs/pull/112))
  and the reclassification itself (#111). A store that does not enforce
  access lists admits writes its lists do not grant, so the release reads what the
  store itself reports for the space rather than any deployment setting, and a runtime
  connected to such a store releases nothing whatever its flags. The
  fixture's `PROPOSAL.md`, Risks,
  lists the risks that remain, and its "CFC debt" section states the policy the sole-writer condition
  stands in for.
- **Status on 2026-11-30.** Implemented and on. The substitution is covered
  by `runtime/runner/test/cfc-reclassify.test.ts`, the plumbing by
  `runtime/runner/test/experimental-options.test.ts`. With
  this flag and `pieceCreatorRecord` on, the end-to-end share in
  `patterns/dev/test/share-space-declassify/` lands and a reader of the share
  space sees it (README, finding 7, and
  `patterns/integration/share-space-reclassify-two-browsers.test.ts`). The
  conditions for turning it on are in that fixture's `PROPOSAL.md`, Risks.
- **Path to removal.** Once the three rulings merge, remove the env mapping,
  the runtime option and its authority and shell-source entries, the default,
  and the transaction dial. The substitution in `prepare.ts` stays, with its
  store-enforcement condition.

### `cfcLabelTableEnvelopes`

- **Toggle via.** `EXPERIMENTAL_CFC_LABEL_TABLE_ENVELOPES` environment
  variable (through the canonical env registry) or
  `RuntimeOptions.experimental.cfcLabelTableEnvelopes`. The shell adopts it
  from its deployment, and it is server-authoritative in
  `EXPERIMENTAL_FLAG_AUTHORITY`: which envelope version a deployment's spaces
  hold is the deployment's decision, since every reader of those spaces has
  to read it. The Runtime hands each transaction it creates the flag
  (`setCfcLabelTableEnvelopes` in `#newTransaction`, in
  [`runtime/runner/src/runtime.ts`](../../runtime/runner/src/runtime.ts)). It
  has effect only beside
  [`cfcContentAddressedLabels`](#cfccontentaddressedlabels): a transaction
  that writes version 1 writes version 1 whatever this flag says.
- **Added by.** Bernhard Seefeld, 2026-12-08.
- **Purpose.** When on, the envelope persist path stores version-3 envelopes
  where it would store version 2. The label map of a version-3 envelope is a
  tree that holds each label once, under a name its content gives it, and
  each entry as a row in nested records that follow the entries' paths
  ([`docs/specs/cfc-stored-envelope.md`](../specs/cfc-stored-envelope.md),
  "The tree form"). A version-3 envelope resolves to the entries its
  version-2 spelling holds, in the same order, so no label, no read and no
  CFC decision differs; what differs is the bytes a document's envelope takes
  in the store and in each of its revisions. With the flag on, a stored
  envelope of version 1 or 2 is rewritten in version 3 on its document's next
  persist even when its labels are unchanged, which is how a store moves over
  without a data migration. A persist over a stored version-3 envelope writes
  the labels, rows and nodes that differ and leaves the rest of the tree as
  the store holds it, and its commit carries a read of each row it writes, so
  two writers of one row conflict and two writers of different rows of one
  document both keep their rows ("Changing a tree in place" in the same
  document). That holds for rows written by member. Where those writes
  would take more than 4,096 characters, and more than the whole of the
  rows, the persist writes `labelMap/rows` whole, which conflicts with
  every other writer of a row. A persist that changes the envelope's
  `schemaHash` or `stampPlacement` conflicts with every other writer of the
  envelope. A persist by member adds labels and removes none, so where it would
  leave more than 16 labels that no row names, and more than the labels in
  use, it writes the envelope whole, which holds the labels in use alone
  and conflicts in the same way.
  With the flag off, a stored version 3 is left as it is by a write that
  derives the same schema and labels and does not add
  `stampPlacement: "committed"` to it, and is otherwise written in the
  version `cfcContentAddressedLabels` selects.
- **Current default and planned end state.** Off. On by default once every
  deployed reader reads version 3, and then the spelling the persist path
  writes wherever it writes version 2 today.
- **Status on 2026-12-08.** Implemented, off by default. Every reader in the
  tree interprets version 3: the runner's metadata reader, the memory
  engine's commit and anchor readers, cf-harness's space-label reader, and
  `cf inspect`. A build without those readers fails closed on a version-3
  envelope and has no setting that changes that, so a deployment turns the
  flag on only when no such build reads its spaces. The memory connection's
  label tables share labels and paths across the envelopes of one message
  for versions 1 and 2, and pass a version-3 label map through as stored, so
  an inline label crosses once for each document that holds it rather than
  once for the message. The write path is covered by
  `runtime/runner/test/cfc-content-addressed-labels.test.ts`, the writes of
  changed members and their conflicts by
  `runtime/runner/test/cfc-label-tree-member-writes.test.ts`, the plumbing by
  `runtime/runner/test/experimental-options.test.ts` and
  `runtime/runner/test/deployment-meta.test.ts`.
- **Path to removal.** Turn the default on once deployed readers read
  version 3, let it soak, then remove the env mapping, the runtime option and
  its authority and shell-source entries, the default, and the transaction
  dial. The persist path then writes version 3 wherever it writes version 2
  today: where `cfcContentAddressedLabels` is on while that dial exists, and
  everywhere once it retires.

### `instanceNames`

- **Toggle via.** `RuntimeOptions.experimental.instanceNames` only. It is
  mapped to `null` in the canonical env registry, and the shell has no build
  define for it, so no environment can turn it on: one process naming
  instances binds a parent's children to other documents than the rest of its
  space does. The flip makes it env-reachable along with the boundary below.
  Server-authoritative in `EXPERIMENTAL_FLAG_AUTHORITY`, so a deployed CLI
  adopts the posture its server publishes, and `"deployment"` in
  `SHELL_FLAG_SOURCES`, so the shell runs the naming mode of the deployment it
  is served by. The flag is consumed from the Runtime instance through
  `namesInstances()` in
  [`runtime/runner/src/builder/instance-name.ts`](../../runtime/runner/src/builder/instance-name.ts),
  its one read: the engine passes it to every transformer pipeline it builds
  (`TransformationOptions.instanceNames`), and the compiled-code cache keys a
  naming compile under a variant of its own, so the two modes never share
  compiled bytes. There is no ambient control point.
- **Added by.** Dan Bornstein, 2026-10-23.
- **Purpose.** Gates naming a sub-pattern instance bound to a `const`
  ([`docs/specs/computed-cell-identity.md`](../specs/computed-cell-identity.md),
  "Sub-pattern instance identity"). With the flag on, the reactive-variable
  transformer stage wraps `const child = Child(...)` in
  `nameInstance(..., "child")`, and the builder takes that name as the
  instance's identity wherever no result key, node input or authored `.for()`
  names the instance already, in place of its position among its parent's
  anonymous roots. An unrelated sibling inserted ahead of such a child then no
  longer moves it onto another child's state. With the flag off, the
  transformer names no instance, so an instance nothing else names keeps its
  positional identity. A deployed parent's positional child is carried over to
  its name on the first setup that names it, and recorded in the parent's
  `instanceChildren` meta. Where the parent's setup record numbers the pattern
  the parent last set up otherwise than this runtime's build of it, an
  instance whose cell, or whose spot by order, the record vouches for is
  carried over as before; one at a number the record cannot vouch for is
  carried over only as the one positional child of its pattern identity, and
  otherwise starts fresh; and no instance of that parent takes the child at
  its own positional spot. With the flag off, carry-over, `instanceChildren`
  and the start's pre-sync have nothing to act on.
- **Current default and planned end state.** Off by default. The end state is
  on, with the flag and the positional compile of `const`-bound instances
  deleted. Turning it on is one-way for the data it writes: a parent whose
  children have been carried over binds them through `instanceChildren`, which
  a runtime with naming off does not read.
- **What has to come before turning it on.** A runtime whose naming mode
  differs from the one a space's data was written under, an older runtime or a
  current one with the flag off, must be kept away from that space by one
  mechanism, and that mechanism must be in place before naming writes any data.
  It has to cover runtimes already connected, long-lived browser tabs and
  backends among them, not only new admissions. A manifest entry an older
  guard reads is not enough on its own: an older runtime's plain reopen of a
  parent is never judged by its guard. The mechanism is a one-way mark on each
  space, recorded at the first commit from a naming runtime and only where the
  deployment's posture names instances, after which the memory server admits
  no runtime with naming off to the space (INV-16 in
  [`../specs/memory-v2/09-invariants.md`](../specs/memory-v2/09-invariants.md#inv-16--instance-naming-admission)).
  It is built. The memory server records the mark, enforces INV-16,
  advertises `instanceNameMark`, and takes its posture from this flag's
  deployment value, which toolshed gives it from `experimentalPosture()`. A
  `Runtime` declares its mode to its storage manager
  (`IStorageManager.setInstanceNames()`), whose memory clients declare
  `instanceNames: true` in every open of a naming runtime
  (`ConnectOptions.instanceNames`) and fail the connection permanently to a
  server that does not advertise `instanceNameMark`. One storage manager
  serves runtimes of one mode, and refuses a runtime of the other; one no
  runtime has declared a mode to runs this build's default
  (`namesInstancesByDefault()`), as a serving host's routed plane does. A
  client that opens sessions with no runtime, as the Topics client and
  `cf space invite` do, declares the mode a runtime given the deployment's
  settings would. An
  emulated storage manager's memory server takes the mode of the runtime it
  serves as its posture, a loopback server (`newLoopbackServer()`) given none
  takes the runtime's default, as a toolshed of the same build does, and the
  `StandaloneMemoryServer`s `cf test` and the serving memory servers start are
  given the mode their runtimes' flags resolve to. A `StandaloneMemoryServer`
  takes a posture only from its caller, and each memory server or client this
  repository's tests build is given the default. What remains is making the
  flag reachable on servers, a deployment turning its posture on, and the flip,
  which
  [`../plans/instance-names-on.md`](../plans/instance-names-on.md)
  sequences.
- **Status on 2026-11-02.** The transformer's off arm is held to `main`'s
  output by the golden fixtures and `pipeline-regressions.test.ts`, and both
  arms by `transform.test.ts`. That compiled code is never shared between the
  two modes is pinned by `runtime/runner/test/instance-naming-modes.test.ts`.
  So is the boundary between them: a runtime with naming off is refused a
  space a naming runtime wrote, whether it reopens, updates or starts a parent
  there, or loads compiled code from it, and a naming runtime that opens the
  parent afterwards finds each child where it bound it. A cold start with
  naming on of a parent a runtime with naming off set up carries the children
  over, since the two modes stamp the same setup record. Carry-over is pinned
  by
  `runtime/runner/test/instance-carry-over.test.ts`, and by the Home upgrade
  cases in `patterns/integration/home-interface-upgrade.test.ts`, which run
  with the flag on. The plumbing is pinned by
  `runtime/runner/test/experimental-options.test.ts` and
  `runtime/runner/test/deployment-meta.test.ts`.
- **Path to removal.** Once on everywhere, delete the runtime option, its env,
  authority and shell-source entries, `namesInstances()`,
  `TransformationOptions.instanceNames`, and the cache variant.

## Category 2: Contextual Flow Control enforcement rollout dials

Contextual Flow Control (CFC) is the label-propagation and egress-gating layer
that decides which writes and outbound requests are allowed based on the
confidentiality and integrity labels the values carry. It is being rolled out in
stages, and each stage has its own dial on `RuntimeOptions` in
[`runtime/runner/src/runtime.ts`](../../runtime/runner/src/runtime.ts). The
dial types live in
[`runtime/runner/src/cfc/types.ts`](../../runtime/runner/src/cfc/types.ts).

Unlike the Category 1 flags, most of these are not simple on/off booleans; they
are staged dials, usually `off` then `observe` (evaluate and emit diagnostics
but do not reject) then `enforce` (reject on a violation).

They are not wired to environment variables. Instead, the first-party posture is
set once in `coreOptions`, the shared core that every construction preset
composes, in
[`runtime/runner/src/runtime-presets.ts`](../../runtime/runner/src/runtime-presets.ts).
`coreOptions` pins seven CFC dials at the rungs the constructor also defaults
to, so a changed constructor default cannot silently relax a preset;
`cfcDecomposedEnvelopes`, `cfcPolicyRecords`, `cfcTrustConfig` and the ceiling
dials are left on their constructor defaults (`off` or none) there, with a
comment marking `coreOptions` as the one place to flip one when a first-party
rollout begins. So the place to advance a CFC rollout across the whole fleet is
that one function, not each call site. A few presets accept
per-environment overrides: `patternTest` and `unitTest` take a laxer
`cfcEnforcementMode`, and `browserWorker` and `remoteClient` take
host-controlled `cfcEnforcementMode` and `cfcFlowLabels` — the shell supplies
the former's from its initialization data, and cf-harness supplies the
latter's for its fabric session from `--fabric-cfc-enforcement-mode`
(the enforcing rungs: `enforce-explicit` or `enforce-strict`) and
`--fabric-cfc-flow-labels`, with `CF_HARNESS_FABRIC_CFC_ENFORCEMENT_MODE` and
`CF_HARNESS_FABRIC_CFC_FLOW_LABELS` as their environment defaults.
`remoteClient` takes a host-controlled `cfcWriteFloor` on top of those two,
which `PiecesController.initialize` forwards and the pattern multi-runtime
harness routes on to each worker runtime, per session or for the whole
harness. That dial is how a caller reaches the floor's `observe` rung, which
the named bundle below sets only to `enforce`.

One named bundle sits beside the per-dial rollout: every preset's `CoreParams`
accepts `cfcPosture: "max-enforcement"`, which spreads
`MAX_ENFORCEMENT_CFC_OPTIONS` (same file) over the core — flow labels
`persist`, write floor / policy evaluation / declared monotonicity /
label-metadata protection at `enforce`, trigger-read gating on, the §10.1
standard prompt-caveat policy as the deployment's `cfcPolicyRecords`, and
public-only confidentiality ceilings on the network-fetch sinks.

The bundle's sink decisions are total over the sink registry
(`MAX_ENFORCEMENT_SINK_GOVERNANCE`, from which `MAX_ENFORCEMENT_SINK_CEILINGS`
derives): every sink `KNOWN_SINKS` names carries either a ceiling or an
explicit ungated release with its reason, its owner, and the condition that
retires it, so a sink added to the inventory without a decision is a compile
error rather than a sink that quietly releases ungated. Two families are the
explicit ungated ones, and a sink with no ceiling gets no gate. The llm sinks:
llm-sink release is ungoverned under this posture — pending a boundary-scoped
admission mechanism, since an exact-match ceiling cannot admit the
source-varying material-risk caveats an llm sink exists to process. Building
that mechanism is planned in
[`docs/plans/cfc-llm-sink-admission.md`](../plans/cfc-llm-sink-admission.md).
And `sqliteQuery`, whose request is a read handed to the provider holding a
space's replicas, in this space or another: every space is served by an
attested runtime applying the same access rules, and the rows' labels decide
what each reader is shown. A
deployment that wants a confidentiality gate on sqlite reads declares a
ceiling for the sink, which the seam then applies.
The bundle names no enforcement mode, so a runtime taking it keeps the core's
`enforce-strict` pin, and it leaves `cfcDecomposedEnvelopes`,
`cfcContentAddressedLabels`, `cfcTrustConfig` and
`cfcPrefixProvenanceStats` alone. What it adds over the core pins is the
deployment configuration — the standard prompt-caveat policy records and the
per-sink confidentiality ceilings — plus `cfcDeclaredMonotonicity` at
`enforce`. It is opt-in per runtime, never a fleet
flip: cf-harness exposes it for its fabric session as `--fabric-cfc-posture`
(`CF_HARNESS_FABRIC_CFC_POSTURE`); toolshed publishes whatever CFC posture its
Runtime resolved on `/api/meta` (`lib/cfc-posture.ts`), so a deployment's
enforcement is readable rather than indistinguishable from the default. The
cf-harness console is the one surface that opts in by default — it exists to
show CFC working, so its fabric session takes the bundle unless
`--fabric-cfc-posture none` says otherwise, and it prints the posture it
resolved at startup.

Every surface that publishes a posture publishes the same record,
`cfcPostureReport` in `runtime/runner/src/cfc/posture-report.ts`: each dial's
resolved rung together with whether that rung decides anything and what it
decides on, the policy-snapshot digest, every known sink as a ceiling or an
explicit ungated release, and every published deviation as
`{what, owner, retirement}`. Three of those are load-bearing. An `observe` rung
carries `diagnosticOnly: true`, so `policyEvaluation: observe` cannot be read
as active enforcement. The sink list is total, so a sink's absence from a list
of ceilings can no longer read as coverage. And the record carries its own
`provenance`.

`provenance` is what keeps a prediction from reading as an attestation.
`cfcPostureReport(runtime)` reads a constructed Runtime's resolved fields and
stamps `resolved`; `projectedCfcPostureReport(options)` computes what a runtime
built with those options will resolve, before it exists, and stamps
`projected`. Those are the only two ways to build a record, so neither can be
mislabelled. Toolshed's `/api/meta` publishes `resolved`. The cf-harness
console and run state publish `projected`: the session's runtime is built
lazily on the first `run_pattern` and may never be built at all, and a host may
supply its own session factory, so what those surfaces know at the time they
publish is what the run expects to be at. A projection goes through the same
`presetCfcOptions` and `resolveCfcDials` the Runtime itself resolves from —
the same resolution, not a second statement of it — but the field says what it
is. `deno task cfc-audit --expected-posture` compares a published record
against a written-down profile, and fails a deployment that publishes a
projection; see the cf-harness README.

Every value that resolution returns is a rung of its own dial.
`resolveCfcDials` checks each stated value against the same table of rungs the
record's `decidesOn` is read from, and throws on one that is not among them,
naming the dial and its rungs. The two dials that are simply on or off take
`true` and `false` and nothing else.

A dial off its ladder has no rung to run on, and the record then disagrees with
the runtime. For a named-rung dial the guards around a gate test for
`!== "off"` and let the value through, while the gate itself tests for the one
enforcing rung and declines to act, so the dial runs as `observe` does while
the published record calls it enforcing. The two on-or-off dials part the other
way round: the gates read them for truthiness, while the record tests for
`true`, so a truthy value that is not `true` runs the gate while the record
says the gate is off. Resolving such a value to the default instead would hand
a deployment a posture it never stated, so the construction fails. That check
reaches every host, whether its dials come from a preset, a worker
initialization message, a command line, or the CFC section of a JSON manifest.

The interactive `cf-harness` and the `fuse` mount expose the enforcement mode
through `CF_CFC_MODE` for testing. Because these dials are keys of
`RuntimeOptions`, the exhaustive `RUNTIME_OPTION_KEYS` registry in the same file
makes adding a new one a compile error until it is classified across every
preset. The staging plan is tracked in the CFC design docs under
[`docs/specs/`](../specs/) (for example the S16 default-transition design and
the per-epic implementation notes).

### `cfcEnforcementMode`

- **Toggle via.** `RuntimeOptions.cfcEnforcementMode`, pinned for first-party
  processes in `coreOptions` (see the category note). The cf-harness and fuse
  read `CF_CFC_MODE` as an override, and cf-harness's fabric session names its
  own runtime's rung through `--fabric-cfc-enforcement-mode` /
  `CF_HARNESS_FABRIC_CFC_ENFORCEMENT_MODE`.
- **Added by.** Bernhard Seefeld, in "Implement runner commit-boundary" (#3263,
  2026-04-14).
- **Purpose.** The master strictness ladder for commit-boundary CFC enforcement.
  Values are `disabled`, `observe`, `enforce-explicit`, and `enforce-strict`, in
  increasing strictness. `disabled` runs no gates; `observe` emits audit
  diagnostics without rejecting; `enforce-explicit` rejects writes that violate
  explicit labels; `enforce-strict` also rejects violations that come from
  inferred taint.
- **Current default and planned end state.** The type-level default constant
  (`DEFAULT_CFC_ENFORCEMENT_MODE`) is `disabled` — that is the floor a
  transaction built without a runtime carries, which is a different question —
  while both the `Runtime` constructor and the shared `coreOptions` preset set
  `enforce-strict`, the top of the ladder. (The preset pins the same value the
  constructor would default to, so that a future change to the constructor
  default cannot silently relax first-party processes.) The content-addressed
  compilation cache is also gated on this being anything other than `disabled`.
  A host that needs a laxer rung states one; there is no further tightening to
  do.
- **Status on 2026-07-08.** Active. All four rungs of the ladder are
  implemented; the ladder itself is a permanent part of the system rather than a
  temporary flag.
- **Path to removal.** The dial is not planned for removal. What changes over
  time is the default rung; the `disabled` and `observe` rungs stay available
  for local development and diagnostics.

### `cfcFlowLabels`

- **Toggle via.** `RuntimeOptions.cfcFlowLabels`; per-environment through the
  `remoteClient` and `browserWorker` preset params (cf-harness's fabric
  session exposes the former as `--fabric-cfc-flow-labels` /
  `CF_HARNESS_FABRIC_CFC_FLOW_LABELS`).
- **Added by.** Bernhard Seefeld, in "S16 default transition — flow-label
  propagation" (#4011, 2026-06-10).
- **Purpose.** Controls flow-label propagation at the commit boundary. Values
  are `off`, `observe`, and `persist`. `observe` computes the conservative label
  join and emits diagnostics but writes nothing; `persist` writes the derived
  label components onto value write targets, except where the target's declared
  store policy already carries every clause the join would state there and the
  component adds no integrity of its own — such an entry changes no label a
  reader resolves, so the persist seam drops it. A transaction the runtime
  attributes to an implementation carries derivation provenance in its
  integrity, which no store policy states, so its value entries are kept and a
  labeled collection an attributed writer maintains still grows per element.
  Propagation runs only when the enforcement mode is at least `observe`; it
  derives and stores labels but never rejects on its own.
- **Current default and planned end state.** `persist` by default, which is
  where the dial rests: the downstream egress gates it waited on — the render
  ceiling, the sink ceilings, and the LLM path — are online. A deployment that
  wants diagnostics without writes states `observe`.
- **Status on 2026-09-17.** Implemented and rolled out; the core
  propagation work is done and the dial rests at `persist`.
- **Path to removal.** Flow-label propagation is load-bearing for the S16 audit
  transition, so the dial is not expected to be removed; it will settle on
  `persist` as its steady state.

### `cfcWriteFloor`

- **Toggle via.** `RuntimeOptions.cfcWriteFloor`; per-environment through the
  `remoteClient` preset param, which `PiecesController.initialize` accepts and
  forwards. The pattern multi-runtime harness routes it on to each worker
  runtime, per session or for the whole harness, so an integration test can
  drive real patterns against an enforcing floor.
- **Added by.** Bernhard Seefeld, in "write-side requiredIntegrity floor (Epic
  D3, SC-18)" (#4479, 2026-07-02).
- **Purpose.** A write-side minimum-integrity check. Values are `off`,
  `observe`, and `enforce`. `observe` evaluates the floor and emits diagnostics;
  `enforce` records a rejection reason when a write's integrity falls below the
  floor. The floor tests the integrity of the written value, not of the reads
  that produced it.
- **Current default and planned end state.** `enforce` by default, which is
  where the dial rests. A deployment that wants the floor measured rather than
  applied states `observe`.
- **Status on 2026-09-17.** Implemented and rolled out.
- **Path to removal.** Once integrity propagation is complete and the floor is
  proven safe, the check could fold into the base enforcement ladder and the
  separate dial could be retired.

### `cfcTriggerReadGating`

- **Toggle via.** `RuntimeOptions.cfcTriggerReadGating` (a plain boolean).
- **Added by.** Bernhard Seefeld, in "trigger-read gating on the enforcement
  side (Epic H5, SC-3)" (#4488, 2026-07-02).
- **Purpose.** Closes a residual side channel where a reactive rerun is
  triggered by an invalidating write. When on, the addresses whose invalidating
  writes scheduled the rerun join the consumed-read set that the egress ceiling
  and the input-requirement gates quantify over, so the rerun cannot leak
  information through the mere fact that it was triggered. It fails closed and
  costs extra metadata resolution per commit prepare.
- **Current default and planned end state.** `true` by default, which is where
  the dial rests; the per-commit metadata resolution it costs is paid.
- **Status on 2026-09-17.** Implemented and rolled out.
- **Path to removal.** Once the cost is acceptable (or metadata caching removes
  it), the default could flip to `true` and the gating could become
  unconditional, retiring the dial.

### `cfcDecomposedEnvelopes`

- **Toggle via.** `RuntimeOptions.cfcDecomposedEnvelopes` (a plain boolean).
- **Added by.** Robin McCollum, in the CFC envelope → cid-system convergence
  (CT-2062, 2026-08-22; PR #6199 rung 3).
- **Purpose.** When on, the envelope persist path stores the DECOMPOSED
  spelling: the metadata's `schemaHash` names a root document whose
  `$defs` members are separate content-addressed documents, shared with
  the link-schema document family and elided once the space's server
  confirms them. Off preserves the merged schema's interned spelling —
  which may itself carry references a reference-form declared schema
  left, or ones the confidential merge minted, as the same section notes.
  Reading is
  the same either way — every `$ref: cid:` member a stored root carries
  resolves (space-first, content-verified, with the hash-verified realm
  registry supplying what the space does not hold) or the envelope is
  unreadable (fail closed) — and the storage commit boundary validates the whole
  closure at write time. Delivery to remote readers rides the
  result-assembly guarantee: a delivered schema document's own refs join
  the delivered set and watch set
  (`docs/specs/content-addressed-schemas.md`), so the traversal's cfc
  seam only ever needs the root.
- **Current default and planned end state.** `false` by default. The
  target is `true`; inline envelopes remain readable indefinitely.
- **Status on 2026-08-22.** Implemented, off by default. The flip is
  gated on deployment reach, not on code here: a runner that predates
  reference resolution walks a decomposed root's `$ref: cid:` members as
  inert schema content and silently under-labels, so every deployed
  reader must resolve (or fail closed) before decomposed writes become
  the default. Reference-form declared schemas already leave
  reference-carrying roots behind in narrower cases, which is what bounds
  how old a reader can be either way.
- **Path to removal.** Once the default flips, the dial retires and the
  decomposed spelling becomes the only one the persist path emits.

### `cfcContentAddressedLabels`

- **Toggle via.** `RuntimeOptions.cfcContentAddressedLabels` (a plain
  boolean).
- **Added by.** Bernhard Seefeld, in "content-addressed CFC labels"
  (2026-09-15).
- **Purpose.** When on, the envelope persist path stores version-2
  envelopes: each `labelMap` entry keeps its `path`, `origin`, and
  `observes` inline and holds its `label` as a reference to a
  content-addressed label document whenever the label's canonical JSON
  exceeds the inline limit, so every envelope carrying the same label
  shares one document per space
  (`docs/specs/content-addressed-cfc-labels.md`). Off stores version 1,
  every label inline. Reading resolves a stored envelope of version 1, 2
  or 3 to the same metadata, space-first with content verification and the
  realm's label registry supplying what the space does not hold, and fails
  closed on a reference nothing backs; the storage commit boundary refuses
  a commit whose envelope references a label document it neither includes
  nor the space stores. With the flag on, a stored version-1 envelope is
  rewritten in version 2 on its next persist even when its labels are
  unchanged, which is how a store migrates without a data migration; with
  it off, a stored version 2 is left as it is. A stored version-3 envelope
  (`docs/specs/cfc-stored-envelope.md`, "The tree form") is left as it is
  under either setting. A stored envelope is left as it is only by a write
  that derives the same schema and labels and does not add
  `stampPlacement: "committed"` to it: a write that changes either, or adds
  that member, writes the envelope in the version this flag and
  [`cfcLabelTableEnvelopes`](#cfclabeltableenvelopes) select.
- **Current default and planned end state.** `true` by default
  (`RUNTIME_CFC_DIAL_DEFAULTS` in `runtime/runner/src/cfc/posture-report.ts`;
  no preset pins it). A transaction no runtime configured keeps the version-1
  floor. Version-1 envelopes remain readable indefinitely.
- **Status on 2026-12-09.** Implemented, on by default. Every reader in the
  tree interprets versions 2 and 3: the runner's metadata reader, the memory
  engine's commit and anchor readers, cf-harness's space-label reader, and
  `cf inspect`. A reader built before 2026-09-15 fails closed on a version-2
  envelope and has no setting that changes that, so while one shares a
  space with a newer build, the newer build's writers are what must write
  version 1. No preset or serving factory takes the dial: a first-party
  deployment does that by building with
  `RUNTIME_CFC_DIAL_DEFAULTS.cfcContentAddressedLabels` set back to
  `false`, and a host that constructs its own `Runtime` passes
  `cfcContentAddressedLabels: false`.
- **Path to removal.** Once the default has soaked, the dial retires and
  the persist path no longer writes version 1. It then writes version 2, or
  version 3 where [`cfcLabelTableEnvelopes`](#cfclabeltableenvelopes) is on
  or has itself been removed.

### `cfcPolicyEvaluation`

- **Toggle via.** `RuntimeOptions.cfcPolicyEvaluation`.
- **Added by.** Bernhard Seefeld, in "boundary policy evaluation dial + coherent
  requiredIntegrity matcher (Epic B, stage B5)" (#4566, 2026-07-07).
- **Purpose.** Controls exchange-rule policy evaluation. Values are `off`,
  `observe`, and `enforce`. `off` decides gates on the raw labels,
  byte-identical to before the dial existed; `observe` evaluates the gated
  labels to a fixpoint and emits diagnostics while still deciding on the
  un-rewritten label; `enforce` decides on the rewritten label and fails closed
  when the evaluation runs out of fuel. The dial governs the commit and sink
  gates; the display boundary evaluates whenever `cfcRenderCeiling` is on, as
  its own switch.
- **Current default and planned end state.** `enforce` by default, which is
  where the dial rests.
- **Status on 2026-09-17.** Implemented and rolled out.
- **Path to removal.** Once policy evaluation is the norm, the dial could settle
  on `enforce` and be retired.

### `cfcDeclaredMonotonicity`

- **Toggle via.** `RuntimeOptions.cfcDeclaredMonotonicity`.
- **Added by.** Bernhard Seefeld, in "declared-component monotonicity gate (WP5,
  spec §8.12.1/§8.12.8)" (#4647, 2026-07-09).
- **Purpose.** Guards the one point where a persisted path's declared
  (store-policy) label component can change — the schema-walk re-mint at the
  commit boundary — with §8.12.1's `canUpdateStoreLabel` rule: confidentiality
  may only add clauses or remove alternatives, and the declared integrity claim
  may only remove atoms. Values are `off`, `observe`, and `enforce`. `observe`
  emits a structured diagnostic on a non-monotone re-mint while persisting
  today's bytes; `enforce` records a fail-closed prepare reason (rejecting the
  commit under the enforcing enforcement modes). The gate governs only the
  `declared` component; derived/link/structure components keep their §8.12.8
  replace disciplines. The per-transaction privileged widening exemption
  (`setCfcDeclaredWideningExemption`, trusted-builtin only) is the seam for the
  future §8.12.7 route 2b declassification event.
- **Current default and planned end state.** `observe` by default. The target
  is `enforce` after soak — the route 2b rewrite event must not ship before
  this gate is enforced
  (`docs/specs/cfc-persisted-declassification.md` §4–§5).
- **Status on 2026-09-17.** Implemented, observing.
- **Path to removal.** Not planned for removal: monotonicity is a permanent
  store invariant. Once `enforce` has soaked, the dial could settle there and
  the `off`/`observe` rungs remain for diagnostics, mirroring the enforcement
  ladder.

### `cfcPrefixProvenanceStats`

- **Toggle via.** `RuntimeOptions.cfcPrefixProvenanceStats` (a plain boolean),
  not env-wired. The presets do not pin it: like every CFC dial except the
  enforcement mode, it is left out of the shared `coreOptions` and rides the
  `Runtime` constructor default of `false` until a deployment sets it. The
  preset classification table marks it `core-default (off)`.
- **Added by.** Bernhard Seefeld, in "D4 write-prefix precision counters
  (value-level provenance stage 0, SC-24)" (#4623, 2026-07-09).
- **Purpose.** Measurement only, and the one dial here that does not affect
  enforcement. When on, each prepared transaction that has at least one
  protected write records per-prepare precision counters into `getCfcStats()`:
  gated-read counts per protected write (prefix versus transaction-global),
  bound-source classifications, and S7-exemption fires. Enforcement decisions
  are byte-identical whether it is on or off. It exists to gather the "measure
  before building" data described in
  [`docs/specs/cfc-value-level-provenance.md`](../specs/cfc-value-level-provenance.md)
  §6, which the project needs before deciding whether to build the larger
  value-level provenance narrowing (its "T1").
- **Current default and planned end state.** `false` by default; off skips all
  measurement for a single presence check. There is no plan to graduate it to on
  across the fleet — it is a diagnostic that a deployment turns on to collect
  precision data.
- **Status on 2026-07-09.** Implemented, off by default. Covered by
  `runtime/runner/test/cfc-prefix-provenance-stats.test.ts`.
- **Path to removal.** Once the Stage 0 measurement has informed the
  value-level-provenance decision (build the narrowing, or not — the entry
  criteria are deliberately unscheduled in the spec's §8), the counters either
  fold into that feature or are removed. Because enforcement is unaffected,
  retiring it is low-risk.

### `cfcLabelMetadataProtection`

- **Toggle via.** `RuntimeOptions.cfcLabelMetadataProtection`.
- **Added by.** Bernhard Seefeld, in "inv-12 stage 1 — cross-space
  label-metadata representation transform" (#4638, 2026-07-09).
- **Purpose.** Applies the invariant-12 representation classes at the
  cross-space persist seam: source-bearing atom fields of label entries whose
  observations originate outside the destination space are persisted as
  `{digestOf: …}` commitment forms (or verbatim where the classification table
  says `public`), identically at the `["cfc"]` envelope and the sigil-carried
  label views, so a destination space's replicas stop disclosing source-space
  principal identities (`Caveat.source`, clause DIDs, `LinkReference`
  addresses). Values are `off`, `observe`, and `enforce`: `observe` computes the
  transformed form and emits a structured divergence diagnostic while persisting
  today's bytes (the rollout metric); `enforce` persists the transformed form.
  Enforcement matching is commitment-aware in both directions (read gating
  digests the candidate; exchange patterns digest-match concrete values and
  refuse to bind variables over committed fields). Same-space-only labels always
  persist verbatim.
- **Current default and planned end state.** `enforce` by default, which is
  where the dial rests
  (`docs/specs/cfc-label-metadata-confidentiality.md` §5, SC-25).
- **Status on 2026-09-17.** Implemented and rolled out.
- **Path to removal.** Not planned for removal: the representation rule is a
  permanent inv-12 obligation; once `enforce` soaks the dial settles there with
  the lower rungs kept for diagnostics, like the other CFC ladders.

> The related `RuntimeOptions` fields `cfcSinkMaxConfidentiality`,
> `cfcReadMaxConfidentiality` (with `cfcReadOnExceed`), `cfcPolicyRecords`, and
> `cfcTrustConfig` are CFC _configuration inputs_ (the policy records, per-sink
> ceilings, the runtime-wide `db.query` read ceiling, and trust statements the
> dials evaluate against), not on/off rollout dials, so they are not tracked as
> flags here. They are validated and frozen at `Runtime` construction.

---

## Category 3: Storage and memory-protocol capability flags

### `viewScopedReplicationV1`

- **Added by:** Bernhard Seefeld, 2026-09-09.
- **Toggle and default:** a Memory hello capability, advertised when server
  execution is configured on. An absent field means unsupported. This is
  negotiation, not permission to enable the feature on a client; the runtime
  flags above separately select that client's behavior.
- **Gates:** session-owned renderer interests, delivery-only support selections,
  and view eligibility manifests applied with their supplying document frames.
  Ordinary graph watches remain independently owned.
- **End state and removal:** retain backward-compatible negotiation while
  deployments may contain clients or servers without the protocol. Remove the
  capability only as part of a protocol version that requires view support.
- **Status (2026-09-09):** optional; the runtime feature remains off by default.


### `connectionAuth`

- **Added by:** Bernhard Seefeld, 2026-09-29.
- **Toggle and default:** a Memory hello capability, advertised by a server
  whose host verifies `connection.auth` (`Server` option
  `authorizeConnection`). Toolshed configures it under
  [`sharedMemoryConnection`](#sharedmemoryconnection); the standalone server
  takes a `connectionAuth` option. An absent field means unsupported.
- **Gates:** `connection.auth`, `connection.challenge`, `connection.release`,
  and a `session.open` that names an authenticated principal in place of
  carrying a signature
  ([`04-protocol.md`](../specs/memory-v2/04-protocol.md), section 4.5.1).
- **End state and removal:** retain the negotiation while deployments may
  contain clients that sign each `session.open`. Remove the capability as
  part of a protocol version that requires connection authentication.
- **Status (2026-09-29):** optional. Toolshed advertises it exactly when
  `sharedMemoryConnection` is on; the standalone server advertises it when
  started with `connectionAuth: true`, whatever the flag says.

### `sessionOpenProofs`

- **Added by:** Robin McCollum, 2026-10-26.
- **Toggle and default:** a Memory hello capability, advertised by a server
  whose access-list policy admits delegations (`Server` option
  `acl.delegations`, on unless set `false`). Toolshed sets it from
  `MEMORY_ACL_DELEGATIONS`, which takes `true`, `1`, `false` or `0` and
  nothing else, on when unset; the standalone server takes it in its `acl`
  option. An absent field in a hello means
  unsupported, and such a server refuses every chain.
- **Gates:** a `session.open` presenting a UCAN proof chain in
  `authorization.proofs`, named by `invocation.prf` on a signed open
  ([`04-protocol.md`](../specs/memory-v2/04-protocol.md), section 4.5.1,
  "Proof chains"). The server verifies the chain and resolves the session's
  capability from the access list's grant to the chain's root issuer, while
  the session's principal stays the key that opened it. The design is
  [`profile-delegation.md`](../specs/profile-delegation.md).
- **End state and removal:** retain the negotiation while deployments may
  contain servers that admit no chain. Remove the capability as part of a
  protocol version that requires it.
- **Status (2026-10-27):** implemented end to end and on by default. A
  profile space is created owning itself, Home records the delegation its
  key issued to the user, a runtime loads those at startup and presents the
  chain when it opens a profile space, and it refuses a server that does
  not advertise the capability rather than open under its own grant. A
  deployment must therefore admit chains before any self-owned profile is
  created on it: with the flag off, such a profile's owner cannot open it.

### `conflictAdmissionMode`

- **Toggle via.** `CF_CONFLICT_ADMISSION` environment variable (read directly in
  the storage layer, not through the toolshed environment schema), or
  `setConflictAdmissionMode()` in
  [`runtime/runner/src/storage/v2.ts`](../../runtime/runner/src/storage/v2.ts).
  The legacy `setConflictAdmissionEnabled(true|false)` wrapper maps `true` to
  `preempt` and `false` to `off`.
- **Added by.** William Kelly, in "gate conflict retries on caught-up local seq"
  (#4237, 2026-06-22).
- **Purpose.** Chooses what the client does with a new commit whose reads land
  on an identifier that is still catching up after an earlier conflict. Values
  are `off` and `preempt`. `preempt` assumes the commit will conflict and
  reverts and re-runs it locally without sending.
- **Removed value: `hold`.** A precise mode also existed: wait for the catch-up,
  re-run the server's precondition check locally against the now-current
  confirmed sequence numbers, revert only the genuinely stale commits, and send
  the rest. It was removed CT-1925 (PR #5110 review): `hold` let an earlier
  read-bearing commit sit at the admission gate while a later, independent blind
  commit proceeded straight to `session.transact`, violating the
  increasing-`localSeq` send order `docs/specs/memory-v2/04-protocol.md` §3.9
  requires per session (reproduced same-session admission order `[1, 3, 2]`
  against the real engine). It was also the reachability story for a real
  soundness hole in CT-1910's own-session exclusion before that landed as
  predecessor-only (soundness-neutral regardless of send order) — so by the time
  of removal `hold` was soundness-neutral but still protocol-violating, and
  every future §3.9-reliant design (e.g. CT-1910 phase-2 inference, which leans
  on FIFO arrival) would otherwise have had to re-discover the hazard. It had
  also never shown a measured win: neutral on lunch-poll (safe but no win,
  because the staleness is only knowable on the server, not locally).
- **What feeds it changed.** The stale floors `preempt` reads are recorded from
  server conflict verdicts, so they only cover commits that were actually sent.
  A commit refused before the wire for naming an already-rejected optimistic
  layer records none. That removes a population of floors that used to exist: a
  "pending dependency not resolved" verdict says nothing about the versions of
  the identifiers the commit read or wrote, so the floor it recorded was
  spurious and pre-empted commits on evidence it did not have. Anyone
  re-measuring `preempt` is measuring against a smaller and more accurate set of
  floors than the numbers below were taken on.
- **Current default and planned end state.** `off` by default. `preempt` was
  measured net-negative on the lunch-poll workload (it pre-empted commits that
  would have succeeded). The code comment warns not to enable it without
  re-measuring on the target workload.
- **Status on 2026-07-31.** Implemented, off by default. It is a tuning dial
  that has not shown a win on the workloads measured so far.
- **Path to removal.** Either it finds a workload where `preempt` pays off and
  graduates into a documented tuning knob, or it is removed once the underlying
  conflict-retry behavior is settled and the experiment is closed.

### `ownWriteEcho`

- **Toggle via.** `setOwnWriteEchoConfig()` in
  [`runtime/memory/v2.ts`](../../runtime/memory/v2.ts). Server-side only; not
  a hello capability — every client generation handles the echoed frames, so
  there is nothing to negotiate.
- **Added by.** Robin McCollum, for CT-1965.
- **Purpose.** A sync frame includes a doc unless the writing session provably
  holds it: an own accepted `patch`-produced head rides the covering frame as
  the full post-apply document (merged state the writer cannot extrapolate),
  while own `set`- and `delete`-produced heads stay elided. An own `patch`
  head is elided as well where the server can show the session holds the
  revision its patches were applied over, since the session's replay of the
  patches it sent then yields the head; section 4.11.2 of
  [the memory protocol](../specs/memory-v2/04-protocol.md) states the
  conditions. Off restores full echo suppression — the pre-CT-1965 behavior,
  where promotion extrapolates every own write from the client's own ops.
- **Current default and planned end state.** On by default. The switch exists as
  an operational backstop while the echo field-soaks.
- **Status on 2026-08-08.** Implemented and on by default.
- **Path to removal.** After the echo has soaked in production, delete the
  config trio and the suppression branch it re-enables.

### `syncSchemaTableV2`

- **Toggle via.** `setSyncSchemaTableConfig()` in
  [`runtime/memory/v2.ts`](../../runtime/memory/v2.ts). It is advertised as a
  capability in the memory `hello` handshake and negotiated per connection, so a
  peer only receives the compact form if it advertises support.
- **Added by.** Ben Follington, in "intern schemas in sync frames" (#4292).
- **Purpose.** A wire-size optimization: it packs the schemas in a sync payload
  into a hash-keyed, frame-local schema table instead of repeating them inline.
  It changes only the size of the payload, not its meaning. Peers that do not
  advertise the capability keep receiving the historical fully-expanded
  `SessionSync` shape.
- **Interaction with `contentAddressedSchemas`.** The two mechanisms
  compose (see that flag's entry): the table encoder skips
  reference-only positions, so it compresses exactly the stored links
  that still carry inline schemas and approaches a no-op as
  reference-bearing links take over. Runtime construction leaves the
  table's negotiation untouched.
- **Current default and planned end state.** On by default, everywhere;
  negotiated, so it degrades safely against older peers. The end state is
  to retire the negotiation and the expanded form once every peer AND the
  stored stock speak the compact form — the content-addressed-schemas
  spec's Phase 3 covers the link-position half of that retirement, and it
  is gated on stored data (reference-bearing links dominating), not on
  the flag: inline stock outlives every flag flip, and delivering it
  uncompressed pushes a large space's sync past Deno's 64 MiB inbound
  websocket frame cap (#6319).
- **Status on 2026-08-25.** Implemented; on by default everywhere.
- **Path to removal.** Confirm no peer still needs the expanded payload, then
  delete the negotiation and the expanded-form encoder and always send the
  compact form.

### `syncCidReferencesV1`

- **Toggle via.** One switch on each side, and references flow only on a
  connection where both are on:
  - **Server:** the memory `Server`'s `syncCidReferences` option, which
    toolshed sets from `MEMORY_SYNC_CID_REFERENCES` (on unless `false` or
    `0`; any other spelling refuses startup). A server advertises the
    capability unless it is turned off.
  - **Client:** the runtime's `syncCidReferences` experimental option, from
    `RuntimeOptions.experimental` (how a host that constructs a runtime sets
    it), `EXPERIMENTAL_SYNC_CID_REFERENCES` (a process that reads env, and
    the shell's build define of the same name), or, in the labs shell, the
    per-profile `localStorage` key `syncCidReferences` set to `"true"` (how a
    host loading a release shell in a WebView sets it, or
    `commonfabric.syncCidReferences(true)` from the console; next runtime).
    The runtime hands it to its memory connections
    (`ConnectOptions.syncCidReferences`), whose `hello` then advertises the
    capability. It is client-authoritative, so a client never adopts it from
    a deployment
    ([host embedding](../features/host-embedding.md), seam 13).
- **Purpose.** A schema document's bytes are the same in every space that
  stores it, so a client reading many spaces built from one pattern receives
  the same closure from each. On a connection where both sides are on, a server
  names a `cid:` schema document its registry holds by id and seq alone, unless
  the schema names a principal (a DID anywhere in its closure), which keeps its
  body. The client
  takes the body from its own registry, and fetches what a frame lacks with one
  `graph.query` for all of it, sharing a fetch already in flight from the same
  host: any space's on a direct connection, the same space's on a routed one. A
  schema that names a principal is always fetched from the space that named it
  ("Delivery by reference" in
  [`content-addressed-schemas.md`](../specs/content-addressed-schemas.md)).
  Measured on a FabriChat fixture, a narrow read of 5 rooms' roots received
  52% fewer bytes, and at 20 rooms the reader's heap grew a third less per room.
- **The trade it measures.** A frame naming a body its client lacks waits one
  round trip for it, and the session's later frames wait behind it. The option
  stays an option until a measurement says whether the bandwidth saved
  outweighs that.
- **Current default and planned end state.** Servers advertise it by default;
  clients do not, so nothing changes for a client until its runtime or host
  opts in. A deployment turns it off with `MEMORY_SYNC_CID_REFERENCES=false`,
  which delivers every client every body whatever it advertises. The end state
  is to graduate it, with clients on by default, or to remove it, on that
  measurement.
- **Status on 2026-11-11.** Implemented; servers on, clients off by default.
- **Path to removal.** Graduating: advertise the capability unconditionally on
  both sides and delete the server option, the toolshed setting and the client
  option. Removing: delete the reference rewrite, the client's resolution and
  fetch, the capability and the three settings.

### `messageCompressionV1`

- **Toggle via.** `setMessageCompressionConfig()` in
  [`runtime/memory/v2.ts`](../../runtime/memory/v2.ts). It is advertised as a
  capability in the memory `hello` handshake and enabled only when both peers
  advertise it and the transport supports compression streams.
- **Added by.** PR #6474, "compress memory WebSocket messages."
- **Purpose.** Compresses eligible memory messages into versioned binary
  WebSocket frames whose fixed header is followed directly by gzip bytes. Small
  and incompressible messages remain ordinary text frames. This raises the
  effective logical-message ceiling above Deno's 64 MiB frame limit when the
  compressed frame remains below that limit.
- **Current default and planned end state.** On by default. An explicit `false`
  is the programmatic rollback override: both clients and servers omit the
  capability and keep every frame textual. Remove the switch after the binary
  path and known relays have field-soaked; keep compression itself always on.
- **Status on 2026-08-28.** Implemented and on by default, negotiated per
  connection, with an explicit rollback override.
- **Path to removal.** Confirm all deployed peers and relays preserve binary
  WebSocket frames, then delete the config trio and advertise the capability
  unconditionally.

> These neighbors in the same handshake are related but are not
> runtime-toggleable experimental flags:
>
> - **`sqliteCommitRowLabelEval`** is a build-inherent capability, hardwired to
>   `true`, advertising that this build's engine evaluates row-label rules at
>   commit time. It is not configuration: an older server that lacks the
>   capability advertises it absent (parsed as `false`), and a newer runner then
>   keeps its write gate failing closed. It was added by Bernhard Seefeld in
>   "server-side commit-time row-label re-derivation (Epic E4, Phase 3.c)"
>   (#4552). It is permanent.
> - **`verdictCatchUpMarkers`** is a build-inherent capability, hardwired to
>   `true`, advertising that the server stages a `caughtUpLocalSeq` catch-up
>   obligation for every accept and conflict rejection, delivered on the batched
>   fan-out (CT-1927; `04-protocol.md` §4.11.2). It is not configuration: the
>   CLIENT keys verdict parking on it — an accepted commit's promotion waits for
>   the marker only when the server advertises the capability AND a sync
>   consumer is live; against an older server (or with no watch view) verdicts
>   apply immediately, the historical behavior. Added by Robin McCollum
>   (CT-1927). It is permanent.
> - **`pendingReadStacks`** is a build-inherent capability, hardwired to `true`,
>   advertising that this build's engine resolves array-`localSeq` pending reads
>   (the full-stack dependency sets of CT-1872 1c; `resolvePendingReads` in
>   [`runtime/memory/v2/engine.ts`](../../runtime/memory/v2/engine.ts)). It is
>   not configuration: against a server that advertises it absent, the client
>   scalarizes each dependency array to its top-of-stack element before sending
>   (`scalarizePendingReadStacks` in
>   [`runtime/runner/src/storage/v2.ts`](../../runtime/runner/src/storage/v2.ts)),
>   and HOLDS the send until every omitted lower dependency has settled — a
>   dropped one dooms the commit locally before it reaches the wire; once all
>   are accepted the scalar shape is sound. (Sending while an omitted dependency
>   is unsettled would let the old server durably accept a commit the client
>   cascade-rejects — a split-brain where the caller sees a conflict for a write
>   that landed.) Scheduler observations degrade instead of holding: a
>   multi-layer observation is dropped client-side (flag-off semantics), so the
>   flush that semantic commits await never waits on verdicts. Added on CT-1872
>   (PR #4606). Path to removal: retire the scalarization fallback once every
>   server in the fleet advertises the capability; the flag itself then reads as
>   permanent documentation of the wire shape. (The CT-1910 basis repair —
>   `basisSeq` on pending reads, scanned with own-session exclusion — landed
>   WITHOUT a capability of its own: servers ignore unknown read fields, so
>   clients attach it unconditionally and older servers keep the legacy
>   max-dependency basis. CT-1910's remaining scope, server-inferred
>   dependencies, stays a follow-on protocol step.)
> - **`entityIdListing`** is a build-inherent capability, hardwired to `true`.
>   It advertises that the memory server can list live space-scoped entity
>   identifiers without returning stored values. Older servers omit it, which
>   parses as `false`. It is permanent.
> - **`entityIdPagination`** is a build-inherent capability, hardwired to
>   `true`. It advertises snapshot-checked, server-capped pages for
>   `entity-id.list`. Older servers return the historical complete response. It
>   is permanent.
> - **`entityIdLookup`** is a build-inherent capability, hardwired to `true`. It
>   advertises identifier-only `entity-id.exists` point lookup. Older servers
>   omit it, which parses as `false`. It is permanent.
> - **`presenceV1`** is a build-inherent capability, hardwired to `true`. It
>   advertises that the server relays ephemeral presence rooms — the
>   `presence.*` commands and `presence/*` pushes of the memory protocol
>   chapter's section 4.13 — over the memory connection. Older servers omit
>   it, which parses as `false`, and a client then reports presence as
>   unavailable rather than sending a message the server would refuse. It is
>   permanent.
> - **`sessionReportV1`** is a build-inherent capability, hardwired to `true`.
>   It advertises that the server records the diagnostics a client reports
>   about its own session — the `session.report` command of the memory
>   protocol chapter's section 4.14 — and shows them on the health route.
>   Older servers omit it, which parses as `false`, and a client then keeps its
>   reports to itself rather than sending a message the server would refuse.
>   It is permanent.
> - **`patternLifecycle`** is a configuration-derived capability, neither an
>   experimental toggle nor build-inherent. A memory server advertises it
>   exactly while its host has installed a lifecycle handler with
>   `Server.setPatternLifecycleHandler()`, which toolshed does while it runs
>   the serving loop ([`serverExecution`](#serverexecution) on). It advertises
>   the `pattern.lifecycle` request of the memory protocol chapter's section
>   4.3.10, which runs a pattern-lifecycle verb on the space's memory session
>   ([`server-pattern-lifecycle.md`](../features/server-pattern-lifecycle.md)).
>   Only the server advertises it; a client reads it from `hello.ok` and never
>   offers it. A server that omits it parses as `false`, and the client then
>   refuses a verb with `lifecycle-unsupported` before sending it. It is
>   permanent.
> - **`spaceInvites`** is a configuration-derived capability, neither an
>   experimental toggle nor build-inherent. A memory server advertises it
>   exactly when it was given `inviteHost`, the public origin its invitation
>   links name; toolshed passes `normalizeInviteHost(API_URL)`. It advertises
>   the `space.invite` request of the memory protocol chapter's section
>   4.3.11, which administers a space's invitations on the space's memory
>   session. Only the server advertises it; a client reads it from `hello.ok`
>   and never offers it. A server that omits it parses as `false`, and
>   `SpaceInviteClient` then sends administration over HTTP. It is permanent.
> - **`spaceInvitesRevision`** is a build-inherent capability, hardwired to
>   `true`. It advertises that the server's invitation service moves a space's
>   invitation ledger revision document, `of:space-invites-revision`, on the
>   space's default branch with every change to the ledger, and tells its own
>   sessions on the space of the move (the memory protocol chapter's section
>   4.1.1). It does not depend on `inviteHost`, since the ledger also changes
>   through the host's HTTP routes. Only the server advertises it; a client
>   reads it from `hello.ok` on the connection its session is on, for a
>   session on the default branch (`ISpaceReplica.invitesRevisionWatchable()`),
>   and never offers it. Older servers omit it, which parses as `false`, and a
>   client then reads the ledger again itself to learn of a change it did not
>   make. It is permanent.
> - **`servedRequests`** is a configuration-derived capability, neither an
>   experimental toggle nor build-inherent. A memory server advertises it
>   exactly while its host has installed a served-request handler through
>   `Server.setServedRequestHandler()`, which toolshed does while it runs the
>   serving loop ([`serverExecution`](#serverexecution) on). It advertises the
>   `served` request of the memory protocol chapter's section 4.3.12, which
>   delivers a crossing from another process's serving host to the space's
>   owner
>   ([`SERVER_EXECUTION_OWNER_ROUTING`](#server_execution_owner_routing)).
>   Only the server advertises it; a client reads it from `hello.ok` and never
>   offers it. A server that omits it parses as `false`, and a host then keeps
>   the crossing for a later attempt. It is permanent.
> - **`watchRemoveV1`** is a build-inherent capability, hardwired to `true`.
>   It advertises `session.watch.remove`, which removes watches by id and
>   answers with only what changed (the memory protocol chapter's section
>   4.3.9). Only the server advertises it; a client reads it from `hello.ok`
>   and never offers it. Older servers omit it, which parses as `false`, and a
>   client then removes a watch by replacing the session's watch set, and
>   keeps the watches of documents nothing reads rather than releasing them.
>   It is permanent.
> - **`syncPartsV1`** is a build-inherent capability, hardwired to `true` on
>   both peers. A client advertising it handles a session sync sent as
>   several messages as the one sync they divide (the memory protocol
>   chapter's section 4.2.3), and a server splits a sync for such a client on
>   a connection whose transport bounds its messages: the routed host splits a
>   sync past the routed frame cap or the bytes a message may take (16 MiB
>   expanded when compressed, 8 MiB as text), in parts of 1 MiB. The
>   toolshed's direct memory socket splits a sync larger than the largest
>   message it still sends compressed (256 MiB), or one too long for the
>   JavaScript engine to encode whole. Such a sync goes in parts of at most
>   32 MiB, and an entry larger than 32 MiB goes alone, in a part of its own
>   (`MEMORY_SOCKET_SYNC_PARTS`). A peer that omits it parses as `false` and
>   is sent every sync whole. It is permanent.
> - **`watchSetPartsV1`** is a build-inherent capability, hardwired to
>   `true`. It advertises that the server applies a `session.watch.set` staged
>   in parts as one set (the memory protocol chapter's section 4.3.5). Only
>   the server advertises it; a client reads it from `hello.ok` and never
>   offers it. A client stages a set whose encoding exceeds its connection's
>   bounds: on a routed connection the 4 MiB a request may take or the frame
>   cap, in parts of 1 MiB; on a direct one the server's limit on the slots of
>   a client message. Older
>   servers omit it, which parses as `false`, and a client then sends every
>   set whole. It is permanent.
> - **`admissionNotice`** is a build-inherent capability, hardwired to `true`
>   on both peers. It advertises the `session/admissible` push of the memory
>   protocol chapter's section 4.2.2: a server tells a connection it refused a
>   space once an access-list change admits the refused principal, and the
>   runner's storage manager retries that space on being told. Either peer
>   omitting it, which parses as `false`, leaves the connection without the
>   notice, and a refused client then learns of a grant only by asking again.
> - **`elidedVerdicts`** is a build-inherent capability, hardwired to `true`
>   on both peers. It advertises that the runner's replica promotes a pending
>   layer whose accept the verdict reports as elided to the document its
>   transaction computed rather than folding its operations over the
>   confirmed base, which lets the memory server accept a stale positional
>   write as an identity for that session (the memory commit model chapter's
>   section 3.6.1). The waiver needs both peers: an older client omitting
>   it, which parses as `false`, is held to both conditions of the identity
>   proof, since its replica would fold such a write a second time, and an
>   older server, which advertises nothing, holds every session to both
>   conditions whatever the client advertises. It is permanent.
> - **`spaceKind`** is a build-inherent capability, hardwired to `true`. It
>   advertises that the server seals the kind a space's genesis commit
>   declares, and reports it in every `session.open` result
>   ([`space-kinds.md`](../features/space-kinds.md)). Older servers omit it,
>   which parses as `false`. A client then refuses to declare a kind there,
>   since such a server would neither validate nor seal it, and
>   `Runtime.spaceKind()` throws there rather than report a kind as absent. It
>   is permanent.
> - **`branches`** is a build-inherent capability, hardwired to `true`. It
>   advertises that the server opens a session on a branch and serves the
>   branch and history commands
>   ([`space-history.md`](../features/space-history.md)). Only the server's
>   advertisement matters: a client reads it from `hello.ok` and never offers
>   it, and opens no session on a branch against a server that omits it. It is
>   permanent.
> - **`instanceNameMark`** is a build-inherent capability, hardwired to
>   `true`. It advertises that the server records a space's instance-naming
>   mark and admits sessions and commits by it (INV-16 in
>   [`../specs/memory-v2/09-invariants.md`](../specs/memory-v2/09-invariants.md#inv-16--instance-naming-admission)),
>   with the server's posture taken from the
>   [`instanceNames`](#instancenames) flag. Only the server's advertisement
>   is read. Older servers omit it, which parses as `false`; such a server
>   records no mark, and a client whose runtime names instances fails its
>   connection there permanently. It is permanent.

### `experimentalConcurrentWatchRefresh`

- **Toggle via.** `experimentalConcurrentWatchRefresh` on
  `IRemoteStorageProviderSettings`
  ([`runtime/runner/src/storage/interface.ts`](../../runtime/runner/src/storage/interface.ts)),
  passed through `StorageManager` settings. The runner mirrors it onto each
  memory session via `SpaceSession.setConcurrentWatchRefresh()`
  ([`runtime/memory/v2/client.ts`](../../runtime/memory/v2/client.ts)) —
  per-session, not a process global. In the **shell** it is a
  per-browser-profile dogfood toggle: run
  `commonfabric.concurrentWatchRefresh(true)` in the console and reload. The
  flag crosses the worker IPC in `InitializationData` and is fixed at
  `StorageManager.open` time, so — like the render ceiling — it takes effect on
  the next runtime (reload), not live. Threaded shell → worker via
  `runtimeHostFlags()`
  ([`runtime/shell/src/lib/host-toggles.ts`](../../runtime/shell/src/lib/host-toggles.ts))
  → `RuntimeInternals.create` → `runtime-processor.ts`'s storage settings.
- **Added by.** Ben Follington (#4937; shell dogfood toggle #4974).
- **Purpose.** By default watch acquisition is strict single-flight per space: a
  guard holds every watch refresh after the first until the prior response
  lands, so traversal-driven pulls discovered a tick apart serialize into
  one-round-trip-each frames even when nothing depends on the prior response. On
  a high-RTT link this dominates cold-load wall-clock. With the flag on,
  refreshes overlap up to a bounded window (`CONCURRENT_WATCH_REFRESH_WINDOW`,
  currently 8) in `storage/v2.ts`, and the memory client issues the whole
  watch-mutation family (`watch.set`, `watch.add` and `watch.remove`) in an
  ordered issue phase so wire order is preserved and application stays
  ordered. Watch removals wait for preceding responses to be applied before
  they are sent. A removal by id (`session.watch.remove`, to a server
  advertising `watchRemoveV1`) waits so that the watch intent it updates
  holds every earlier acquisition; a removal by replacement (`watch.set`, to
  an older server) also derives the full remaining set from that state. Later
  acquisitions remain behind the removal in wire order. Each removal therefore
  drains the in-flight window: acquisitions issued after it wait until every
  earlier response has applied and the removal has been sent. Operation-watch
  cancellations and document release passes pay that drain. Independent
  acquisitions still overlap, and same-tick microtask coalescing is
  unchanged.
- **Current default and planned end state.** Off by default. It is a spike
  pending live measurement on a real (estuary-latency) load; the window size is
  a tuning value. End state is either graduation to always-on with a settled
  window, or removal if the render-side fix (initial-render descent) makes the
  waterfall shallow enough that concurrency no longer pays.
- **Status on 2026-09-08.** Implemented behind the flag, off by default;
  concurrent acquisitions and removal retries have deterministic ordering
  coverage. Not yet measured end-to-end over real latency.
- **Path to removal.** Graduate to always-on once measured safe and beneficial,
  or remove if superseded by reducing the round-trip count at the source.

---

## Category 4: Shell dogfood toggles

### `cfcRenderCeiling`

- **Toggle via.** The browser console command
  `commonfabric.cfcRenderCeiling(enabled?)`, backed by the `cfcRenderCeiling`
  key in `localStorage`. It is per browser profile. See
  [`runtime/shell/src/lib/render-ceiling.ts`](../../runtime/shell/src/lib/render-ceiling.ts).
  Because the ceiling crosses the worker boundary in the fixed initialization
  data, flipping it takes effect on the next runtime (a reload or re-login), not
  live. A browser integration test states the side it needs through the
  `renderCeiling` option of `ShellIntegration.goto`, which writes the same key
  after the navigation and before the login.
- **Added by.** Bernhard Seefeld, in "populate the render confidentiality
  ceiling behind a shell dogfood flag (Epic H3a)" (#4550, 2026-07-07).
- **Purpose.** Populates the CFC render confidentiality ceiling in the shell's
  runtime. Display sinks admit the acting user's identity and personal-space
  atoms plus the prompt-caveat family (SC-54). Before the fit check,
  the worker resolves shared `Space` labels through verified reader membership,
  and runs the exchange rules of any module policy (`PolicyOf`) a label
  selects, reading that policy's manifest from the space the label is stored
  in and verifying its digest; a delegate's access to the session workspace
  requires its own membership evidence. Confidentiality the ceiling does not
  satisfy stays blocked, and author-supplied render-boundary declassification
  is denied.
- **Current default and planned end state.** On by default; a browser profile
  opts out with `commonfabric.cfcRenderCeiling(false)`, which is what the
  `cfcRenderCeiling` localStorage key records. Opting out declares no ceiling to
  the worker (`renderConfidentialityCeiling: null`) and allows author
  declassification (`renderDeclassificationPolicy: "allow"`): a host that
  declares nothing is given the same default ceiling the toggle populates, with
  declassification denied, so a host's renders and reads go ungated only where
  it declares `null`, as the toggle does. The end state is to remove the toggle
  and make the ceiling unconditional.
- **Status on 2026-09-23.** Exchange resolution is implemented, including
  module policies. Where reader membership is required, missing or unsynced
  ACL evidence keeps the content blocked; a reader grant admits it and a
  revocation blocks it again. A module policy whose manifest is missing, has
  not synced, or fails verification keeps its content blocked until a
  verifying manifest arrives. A rule guarded on reader membership of a subject
  held in commitment form, as it is on a value copied across spaces, releases
  only to a viewer whose membership in that subject the render boundary
  already verified for another reason: the viewer's own or session space, or
  a `Space` atom the same label names. The commitment is never opened.
- **Path to removal.** Retire the opt-out once no profile needs it, then make
  the ceiling unconditional.

## Category 5: Fuse mount cache tuning

### `fuseNfsCacheTuning`

- **Toggle via.** `cf fuse mount --attrcache-timeout <seconds>` or
  `cf fuse mount --noattrcache` (mutually exclusive). Both plumb through the
  background supervisor and the compiled binary's hidden
  `fuse-daemon`/`fuse-supervisor` subcommands to `-o attrcache-timeout=<n>` /
  `-o noattrcache` in the args handed to FUSE-T's `fuse_mount`
  ([`runtime/fuse/mount-options.ts`](../../runtime/fuse/mount-options.ts),
  `buildMountFuseArgs`). The options are applied only when the loaded provider
  is FUSE-T; Linux and macFUSE mounts accept and ignore the flags, matching
  `--allow-other`'s Linux-only handling in reverse.
- **Added by.** Ian Hickson (noattrcache evaluation following #4642/#4654).
- **Purpose.** FUSE-T serves mounts through the macOS NFS client and ignores the
  entry/attribute timeouts the filesystem returns, so the client's age-based
  5-60 second caching defaults apply: a daemon-side `ENOENT` seeds a negative
  name cache entry served without daemon round-trips, and cached directory
  listings are served stale. Measured against a live space on FUSE-T 1.2.7 /
  macOS 26 (2026-07-14, recorded in
  [the evaluation](../history/packages/fuse/noattrcache-mount-option-evaluation.md)):
  untuned mounts showed stale-`NotFound` windows of 3.2-56.3 s and listing
  staleness of 0.8-53.4 s, while `attrcache-timeout=1` bounded both below half a
  second at no measurable stat cost (about 2 microseconds per stat,
  cache-served) and with zero read errors through sustained rebuild storms.
  `noattrcache` on FUSE-T 1.2.x maps to the NFS `nonegnamecache` flag only; it
  left 7.5-29 s windows and is kept as a diagnostic dial.
- **Current default and planned end state.** The flag value is a whole number of
  seconds. When neither flag is given, cf itself adds `-o attrcache-timeout=1`
  (one second) to every FUSE-T mount — the default lives in cf's
  `buildMountFuseArgs`, not in FUSE-T, whose own default is the untuned NFS
  client caching. `--attrcache-timeout 0` turns cf's addition off and leaves
  that untuned caching in place. Separately, the `cf exec` listing-recheck delay
  in [`runtime/cli/lib/exec.ts`](../../runtime/cli/lib/exec.ts)
  (`DIR_LISTING_RECHECK_DELAY_MS`, 3.5 seconds) remains as the backstop for
  untuned, macFUSE, and pre-1.0.29 FUSE-T mounts. That delay is sized for the
  untuned client's multi-second listing staleness; once field use confirms most
  mounts run with the one-second cache bound, the delay can be reduced to just
  over one second to match.
- **Status on 2026-07-14.** Implemented, on by default for FUSE-T mounts.
  Validated by a 5-minute live-space soak (1296 daemon-side writes, ~2790 reads
  per probe target, p99 read latency 4 ms, worst transient 110 ms, zero
  stale-negative false positives, daemon CPU ≤3%, no livelock).
- **Path to removal.** Fold the default into permanent documented behavior and
  shrink the exec.ts recheck delay, or retire the NFS dial entirely if FUSE-T's
  FSKit backend (macOS 26+) replaces the NFS backend.

---

## Category 6: Deployment feature gates

### `SERVER_EXECUTION_STORE_READ_THROUGH`

- **Toggle via.** The `SERVER_EXECUTION_STORE_READ_THROUGH` environment
  variable on toolshed, read by the serving-host bootstrap
  ([`runtime/toolshed/lib/server-execution.ts`](../../runtime/toolshed/lib/server-execution.ts))
  into `SpaceServerPolicy.storeReadThrough`; a harness constructing an
  `ExecutorHost` sets the policy field directly, and a test's serving memory
  server (`runtime/runner/src/executor/serving-memory-server.deno.ts`) reads
  the same variable for a policy that leaves the field unset. In the toolshed
  only the literal `false` turns it off; `true`, unset and empty leave it on,
  and anything else leaves it on with a warning. The test server keeps the
  opposite default, turning it on for the literal `true` alone, which is how a
  lane runs its tests under the posture. Meaningful only with the serving loop
  running ([`serverExecution`](#serverexecution) on).
- **Added by.** Bernhard Seefeld, in the store read-through change.
- **Purpose.** The serving runtime reads its HOME space straight from the
  space's engine instead of over its loopback session: a document its replica
  does not hold is read synchronously on first access and a `sync()` of that
  document resolves from the engine with no session watch, while a `sync()` of
  a held document is answered from the replica, and the feed's admitted commits
  re-read the documents the replica holds. The memory server then never walks
  a selector's schema closure for the serving session, and the loopback
  transport carries no frames for it. Writes and foreign-space reads stay on
  the session. The serving loop's settle is then local: the feed's drain is
  the barrier that applied the home space's input, so a settle waits on
  neither the memory server's `idle()` nor a home-space frame before it
  declares a wave quiescent. [`serving-loop.md`](../specs/server-side-execution/serving-loop.md)
  §1 plane (a) states the posture and what it does not do, and its §3
  prefix-coverage paragraph the barrier each posture gives the settle.
- **Current default and planned end state.** On by default in the toolshed,
  off in the test harness's serving memory server. The read-through follows
  session delivery's rules in its own form: another principal's instance is
  read only under a current tenure of the space's lease (a runtime that
  outlived its tenure reads none), and an address the store holds nothing at
  leaves no record. The
  end state is the session read path for the home space gone, with the knob.
- **Status on 2026-10-31.** Implemented, on by default in the toolshed. The
  test harness's serving memory server keeps it off unless the variable is
  `true`, and no CI lane sets it yet, so the executor and pattern suites run
  without it in CI, and the toolshed-backed lanes run with it.
- **Status on 2026-10-23.** Implemented, off by default. The replica reports
  which instances the read-through found nothing at
  (`IStorageProvider.storeReportedAbsent`), and the gate before a piece's run
  holds no start for a name-sync over such a document, since the name-sync asks
  the replica, which answers with that report until the feed reports a write;
  the argument document, whose report the present result shows to predate its
  write, is asked of the store again. A start held only for defaults such
  documents owe seeds them without the pre-sync walk. Outside a caller-owned
  setup, a start of a family no pre-sync named whose user- or session-scoped
  cell is such a document runs apart from the caller's transaction the same way,
  without the walk: a served derivation that set the piece up in its own
  transaction would read that instance before the serving loop produced it, and
  be withdrawn until it was. A transaction's read of one still reaches commit
  unexamined, so a commit that read it absent after the store gained it is
  refused and the run repeated
  (`runtime/runner/test/engine-read-through.test.ts`). On the served FabriChat
  send burst no row start ran a pre-sync, where a burst's ran 2 to 24, and the
  burst's time did not move; over three rooms of the chat probe the serving
  worker spent 1.1 s in piece-start pre-syncs against 6.2 s without the change,
  and 7% less time busy. The record is
  [`docs/history/development/performance/2026-10-23-start-gate-confirmed-absence.md`](../history/development/performance/2026-10-23-start-gate-confirmed-absence.md).
- **Status on 2026-09-25.** Implemented, off by default. The feed's refresh
  re-reads the stream sidecars the serving loop's own commits touch: admission
  stamps each appended entry's seq and advances the stream's `eventWatermark`
  in the sidecar the store keeps, and the event drain queues an entry only once
  the serving replica's view holds it at that seq. Without that re-read a
  same-space event a served handler emits into a sidecar, and that the drain
  has to dispatch, is deferred on every drain pass, and every later event in
  the space waits behind it. That is how
  the topic-board navigation benchmark's `comment` segment stalled under the
  posture in [#8068](https://github.com/commonfabric/labs/pull/8068): the
  profile-create surface's handler emits such an event to seed the new
  Profile's name. `runtime/runner/test/executor-events-down.test.ts` pins the
  re-read. Measured in #8068's record
  ([`docs/history/development/performance/2026-09-25-server-execution-topics-lunch-benchmarks.md`](../history/development/performance/2026-09-25-server-execution-topics-lunch-benchmarks.md)),
  one run per arm on a shared four-core machine, with the browser, the bench
  process and the toolshed contending for it: the served navigation `journey`
  ran in 6.19 s against 6.89 s without the posture, a difference within that
  record's noise floor of about a fifth; seeding a 30-topic board took 63 to
  67 s against 79 to 125 s; and a cold board load after the space parked took
  15.8 s against 21.9 to 22.8 s.
- **Status on 2026-09-11.** Implemented, off by default. With the posture
  forced on, the runner's executor suites pass except two steps whose
  expectations are session-specific: a precondition probe that reads the
  serving replica to check what it holds (under the posture the probe itself
  loads the instance), and the lease-lapse pin's withheld-then-re-delivered
  shape (under the posture the read reacquires and is served at once). The
  fan-out RAGGED case is pinned under the posture in
  `runtime/runner/test/executor-fan-out.test.ts`: the run that discovers
  session depth serves the session instance at the moved ratchet, and a later
  session-scoped write re-runs it under the session key. The toolshed-backed
  integration lanes pass.
- **Path to removal.** Soak with the default on, then delete the knob and the
  home-space session read path it replaces.

### `SERVER_EXECUTION_WORKER`

- **Toggle via.** The `SERVER_EXECUTION_WORKER` environment variable on
  toolshed, read by the serving-host bootstrap
  ([`runtime/toolshed/lib/server-execution.ts`](../../runtime/toolshed/lib/server-execution.ts)).
  The literal `true` puts the loop in a worker and `false` keeps it on the main
  thread. Unset or empty, the loop runs in a worker when the memory server's
  store is a file, as a toolshed's is, and on the main thread otherwise, since
  a worker cannot open a store that is not a file. Other values warn and take
  that default. The serving memory server tests build
  ([`runtime/runner/src/executor/serving-memory-server.deno.ts`](../../runtime/runner/src/executor/serving-memory-server.deno.ts))
  reads it too, where its `worker` option is left unset, and runs its loop in a
  worker for the literal `true` alone; `cf test` sets that option to keep its
  loop on its own thread. Meaningful only with the serving loop running
  ([`serverExecution`](#serverexecution) on).
- **Added by.** Bernhard Seefeld, in the change that moves the serving loop
  off the request thread.
- **Purpose.** The serving loop's hosts and serving runtimes run in worker
  threads of the toolshed process, one worker per served space up to a cap and
  shared past it, instead of on
  the thread that answers the
  memory server's frames and the HTTP routes. A wave's settle step is a run of
  synchronous scheduler actions, and on one thread every client round trip waits
  behind it, as on one worker every other space's wave does. A worker reads the
  store through its own SQLite connections and
  reaches the memory server over a port: wave commits cross to a sink on the
  main thread, which applies every commit the server fans out; the serving
  runtimes' storage sessions cross as frames; and the server's observer crosses
  as events. The memory server's store has to be a file for the worker to open
  it. The pattern-lifecycle verbs reach the loop as descriptors on both arms.
  The pool that places spaces on workers takes five more variables from the
  same bootstrap, each a whole number: `SERVER_EXECUTION_MAX_WORKERS`, how
  many workers spaces are placed on before a space joins a worker that
  already serves one (default 4 in the toolshed, 16 in the pool itself; `1`
  serves every space from one worker),
  `SERVER_EXECUTION_SPARE_WORKERS`, how many workers are kept started ahead
  of a placement (default 1 in the toolshed; `0` keeps none),
  `SERVER_EXECUTION_WORKER_HEAP_LIMIT_MB`, the largest each worker's heap may
  grow before that worker alone is ended (default 2048 in the toolshed, 256
  at least, and the literal `0` for none; a worker with a limit is a
  `node:worker_threads` thread, and one without is a Deno `Worker`, as the
  serving memory server tests build starts), and
  `SERVER_EXECUTION_WORKER_HEAP_BUDGET_MB`, how large the workers' heaps may
  be together before workers kept only for parked runtimes are closed
  (default none), and `SERVER_EXECUTION_WORKER_WATCHDOG_SECONDS`, how long a
  worker may send no message, its heartbeats included, before it is killed
  (default 60, at least 10). The watchdog checks every 10 seconds, so the kill
  comes at the first check at or past that many seconds of silence in a row:
  15 kills at 20. A kill of a worker in a served handler's run fails that
  run's event rather than running it again, unless the worker the event is
  handed to, or the process, ends before the error commits (serving-loop.md
  §2, "The watchdog"), so the setting is also how long one handler may hold
  its worker's thread. The serving memory server tests build reads the first.
  Where the workers' runtimes compile takes two more:
  `SERVER_EXECUTION_COMPILE_WORKERS`, how many compile workers the process
  holds for every serving runtime (default 1), and
  `SERVER_EXECUTION_COMPILE_CACHE_DIR`, the compiled-module cache directory
  every toolshed on the host shares (default `compiled-modules` under
  `CACHE_DIR`).
  [`docs/plans/serving-loop-worker.md`](../plans/serving-loop-worker.md) is the
  design and its stages.
- **Current default and planned end state.** On by default in the toolshed
  over a file store, off in the test harness's serving memory server. The end
  state is the in-process arm gone, with the knob.
- **Status on 2026-11-14.** Implemented, on by default in the toolshed over a
  file store, with a worker per served space up to the cap
  (`SERVER_EXECUTION_MAX_WORKERS`, 4 by default), past which spaces share
  workers. The workers compile in the
  process's compile workers and share the host's compiled-module cache
  directory, as the main-thread loop does. Run with the variable `true`,
  the pattern integration suites the `MultiRuntimeHarness` drives pass with a
  worker per space under the runner's own cap of 16;
  the private-inbox and FabriChat suites need a serving runtime to run no child
  placed in a space other than the one it serves (#9418). No CI lane runs them
  that way yet: in CI the workers run in the toolshed-backed lanes and the
  workers' own unit tests.
- **Path to removal.** Soak with the default on, then delete the knob and the
  in-process arm.

### `SERVER_EXECUTION_OWNER_ROUTING`

- **Toggle via.** The `SERVER_EXECUTION_OWNER_ROUTING` environment variable on
  toolshed, read by the serving-host bootstrap
  ([`runtime/toolshed/lib/server-execution.ts`](../../runtime/toolshed/lib/server-execution.ts)).
  The literal `false` leaves every crossing on the process's own memory
  server; `true`, unset or empty turn the route on, and other values warn and
  turn it on. The route is `MEMORY_URL`, the deployment's memory endpoint that
  its proxy routes by space. Meaningful only with the serving loop running
  ([`serverExecution`](#serverexecution) on). The runner's tests give their
  `ExecutorHost` a route as an option instead, and every test of a routed
  arm sets one.
- **Added by.** Bernhard Seefeld, in the change that serves each space from the
  process that owns it.
- **Purpose.** A deployment runs many toolshed processes over one memory store,
  and its proxy routes each space's memory connections to one of them, the
  space's owner. The serving loop's crossings into other spaces went through
  the process's own memory server, whichever process owned the target, so the
  owner learned of them only through the store. With the knob on, the loop
  reaches a space other than the ones it serves through that space's owner: a
  routed session per target space, open as the process's identity on both
  threads the loop can run on, carries the crossing as a `served` request of
  the memory protocol (the memory protocol chapter's section 4.3.12), and the
  owner admits it as its own host's call. The owner admits a sender whose
  identity is its own, and, behind the memory router, where each toolshed has
  an identity of its own, a sender the deployment's directory lists as a
  toolshed (`docs/specs/memory-v2/routed-mode-a.md`, "Toolshed deployment
  inputs"). The outbox's event appends, the
  pattern-lifecycle handler's registration delivery, and the wave's foreign
  batches and access-list changes go that way. The genesis of a space the
  serving runtime creates takes the same route as a signed `session.open`
  rather than a `served` request: the session signed by the new space's own
  key is opened with the space's owner, and its first commit, the access
  list, lands there. The loop's read sessions in other spaces are opened with
  the owner too, so the owner's commits wake it.
  [`docs/history/plans/serving-loop-owner-routing.md`](../history/plans/serving-loop-owner-routing.md)
  records the design and its stages.
- **Current default and planned end state.** On by default in toolshed,
  which always has `MEMORY_URL`; the runner's harnesses route only where a
  test hands their host a route. The end state is the route without a knob
  and every crossing through the owner. With the lease in memory, the route is
  what stops two processes from serving one space (`serving-loop.md` §2).
- **Status on 2026-11-01.** Implemented for event appends, the registration
  delivery, foreign wave batches, access-list changes, genesis and reads, and
  on by default in toolshed. The served request admits every kind, and the
  memory server's read row admits a routed service-identity session under the
  read actor's grant.
  [`runtime/runner/integration/owner-routing.test.ts`](../../runtime/runner/integration/owner-routing.test.ts)
  runs two toolshed processes behind a proxy that routes by space, once
  sharing an identity and once with an identity each and a directory that
  lists both. The
  crossings a process sent through the route are counted by kind under
  `servingLoop.routed` in `/api/health/stats`, zero with the route off, so a
  deployment reads there whether routing carries its crossings.
- **Path to removal.** Delete the knob and the in-process crossings, once a
  deployment's every process runs a release that keeps the lease in memory.
  The unused `execution_lease` table goes at the same point, since no process
  writes its rows by then (the `TODO` beside its definition in
  `runtime/memory/v2/engine.ts`).

### `SERVER_EXECUTION_OVERLAP_COMMIT`

- **Toggle via.** The `SERVER_EXECUTION_OVERLAP_COMMIT` environment variable
  on toolshed, read by the serving-host bootstrap
  ([`runtime/toolshed/lib/server-execution.ts`](../../runtime/toolshed/lib/server-execution.ts))
  into `SpaceServerPolicy.overlapWaveCommit`; a harness constructing an
  `ExecutorHost` sets the policy field directly, and a test's serving memory
  server (`runtime/runner/src/executor/serving-memory-server.deno.ts`) reads
  the same variable for a policy that leaves the field unset. Only the literal
  `true` turns it on; `false` and unset leave it off, and anything else leaves
  it off, with a warning from the toolshed bootstrap and none from the test
  server. Meaningful only with the serving loop running
  ([`serverExecution`](#serverexecution) on), and worth something only where
  the wave commit sink answers on another thread
  ([`SERVER_EXECUTION_WORKER`](#server_execution_worker)).
- **Added by.** Bernhard Seefeld, in the change that overlaps the wave commit
  with the next cycle.
- **Purpose.** A serving cycle leaves its wave's commit in flight to the sink
  and ends at its publish; with input waiting, the next cycle drains and
  settles over it and finishes it inside its settle, after the settle's first
  completed step or after the deadline cuts the settle, and before it
  computes its own advance, and with nothing waiting but the loop's own
  echoes the cycle finishes it before it ends, so a quiet space runs as it
  does with the commit inline. Under the worker the commit is a port round trip the main thread
  answers between its flush passes, so a cycle that waited on it idled for
  about as long as its own work took; overlapped, the loop pays only the part
  of the round trip the next drain and settle do not cover
  (`executor/wave/commit-wait` against `executor/wave/commit`). The wave
  machinery already lets a seal open the next wave over a commit in flight
  (`noteOwnWaveCommit`, [`serving-loop-worker.md`](../plans/serving-loop-worker.md)
  under "Ordering and failure"), so a successor's writes to the documents the
  predecessor wrote rebase rather than conflict, and a write the sink refuses
  rolls back while the successor's settle is still open, which re-runs what
  read it before the successor commits. The successor waits the commit out
  inside its own flush deadline, so a round trip slower than the deadline
  cuts that settle and grows the next deadline as any cut does. A cycle that
  ran a lifecycle verb commits inline, since the verb's receipt reads the
  outcome, and a park with a commit in flight waits for its seals to settle
  before disposing the runtime.
- **Current default and planned end state.** Off by default. The end state is
  on under the worker, where the measurement decides it, then the knob and the
  inline arm go.
- **Status on 2026-10-12.** Implemented, off by default. Every executor suite
  passes with the overlap forced on, which is how the drain's in-flight guard
  came to record the wave a drained copy sealed into. Measured on the lunch poll's 25-vote burst with five rendering clients, worker
  and store read-through, in
  [the served-vote record](../history/development/performance/2026-10-11-served-vote-per-viewer-runs.md):
  the cycle falls from 215 ms to 143 ms with the commit's round trip hidden
  under the next drain and settle, the loop serves 38 waves a burst instead of
  28, and the burst stays at about 5 s, bounded by the main thread's
  per-session fan-out; the 30-topic seed does not move. On the main-thread
  arm, with nothing to hide, the overlap lengthens the burst from 6.5 s to
  7.8 s. It stays off until the fan-out floor moves.
- **Path to removal.** Measure the vote burst and the seed under the worker
  with the overlap on, flip the default where it pays, then delete the knob.

### `SERVER_EXECUTION_CURRENCY_INDEX`

- **Toggle via.** The `SERVER_EXECUTION_CURRENCY_INDEX` environment variable
  on toolshed, read by the serving-host bootstrap
  ([`runtime/toolshed/lib/server-execution.ts`](../../runtime/toolshed/lib/server-execution.ts))
  into `SpaceServerPolicy.currencyIndex`; a harness constructing an
  `ExecutorHost` sets the policy field directly, and a test's serving memory
  server (`runtime/runner/src/executor/serving-memory-server.deno.ts`) reads
  the same variable for a policy that leaves the field unset. On toolshed
  the mode is `skip` unless the variable says otherwise
  (`DEFAULT_CURRENCY_INDEX` in `server-execution.ts`): `record`, `skip` and
  `start-upstream` select a mode, `off` keeps no index, and anything else
  warns and leaves `skip`. The names are matched exactly, from one list
  (`CURRENCY_INDEX_MODES` in
  [`runtime/runner/src/executor/store-currency.ts`](../../runtime/runner/src/executor/store-currency.ts)).
  A starting toolshed logs the mode in force. A policy that sets no mode
  keeps no index, and the test server keeps one only for the literal name of
  a mode.
  `SERVER_EXECUTION_CURRENCY_EPOCH` names the epoch records are stored
  under and trusted by (`SpaceServerPolicy.currencyEpoch`): a piece recorded
  under another epoch is started. Unset, the epoch is
  `DEFAULT_CURRENCY_EPOCH`
  ([`runtime/runner/src/executor/space-server.ts`](../../runtime/runner/src/executor/space-server.ts)),
  one fixed value for every build and every process, so a deployment trusts
  the records of its earlier builds, and a source run those of its earlier
  runs. A build that changes what an unchanged pattern computes from
  unchanged inputs, as a fix to the runtime or to a builtin does, therefore
  leaves the stored outputs judged current until an input of the piece
  changes. Setting the variable to a value no record carries stops trusting
  every record stored so far, and each piece starts on its next demand;
  [the plan](../plans/stored-output-currency.md) lists what else a record
  carries across builds, under "Known limits". Meaningful only with the
  serving loop running ([`serverExecution`](#serverexecution) on).
- **Added by.** Bernhard Seefeld, in the change that adds the currency index
  of a space's store.
- **Purpose.** A serving loop starts a piece whenever a session's demand
  reaches one of its documents, and a fresh serving runtime runs every
  demanded computation of it again, although the store holds what they
  wrote. With a mode set, the loop records at each quiescent point, per
  piece, what its computations write, and per slice of it (the runs every
  viewer shares, and each demanding user's and session's own) what those
  runs read and which stored document instances they vouch for
  ([serving-loop.md](../specs/server-side-execution/serving-loop.md) §3b).
  A commit above one of a slice's rows marks that slice where it wrote a
  root field of the document the row names, or touched every one: a `set`,
  a `delete`, the first revision of an instance, a write to the document's
  root or to any root field but `value` and the reconciliation record, and
  more revisions than are read. A row that names no paths, as one an
  earlier build stored or one whose slice read the document's root deep
  does, is marked by every commit to its instance. A row whose slice read
  the document's root shallow, as a test of whether the document is there
  does, is marked by a commit that adds or removes a root field, and not by
  a write inside one the document holds. A row for a read that named
  no one instance of its document stands for every instance: a commit to
  any of them that wrote a path the row names, or touched every path, marks
  it, and so does every commit to any of them where the row names no
  paths. A marked slice marks each
  slice of another piece that reads an instance it writes, so one viewer's
  change marks nothing of another viewer's, and a follow that records a
  later release time of the source a piece runs marks no row that names
  paths. `currency.pathSpared` counts the rows a commit was above and did
  not mark. `record` stores the
  records, judges each eligible cold root, and loads every root regardless:
  `currency.servable` counts the roots the store could have served, and
  `currency.falseClean` counts the pieces that were held clean and then
  wrote an output they answered for again, to a value other than the one it
  held, with no input changed, each one a judgment that would have served a
  stale value; an input changed where a commit above its row wrote a path
  the row names, and `currency.falseCleanUndecided` counts the pieces whose
  inputs took too many commits since to tell. A root may rest on a slice that
  read another space the same memory server holds: that space is asked
  what changed before the judgment, and tells the reading space of its next
  change, which has a loop that left such a root unstarted judge it again.
  A loop in the `record` or `start-upstream` mode also carries demand into
  the spaces its started pieces' runs read, for the actors those runs were
  made for, where that space's index does not prove the instance current:
  `currency.carried` counts the rows offered now, and
  `currency.carriedRefused` the rows a space refused, as it does an actor's
  own instance where the actor may not read the space. Into its own space it
  carries, the same way, the instances a run was withdrawn for until the
  piece that writes them has produced them for the run's viewer.
  `skip` acts on the judgment of what is current: a root
  whose piece vouches for every demanded instance of it, in slices that are
  clean, is neither loaded nor started, until an input marks a slice a
  demanded instance is resolved under, by a commit in the space or by a
  change another space reports (`currency.indexWakes`), the record of such a slice expires
  because it read the interval clock of a wish, which the loop sets a timer
  for (`currency.expiryWakes`), or a session's demand reaches an instance
  the piece does not vouch for
  ([serving-loop.md](../specs/server-side-execution/serving-loop.md) §1).
  A space-scoped root that is no `computed:` document and whose stored
  document is absent or carries no `result` field and no pattern pointer,
  which a load starts no piece from, is parked as that load would park it,
  whatever writes it, until a commit to it (`currency.plainRoots`). One that
  a commit wrote while the judgment ran, or whose document the loop could not
  sync for the park, is loaded at once instead. Such a document is read as
  the store holds it until its writer runs for another reason.
  A root demanded at a user's or a session's own instance that is no
  `computed:` document is judged as the piece recorded as writing or owning
  it, and is loaded unless exactly one piece is so recorded
  ([the plan](../plans/stored-output-currency.md), "A root narrower than the
  space").
  That is all `skip` does, and it carries no demand, into another space or
  its own, as a loop with no index carries none: both counts stay zero. A
  piece in another space that a run here read, and a piece here that a run
  was withdrawn for, start only for a demand of their own. A root that is
  stale only through what is
  upstream of it, in its own space, is not made current by starting its
  piece, and `skip` starts its piece all the same, as it starts any root the
  judgment refuses: the piece derives from what the store holds of the
  pieces upstream, which is what a loop with no index derives, and it stays
  marked. `currency.refused` counts such a root under `stale-upstream`,
  which no other mode counts under, so the count says how many roots
  `start-upstream` would have held.
  `start-upstream` leaves a current root unstarted as `skip` does, and treats
  that case otherwise: the loop
  leaves the root unloaded, demands the instances that keep it stale, which
  starts the pieces that write them, and holds the watermark until the root
  is judged again. A piece that runs and is stale the same way has the
  pieces upstream of it started too, which `record` does as well.
  `currency.heldUpstream` counts the roots `start-upstream` left unloaded
  for that, and `currency.upstreamAbandoned` the pieces the loop gave up
  waiting on what is upstream of, which loads a root that was held for
  them; both stay zero under `skip`.
  [The plan](../plans/stored-output-currency.md) carries the design, its
  limits and the stages after this one.
- **Current default and planned end state.** `skip` on toolshed, and no index
  for a serving host whose policy sets no mode. The end state is
  `start-upstream` as the only behavior, once deployed spaces have run under
  it with `currency.falseClean` at zero;
  [the plan](../plans/stored-output-currency.md) lists, under "Known
  limits", what `skip` leaves stale and what is open in the upstream starts.
  `SERVER_EXECUTION_CURRENCY_INDEX=off`
  restores a start for every demanded piece, and `record` keeps the index
  and starts every piece.
- **Status on 2026-11-24.** Implemented, and `skip` by default on toolshed,
  under an epoch every build shares. `start-upstream` is opt-in.
  The index and its marks are covered in
  `runtime/memory/test/v2-currency-index.test.ts`, what passes between two
  spaces' indexes in
  `runtime/memory/test/v2-server-currency-across-spaces.test.ts`, and
  recording, the judgment, and a skipped root's re-arm in
  `runtime/runner/test/executor/space-server-currency.test.ts` and
  `space-server-currency-wish.test.ts` beside it, and what each of `skip`
  and `start-upstream` does with a root stale only upstream in
  `space-server-currency-upstream.test.ts`, and the demand each mode carries
  into another space in `space-server-carried-demand.test.ts`. Measured on a
  synthetic Topics board under a serving worker and on a counter in the
  browser
  ([the record](../history/development/performance/2026-11-19-currency-index-topics-board.md)).
  Not measured on a deployed space or on a copy of the production board.
- **Path to removal.** Watch `currency.falseClean` on deployed spaces, cut
  the judgment's cost for each demand row, then delete the mode and the
  unconditional start.

### `SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS`

- **Toggle via.** The `SERVER_EXECUTION_FLUSH_DEADLINE_MAX_MS` environment
  variable on toolshed, read by the serving-host bootstrap
  ([`runtime/toolshed/lib/server-execution.ts`](../../runtime/toolshed/lib/server-execution.ts))
  into `SpaceServerPolicy.flushDeadlineMaxMs` when it is a positive decimal
  integer of milliseconds; a harness constructing an `ExecutorHost` sets the
  policy field directly, and a test's serving memory server
  (`runtime/runner/src/executor/serving-memory-server.deno.ts`) reads the
  same variable for a policy that leaves the field unset. Unset, or no longer
  than the flush deadline itself (`SERVER_EXECUTION_FLUSH_DEADLINE_MS`, 100 ms
  unless set), it changes nothing. Meaningful only with the serving loop
  running ([`serverExecution`](#serverexecution) on).
- **Added by.** Bernhard Seefeld, in the change that lets the flush deadline
  grow after a cut settle.
- **Purpose.** The flush deadline bounds how long a consequence waits to
  become visible, and a wave it cuts commits what is sealed so far
  ([`serving-loop.md`](../specs/server-side-execution/serving-loop.md) §3).
  Under a burst that bound cuts every settle: a vote's cascade in the lunch
  poll runs about 180 ms of scheduler work against a 100 ms deadline, so the
  loop takes one event per wave and finishes each cascade over two more, and
  every one of those partial waves costs the memory server a flush pass, a
  walk per session tracking what it wrote, and a frame per session, and costs
  each client an integration that re-triggers its derivations. With a cap
  set, a settle the deadline cut hands the next cycle a deadline twice as
  long, up to the cap, and a settle that reaches quiescence, or a loop that
  finds no work, hands it the base again. The first consequence of a burst
  stays visible within the base; the cascade behind it is cut less often as
  it goes; and the events that arrive while a longer settle runs are drained
  together by the next cycle, so one wave carries several events and the
  commit, flush pass, frames and client integrations behind a wave are paid
  once for all of them. The serving runtime's scheduler runs every event it
  holds ready before one derivation pass, so those events are derived from
  together as well.
- **Current default and planned end state.** Off by default: every settle
  takes the base deadline. The end state is a default cap, chosen from the
  vote burst's and the seed's counts of waves, flush passes, frames and
  client integrations with the cap on, and then the knob goes.
- **Status on 2026-10-22.** Implemented, off by default. With a 1000 ms cap
  over the 100 ms base, one burst of 25 votes takes 8 waves on the main
  thread rather than 68 and 7 in the worker rather than 31; on the main
  thread flush passes fall from 76 to 17, session walks from 330 to 75,
  frames from 660 to 202 and each client's runs from 643 to 315, the serving
  scheduler's own runs do not move, and the worker benchmark's 5x5 vote burst
  goes from 5.8 s to 4.7 s on the main thread and 4.6 s to 4.1 s in the
  worker
  ([record](../history/development/performance/2026-10-22-served-vote-wave-costs.md)).
  The seed has not been counted with a cap.
- **Path to removal.** Measure the vote burst and the seed with a cap on both
  served arms, pick the default cap where the counts and the headline agree,
  then delete the knob.

### `MEMORY_RETIRE_BARE_DID_LABELS`

- **Toggle via.** The `MEMORY_RETIRE_BARE_DID_LABELS` environment variable on
  toolshed, read into the memory `Server`'s `retireBareDidLabels` option:
  `true`, `1` or no setting leaves it on, `false` or `0` turns it off, and
  any other spelling refuses startup. A test or tool opening an engine itself
  calls `retireBareDidLabels()` (`runtime/memory/v2/cfc-bare-did-migration.ts`)
  on it.
- **Added by.** alex-claude, for laundry top/3324.
- **Purpose.** Some stored confidentiality labels name a principal by bare
  `did:key` string where every current writer names it `User{subject: DID}`.
  The fit kernel compares atoms structurally, so a reader whose ceiling names
  the principal as `User` is refused the data the bare string labels,
  including the principal's own agent reading their own data. Recomputing a
  document does not rewrite its envelope when the value is unchanged, and a
  declared entry comes off only by an owner release. The two spellings name
  one principal, so the stored labels are rewritten once, and no code is
  kept that tells them apart. With the flag on, the memory server respells,
  as it opens each store and before serving it, every such atom in every
  label-map entry of every origin, for the current instances of the default
  branch at space and user scope, through `system` commits that patch only
  the `cfc` member. A walk that fails is logged and the store is served as
  it stands, unmarked, so the walk runs again at the next opening; a bare
  DID it left behind only refuses more readers than the respelled form
  would, never fewer. Session-scoped instances are left as they are: a
  session's instances are read by that session alone, and a client mints a
  fresh session id for each process. Branches other than the default are
  left as well. Each batch is read and rewritten under the store's write
  lock. An instance the store refuses the rewrite of keeps its labels and is
  logged. A `store_migration` row named `cfc-bare-did-respelling/1`, written
  once the walk has reached every instance, marks the store done; a run that
  stops before then runs again at the next opening. Once the row is there, a
  branch restore respells the labels it writes back.
- **Current default and planned end state.** On, so that every deployed
  store is respelled at its first opening after an update, with nothing for
  its owner to do. The CFC owner asked for this one-time rewrite; the
  specification's text for it is
  [specs#107](https://github.com/commonfabric/specs/pull/107). The flag
  exists to turn the rewrite off on a deployment where it misbehaves.
- **Status on 2026-11-20.** Implemented and on by default. Covered in
  `runtime/memory/test/v2-cfc-bare-did-migration.test.ts`. Rehearsed on a
  copy of a home space's store of 4.79 million current instances: the walk
  took 23 seconds at the store's first opening, during which that space is
  not served, and respelled 25,382 instances, refusing none (the walk skips
  the 4.72 million session instances in its query); documents the
  owner's agent had been refused then read under a `User` ceiling.
- **Path to removal.** Once the default has been on for a release that every
  install has updated past, which `loom update` brings with it, and the stores
  a deployment serves hold the `cfc-bare-did-respelling/1` row, delete
  `cfc-bare-did-migration.ts`, its test file, the `Server` option, the
  environment variable and the respelling in `restoreBranch` (the
  `store_migration` table may stay, unread), and drop
  `isActorOwnedAlternative`'s bare-string case
  (`runtime/memory/v2/cfc-release-authority.ts`) with the specification's
  `standsForActor` arm. A store that has not opened under the flag by then
  keeps its bare-DID labels, which a `User` ceiling refuses. Review by
  2027-02-01.

### `MEMORY_WATCH_WALK_YIELD`

- **Toggle via.** The `MEMORY_WATCH_WALK_YIELD` environment variable on
  toolshed, read into the memory `Server`'s `watchWalkYield` option: `true`
  or `1` turns it on with slices of `DEFAULT_WATCH_WALK_SLICE_MS` (16 ms),
  `false`, `0` or no setting leaves it off, and any other spelling refuses
  startup. A test passes the option itself, with the slice length and the
  function a walk gives up the thread through.
- **Added by.** Bernhard Seefeld, 2026-11-29.
- **Purpose.** A `session.watch.set` walks everything its roots reach before
  it responds, on the thread that serves every session of the process. One
  root can reach tens of thousands of documents, and that walk then holds
  every other session up for as long as it takes. With the flag on, the walk
  gives up the thread each time a slice is spent, and takes it up again once
  the tasks queued behind it have run. So do the walk of the roots a
  `session.watch.add` adds to a session with views, the growth of a view's
  support that such an addition makes, the walk that resolves a planner's
  selection (`setViewSelection()`), and, after each of these walks, the scan
  of what it reached for the schema documents it names. Each of these holds
  its space's
  publication lock throughout, so a session's transaction on that space lands
  after it, and what else differs from a walk in one piece is in
  [the memory protocol chapter](../specs/memory-v2/04-protocol.md), section
  4.11.2. The traversal takes a path of its own for this
  (`SchemaObjectTraverser.traverseInSlices()`), which hands every position
  to a runner that can stop between two of them; `traverse()` and what it
  runs are the same code with the flag on or off.
- **The response in parts.** With the flag on, the response to a watch
  request whose sync takes more than one part of
  `DEFAULT_YIELDED_SYNC_PART_BYTES` (1 MiB) goes to a client that takes a
  sync in parts as that many messages, each cut, prepared and encoded as it
  goes, with the thread given up between them
  (`Connection.#sendSyncInParts()`); the memory protocol chapter, section
  4.11.2, says what keeps the session's syncs in order meanwhile. A client
  that did not advertise `syncPartsV1` is sent the sync whole, as with the
  flag off, and so is a session of a routed connection: a routed host takes
  a split sync's parts back to back and closes its socket on any other
  message between them. Each part
  carries its own schema and label tables and is compressed alone, so the
  sync takes more bytes on the wire than one message would.
- **What it does not reach.** A watch set that moves the views of a session
  that holds some, the whole evaluation a fan-out pass runs for a session it
  owes one, and a `session.watch.add` of a session without views each walk in
  one piece. The last stages its extension over the graph the session holds
  and relies on nothing else running until it is installed, which a walk
  that gives up the thread does not offer; a session with views extends a
  copy. The assembly of a graph's schema documents after its scan, and the
  building of a sync, run in one piece too. The sync of a resume and of an
  effect, and a routed session's response, are encoded and sent without the
  thread given up, in as many messages as the transport's bounds take.
- **Current default and planned end state.** Off. The end state is on, with
  the flag and the walk in one piece of a watch set deleted.
- **Status on 2026-11-30.** Implemented and off by default. Covered in
  `runtime/memory/test/v2-watch-walk-slices.test.ts`,
  `v2-watch-extend-slices.test.ts` and `v2-sync-parts-yield.test.ts` and, for
  the traversal, under
  `visitInSlices()` in `runtime/runner/test/graph-query.test.ts`. A board of
  29,700 documents loads with it on to the same rendered text as with it
  off; a request on another connection during the first walk was answered
  in 17 to 35 ms at the median, against 8 s with it off.
- **Path to removal.** Measure a large board's load with the response going
  in parts, the longest stretch the thread is held and the bytes on the wire
  against one message. Give the routed host split tracking by session
  (`splitPart()` in `runtime/memory/v2/routed-host.ts`), so that a routed
  session's response can go across turns as well. Then, if the load is not
  materially slower, turn the default on; after a release with it on, delete
  the flag, the `watchWalkYield` option, and the branches that walk and send
  in one piece.

## Flag-gated tripwires

Some code paths refuse a value they cannot yet handle, by throwing and naming
what is missing, rather than accepting it and doing something plausible but
wrong. The `FabricInstance` checks in the runner's binding walks are the
recurring example: such a value is a container reached by its codec contents
rather than by property name, and a walk that cannot yet descend one would
otherwise hand it back whole, leaving a binding nested inside it silently
unresolved.

These throws are **discovery instruments**. Each one that fires names a site
that owes work — for a flag-gated site, work the flag needs before it can
graduate — which is more useful than a quiet wrong answer that surfaces later as
corrupted data.

**The invariant that makes this safe rather than merely lucky:** nothing that
reaches one of these throws is believed to be in production use. That is what a
tripwire asserts, and it is what makes refusing the right answer — refusing
costs nothing if nobody is doing the thing, and says so immediately if somebody
is.

The invariant holds in two strengths, and it is worth knowing which one a given
site has:

- **By construction**, where an experiment flag gates the only path that
  arrives. A default configuration never reaches the throw, and any arrival is
  something a flag was deliberately turned on to reach.
- **De facto**, where the value is shipped and ungated and simply has no
  production caller yet. A `FabricError` is exposed to pattern authors
  (`builder/factory.ts`) and reaches these throws with every flag off; the same
  value written from the client reaches `CellHandle.serialize()`'s refusal of a
  `FabricInstance` the same way. Nothing stops such a call being written
  tomorrow. What makes the tripwire safe today is that none exists.

The second is the weaker claim, but it does not fail quietly, and that is the
point. Add a production use of one of these values and the throw fires — at the
moment the use is added, in the change that added it. Three honest ways lead out
of that: implement the handling the throw names, back the use out, or establish
that the site was never one a refusal belonged at and give it the answer it
owes.

That third one is rare and carries the heaviest burden of proof, because it
closes nothing. A site taking it still cannot reach what the value holds; what
changes is that it reports that in a form its caller can act on rather than
throwing. So it is available only where the site has somewhere to put the
report and records it there, and where refusing would cost more than the gap
does — a walk under a subscription that has to keep delivering cannot throw at
all, and a walk that only decides what a path finds is reporting an absence
rather than handing back a wrong value. Reaching for a non-throwing predicate,
on its own, is not this: without the record it is the quiet exemption the next
obligation rules out, and the two are told apart by what the site does with the
answer rather than by which identifier it calls.

`reactive-dependencies.ts` is the worked example. Its `isKeyable()` descends a
`FabricInstance` by property name, because refusing would cost the rest of a
notification's changes and reporting one as having no keys would lose
reachability the walk already reports. The marker above it records what the
descent still misses, which is the record the paragraph above requires.

So the tripwire is its own enforcement, which is why an ungated site is
legitimate. What it is not is a flag, so do not cite this section as though one
stood behind every throw.

Three obligations follow, and they are the reason this is recorded here rather
than at any one of the sites:

- **Adding a feature.** If your change would let a value reach one of these
  throws in a default configuration, you have three options and they are all
  fine: gate the change on an experiment flag, implement the handling the throw
  names first, or do not add the use. What is not an option is shipping the use
  and leaving the throw reachable in production.
- **Adding a throw.** Say which strength it has. A de-facto one is legitimate —
  several exist — but it is a claim about the callers that exist today, so it
  should be made deliberately rather than assumed from this section.
- **Meeting one.** A throw firing is the instrument working, not a defect in it.
  Implement the missing handling at the site it names — for a flag-gated site
  that work _is_ the flag's graduation work — or back out the use that reached
  it, or take the third way above and say in the change why the site owes an
  answer rather than a refusal. What is not on the list is exempting the value
  so the walk stays quiet, and swapping a throwing call for a non-throwing one
  without recording what the site now under-reports is that.

The container question `isWalkableObjectOrArray()` asks is the widest of these
refusals, being reached from around twenty-five walks across `runner` and
`piece`. Its strength at those sites is de facto rather than structural: a
`FabricInstance` can be constructed and handed to any of them. What supports
the claim is that `FabricError` is the one instance with live traffic today —
the fetch builtins store one as a result. Writing one, appending one, reading
one back, replacing one and deleting it were each driven through `Cell` within
a single transaction, and replacing one was driven again across a commit
boundary. Four walks refused something those operations reach, and each now
answers instead: the two stored path reads in `storage/v2-path.ts`, three sites
in `data-updating.ts`, and the shallow structure comparison in
`storage/v2-transaction.ts` that the commit-time reactivity pass feeds. The
last was found only by the cross-boundary replace, which is why the list is a
record of what has been driven rather than a claim about what has not.

Three walks were given the same treatment without a reachable operation to
justify it, and are recorded here as untested rather than measured: `getAtPath`
in `traverse.ts`, `mergeAnyOfMatches` in the same file, and
`sendValueToBindingInner` in `pattern-binding.ts`. `getAtPath` follows the
decision `traverseDAG` states a few hundred lines above it, that this file
cannot fail loudly on an instance yet; the other two keep the refusal.

Worked example: with [`modernCellRep`](#moderncellrep) on, a link is a
`FabricLink` and therefore a `FabricInstance`, so ordinary links reach these
checks and throw. That is expected, and the set of sites it lights up is a
useful part of the remaining work for that flag.

---

## How flags propagate

The environment-backed flags (`EXPERIMENTAL_MODERN_CELL_REP`,
`EXPERIMENTAL_CONTENT_ADDRESSED_SCHEMAS`,
`EXPERIMENTAL_PLAIN_RESULT_RECEIPTS`,
`EXPERIMENTAL_COMPUTED_CELL_IDS`,
`EXPERIMENTAL_LAZY_MATERIALIZATION`,
`EXPERIMENTAL_READER_SCHEMA_PRECEDENCE`,
`EXPERIMENTAL_SERVER_EXECUTION`, `EXPERIMENTAL_LOCAL_FOLD`) reach the runtime
through the
deployed processes. The runtime-only flags (`commitPreconditions`, the CFC
dials) reach it only through the `RuntimeOptions` passed to `new Runtime(...)`.

All first-party processes build their `RuntimeOptions` through a construction
preset in
[`runtime/runner/src/runtime-presets.ts`](../../runtime/runner/src/runtime-presets.ts),
and the environment-backed flags reach the runtime through the one canonical
mapping, `experimentalOptionsFromEnv`, in
[`runtime/runner/src/experimental-posture.ts`](../../runtime/runner/src/experimental-posture.ts). That mapping accepts
exactly `"true"` and `"false"`: an unset variable stays `undefined`, which the
runtime reads as "use the built-in default", and any other value is ignored with
a warning. (The distinction between unset and an explicit `false` matters,
because an explicit value overrides a built-in default that happens to be on.)

### Server-side (Deno processes)

```
Server Process (Deno)
  |
  +-- ENV: EXPERIMENTAL_* = "true" | "false"
  |
  +-- runner/experimental-posture.ts --> experimentalOptionsFromEnv(Deno.env.get)
  +-- toolshed/runtime-options.ts --> runtimePresets.productionServer({ experimental, ... })
  +-- toolshed/index.ts           --> new Runtime(toolshedRuntimeOptions(...))
```

The CLI is not a server-side process. `cf`, the pieces controller behind it,
the agents host and the GitHub connector host are clients of a deployment
rather than part of one, and
they resolve their posture from that deployment first — the environment
supplies their overrides, not their starting point. Their wiring is
[Clients that are not built alongside their
server](#clients-that-are-not-built-alongside-their-server). The CLI's
LOCAL modes (`cf test`, `cf check`) run against storage of their own, have
no deployment to ask, and do read the environment alone, through this same
mapping. `cf test` then applies the first-party default where the
environment leaves `serverExecution` unset, and on the ON arm hosts the
serving loop a deployment would run.

### Browser-side (build-time defines)

Browser-side flags are baked at build time and carried to the web worker
that hosts the runtime; changing one means rebuilding and redeploying the
shell. The exception is the flags `SHELL_FLAG_SOURCES` gives the deployment,
the server-execution arm and view-scoped replication among them, which the
shell adopts from its deployment where the define leaves them unset: see
[Clients that are not built alongside their server](#clients-that-are-not-built-alongside-their-server).

```
Build Time (shell)
  |
  +-- ENV: EXPERIMENTAL_* = <value>
  +-- felt.config.ts   --> esbuild define: $EXPERIMENTAL_*
  +-- src/lib/env.ts   --> EXPERIMENTAL (parsed via the canonical parser)
  |
Browser (main thread)
  +-- lib/deployment.ts --> the page's <meta name="cf-deployment">, else /api/meta
  +-- views/RootView.ts --> RuntimeInternals.create({ ..., experimental: experimentalForDeployment(deployment.experimental) })
  +-- RuntimeClient.initialize(transport, { ..., experimental })
        |  postMessage (IPC), InitializationData carries experimental + CFC dials
        v
Browser web worker
  +-- runtime-client/src/backends/runtime-processor.ts
        --> new Runtime(runtimePresets.browserWorker({ experimental, cfcEnforcementMode, cfcFlowLabels, ... }))
```

The browser is also the one place a CFC dial is host-controlled at
construction: the `browserWorker` preset takes `cfcEnforcementMode` and
`cfcFlowLabels` from the shell's initialization data.

### Clients that are not built alongside their server

The shell disagrees with its server only by explicit define: toolshed bakes
the defines and serves the bundle, so the two ship one posture per deploy.
One shell build is served by every deployment, though, so a flag that
deployments sharing a build set differently cannot be a define alone. Those
flags are the ones `SHELL_FLAG_SOURCES` in `deployment-meta.ts` gives the
deployment: a compiled toolshed publishes them, out of the
posture it publishes on `/api/meta`, in the `<meta name="cf-deployment">`
element of the page it serves, beside the memory URL, and the shell adopts
them from the page, or from `/api/meta` when the page states nothing or came
from another origin, with the same `adoptServerExperimentalOptions` rule as
the clients below: an explicit define wins, otherwise the deployment's value,
otherwise the built-in default. Every other client is installed, deployed, or
checked out on its own
schedule — the `cf` binary, the pieces controller a FUSE mount opens, the
agents host, the GitHub connector host — and
the environment they read
belongs to whoever launched them, not to the deployment they talk to. Left
there, the operator has to know a deployment's flags and set them by hand, and
nothing reports it when they do not.

These clients take the posture from the server instead. Each one calls
`settingsForDeployedClient` in place of `experimentalOptionsFromEnv` before
constructing its `Runtime`:

```
cf / pieces controller / agents host / github host
  |
  +-- GET <apiUrl>/api/meta  --> { experimental: { <flag>: <boolean>, ... },
  |                                memoryUrl: <origin> | null }
  |     the posture the SERVER runs at, and where its clients open Memory
  |
  +-- runner/deployment-meta.ts --> settingsForDeployedClient()
  |     experimental: explicit EXPERIMENTAL_* > server declaration > default
  |     memoryHost:   the published memory URL, else apiUrl
  |
  +-- runtimePresets.remoteClient({ experimental, memoryHost, ... })
```

What the server publishes is the posture its constructed `Runtime` resolved —
built-in defaults and preset resolution included, not a second reading of its
own environment that could disagree with the first — flattened at
publish. A flag the server left unresolved is omitted, and a server
that has no `Runtime` yet publishes `experimental: null`; a client reads
either as "this deployment said nothing" and keeps its own default. A fetched
posture record that declares no `readerSchemaPrecedence` or `agentBuiltin`, or
a meta document with no `experimental` field at all, uses the corresponding
legacy `false` for those flags. An older server runs strict schema combining
and refuses agent requests, so this preserves its posture for newer clients.
An explicit `experimental: null` means a current server has no posture yet and
leaves the built-in defaults in force (`parseServerExperimentalOptions` draws
the line). For every other flag, absence of a declaration is not a declaration
of `false`.

A serving toolshed runs two kinds of runtime, and what it publishes is the
posture it SERVES at. The generic runtime it constructs for webhook pattern
execution supplies the base; under server-execution the per-space serving
runtimes force `serverExecution` on top of it (`SERVING_RUNTIME_EXPERIMENTAL`
in
[`runtime/toolshed/lib/server-execution.ts`](../../runtime/toolshed/lib/server-execution.ts),
the one place it is written), and that overrides the base for as long as the
serving loop runs. Every other flag reaches both runtimes from the same
environment, so the base already carries it.

Three rules govern what a client does with a declaration:

- **An explicit `EXPERIMENTAL_*` still wins.** It outranks the declaration:
  it is the documented rollback lever and how CI pins a lane, and a server
  able to overrule it would leave neither mechanism working. Setting one is
  also how you disagree with a deployment on purpose.
- **Only a server-authoritative flag is adopted.**
  `EXPERIMENTAL_FLAG_AUTHORITY` in
  [`runtime/runner/src/experimental-posture.ts`](../../runtime/runner/src/experimental-posture.ts)
  classifies every flag as `"server"` or `"client"`, type-gated the same way as
  the environment mapping, so a new flag does not compile until someone decides
  whether a `cf` binary follows the deployment on it. Every flag is `"server"`
  today: each is visible in what gets written, in what the server admits, or in
  which side runs the compute. `"client"` is for a flag that gates a purely
  in-process experiment — over-adopting costs nothing, while a client
  diverging where it should not is a silent corruption, so classify toward
  `"server"` when the answer is not obvious.
- **A client adopts only flags it knows.** The declaration is read through an
  allowlist of this build's own flags, and only boolean values: a key from a
  newer server is ignored as a matter of course, and a malformed value is
  dropped with a warning rather than coerced.

`CF_ADOPT_SERVER_FLAGS=false` turns the whole mechanism off for one process,
for the case where a deployment publishes something a client cannot run and you
do not yet know which flag it is. Per-flag `EXPERIMENTAL_*` overrides are the
answer when you do. The client still reads `/api/meta`, which also names the
memory URL a deployment with a memory router publishes (`MEMORY_PUBLIC_URL` in
[the configuration reference](./CONFIGURATION.md#memory-store)).

A server that returns 404, 405 or 410, as one without the route does, has said
it publishes nothing: there is no posture and no memory URL to adopt, and it is
not asked again. Any other failure leaves the document unread, and the posture
then falls back to the environment and Memory to the API URL, with a warning
that names it. The posture's fallback is also logged at error level (logger
`deployment-meta`, key `posture-unread`), naming why the read failed and what
the client runs on instead, because such a client can sit on the other
server-execution arm from its server while its real work goes on succeeding.
`CF_ADOPT_SERVER_FLAGS=false` omits that error, since such a client does not
take the posture anyway. A transient failure (the server is unreachable, or it
returns 408, 429, 502, 503 or 504) is asked again first: three attempts in all,
a quarter of a second and then a second apart. A failure that would come out the
same, such as a 401, a 403, a 500 or a body that is not a JSON object, is not
asked again.

A request stays outstanding until the server responds, since a slow server's
answer is the posture the client needs. At five seconds that is logged at error
level (key `read-slow`), and the client holds its startup for the answer. When
a document arrives after that error or after a failed attempt, a warning (key
`read-late`) says how long it took. A server that says nothing ends the whole
read, retries included, at 60 seconds (`DEPLOYMENT_RESPONSE_BOUND_MS`), having
been asked once, and the client then takes
the fallback above and goes on to its health check. `Runtime.healthCheck` has
the same bound, and a host with no response by then counts as unreachable, so
that server fails with `Could not connect to "..."`, 120 seconds after the
client asked. A server that refuses the connection fails in about 1.25 seconds.
[A deployed client's wait on its
server](./waiting-in-tests-rationale.md#a-deployed-clients-wait-on-its-server)
says what those bounds are measured from.

A redirect that leaves the API URL's
deployment (anything but its own origin, or the same host on https where the
API URL names http) still gives the posture, as before, but no memory URL; a
warning names where the redirect ended.

A caller whose startup can be cancelled passes its `AbortSignal`, and the
request carries it, joined with the read's bound. An aborted signal is
the one failure that does not resolve to the environment: it throws the abort
reason, because the caller has stopped wanting settings at all.

Presets that run against local emulated storage — `cf test`, `cf check`, the
pattern harnesses — have no server to ask and keep reading the environment
alone.

The adoption happens before `new Runtime(...)`, not at the memory handshake,
even though `hello`/`hello.ok` already carries capability flags in both
directions. Flags such as `modernCellRep` reach ambient control points inside
the constructor, before the transport connects, so a handshake-time value
would arrive after the process had already committed to a serialization. The
handshake's job stays what it is: refusing a connection whose peer resolved a
wire contract differently — which, for a client that adopts, is a mismatch
that should no longer arise.

### A server that follows another deployment

A client that talks to two servers can run only one posture, so the two
servers have to run the same one. A local toolshed whose client also talks to
a hosted deployment is the case: Loom's runs beside its owner's hosted home.
Such a toolshed follows the hosted deployment's posture. Whoever starts it
reads the deployment's `/api/meta` and passes its `experimental` object, as
JSON, in `EXPERIMENTAL_FOLLOWED_POSTURE`. The toolshed resolves every flag it
reads, for its own runtime, its serving runtimes and its memory route, with
`experimentalOptionsWithFollowedPosture`: an explicit `EXPERIMENTAL_*` wins,
otherwise the followed posture's value for a `"server"` flag, otherwise the
default, the rule `adoptServerExperimentalOptions` applies for a client. As
for a client, a followed posture silent on `readerSchemaPrecedence` or
`agentBuiltin` is an older deployment's and gives each the legacy `false`,
and a followed posture of `null`, which a deployment publishes before its
Runtime exists, adopts nothing. The toolshed then publishes the posture it
resolved, so its own clients adopt the followed deployment's flags in turn.
Any other value that is not a JSON object stops the toolshed from starting. The toolshed does not fetch the posture itself:
the launcher decides what to do when the deployment cannot be reached, for
instance starting with the last posture it saw.

## Enabling flags locally

Set the environment variables before building the shell (for browser-side flags)
and before starting the server (for server-side flags):

```bash
# One flag, build and run.
EXPERIMENTAL_EXAMPLE_NAME=true deno task dev

# Several flags.
EXPERIMENTAL_EXAMPLE_NAME_1=true \
EXPERIMENTAL_EXAMPLE_NAME_2=true \
deno task dev
```

Use exactly `true` or `false`. Values like `1`, `yes`, or `TRUE` used to be
coerced (and, before the mapping was unified, in opposite directions in
different processes); they are now ignored with a warning, leaving the built-in
default in place.

For the runtime-only flags and the CFC dials there is no environment variable;
enable them by constructing the `Runtime` with the option set (which is how the
tests exercise them). To advance a CFC dial for every first-party process at
once, change its value in `coreOptions` in
[`runtime/runner/src/runtime-presets.ts`](../../runtime/runner/src/runtime-presets.ts).
For the enforcement mode in the interactive tools, use `CF_CFC_MODE`.

## Verifying flags are working

When any experimental flag is explicitly overridden, the `Runtime` constructor
logs it on startup (`serverExecution` only where it differs from the
first-party default), for example:

```
Experimental flag overrides: modernCellRep=true
```

- Server-side: look in the toolshed log.
- Browser-side: look in the browser developer console (the message comes from
  the web worker that hosts the runtime). You can also inspect the
  `EXPERIMENTAL` export from `runtime/shell/src/lib/env.ts` in the console to
  see the baked-in values.

The dedicated plumbing test checks that constructing and disposing a `Runtime`
sets and resets the ambient flag state correctly:

```bash
cd runtime/runner
deno test --allow-ffi --allow-env --allow-read test/experimental-options.test.ts
```

A second test, `runtime/runner/test/runtime-presets.test.ts`, is a conformance
golden: it pins the full `RuntimeOptions` each preset produces, including the
`coreOptions` CFC pins, and the exact value each environment variable parses to
through `experimentalOptionsFromEnv`. Any change to the fleet-wide posture or
the env mapping shows up as a diff in that one file.

Both tests pass as of 2026-07-08. They exercise the flag plumbing and the
per-preset posture, not the full behavior of every feature under every flag
combination; the per-feature test matrices live with each feature's specs (for
example under [`docs/specs/scheduler-v2/`](../specs/scheduler-v2/) and the CFC
design docs).

## Implementation details

The Category 1 flags are declared as the `ExperimentalOptions` interface in
[`runtime/runner/src/runtime.ts`](../../runtime/runner/src/runtime.ts). The
`Runtime` constructor merges the provided flags with the built-in defaults —
the per-flag defaults live in the summary table above and each flag's
section, not in a second list here — propagates each one to its ambient
control point, and then reads the effective state back so that
`runtime.experimental.*` reflects what is actually in effect. A flag the
runtime consumes from its own instance, with no ambient control point, takes
its default from `applyLocalExperimentalDefaults()` in
[`runtime/runner/src/experimental-defaults.ts`](../../runtime/runner/src/experimental-defaults.ts).
A flag's default can change what the compiler builds from a pattern's source,
so `deno task check-cause-assignments` compiles on any change to that module
([`automated-gates.md`](automated-gates.md)), and a changed default is held to
the cell numbering an unchanged pattern already has.

First-party construction config is centralized in
[`runtime/runner/src/runtime-presets.ts`](../../runtime/runner/src/runtime-presets.ts),
while flag parsing, environment mappings, each flag's authority and the rule
for adopting a server's posture live in
[`runtime/runner/src/experimental-posture.ts`](../../runtime/runner/src/experimental-posture.ts).
A deployed client reads `/api/meta` through `settingsForDeployedClient` in
[`runtime/runner/src/deployment-meta.ts`](../../runtime/runner/src/deployment-meta.ts),
which returns both the posture it adopts and the memory URL the deployment
names. The browser-safe `@commonfabric/runner/experimental-posture` and
`@commonfabric/runner/deployment-meta` exports provide those functions to
standalone hosts without loading the runtime implementation.
`runtime-presets.ts` re-exports the posture functions. The modules use these
registries:

- `EXPERIMENTAL_ENV_VARS` is
  the single environment-variable mapping for `ExperimentalOptions`, typed as
  `Record<keyof ExperimentalOptions, string |
  null>`, so every flag must be
  listed there (a real env var name, or `null` for "programmatic-only").
  `experimentalOptionsFromEnv` reads it.
- `RUNTIME_OPTION_KEYS` is an exhaustive, compile-checked registry of every
  `RuntimeOptions` key (including the CFC dials). Adding a new option to
  `RuntimeOptions` without registering it there is a compile error, which forces
  a decision about how each preset treats it.
- `coreOptions` holds the shared first-party posture (today, the CFC pins) that
  every preset composes.
- `EXPERIMENTAL_FLAG_AUTHORITY` classifies every flag as `"server"` or
  `"client"` for a client that is not built alongside its server, typed the same
  way, so a new flag forces that decision too.
  `settingsForDeployedClient` resolves one client's posture through it; see
  [Clients that are not built alongside their
server](#clients-that-are-not-built-alongside-their-server).
- `SHELL_FLAG_SOURCES` in `deployment-meta.ts` places every flag as `"build"`
  or `"deployment"` for the shell, typed the same way, so a new flag forces
  the decision whether one shell build follows the deployment on it.
  `SHELL_DEPLOYMENT_FLAGS` is the `"deployment"` entries; a compiled toolshed
  publishes those in the page it serves and the shell adopts them.

- Only one set of experimental flags is active per JavaScript context at a time.
- In the browser the web worker is a separate JavaScript context, so its flags
  are independent of the main thread.
- For most flags, creating a new `Runtime` overwrites the ambient config and
  disposing it resets to the defaults. Two exceptions: `serverExecution`'s
  enabler is an OWNED refcounted claim — acquired at construction, released
  by that runtime's dispose (or its throwing construction) — so a co-hosted
  runtime's dispose cannot lift another's live claim; and
  `readerSchemaPrecedence` is construction-set only — dispose leaves it
  standing, since serving runtimes are per-space and idle-disposed.

---

## Appendix A: Removed and never-shipped flags

These are recorded so that references to them elsewhere in the tree do not send
a future reader hunting for a flag that no longer exists.

### `INGEST_SELF_SERVE_ENABLED` (removed)

Gated the ingest-channel control plane
(`/api/spaces/:space/ingest-channels/*` and `/api/ingest-channels/list`),
through which a user holding their own identity key mints, lists, rotates,
and revokes ingest channels for spaces they own. Added by Alex Komoroske in
the self-serve ingest channels change; implemented and OFF by default
throughout its life. Removed in the change that holds a gmail channel's
mailbox binding in its registration (2026-10-09): the control plane is
mounted unconditionally, and the environment variable is ignored. The gate
existed because a mint hands out a capability that outlives the trust
conditions that authorized it, and a legacy named space's key once derived
from a public passphrase, so a planted OWNER grant on such a space could
have minted. It was retired because a planted OWNER grant already carries
every power over the space that mint confers and more, and what mint adds,
survival of the channel past the grant's removal, is bounded by the
channel's hard expiry, by the space's current owner listing and revoking
foreign channels, and by `retire-ingest-channels`. The same `ingestGate`
middleware still fronts the Gmail push route, on whether a push service
account is configured. The feature's design is
[`self-serve-ingest-channels.md`](../features/self-serve-ingest-channels.md).

### `remoteEchoBreaker` / `EXPERIMENTAL_REMOTE_ECHO_BREAKER` (removed)

Gated the scheduler's remote-echo breaker, which bounds a reactive
computation that keeps rewriting a document it reads, re-triggered each time
by another writer's change to that same document
([plan](../plans/scheduler-remote-echo-breaker.md)). Added off by default in
#8587 (2026-10-08). The browser shell bakes experimental flags in at build
time and had no define for it, so the flag could not reach the browser tabs
where the loops it bounds run. It was deleted on 2026-10-09 to keep the
runtime's configuration small: the breaker runs unconditionally, and its
trips and clears are reported, best-effort, over each space's memory session
to the health route (`sessionReports`, memory protocol §4.14), which is where
its behavior is judged.

### `persistentSchedulerState` / `EXPERIMENTAL_PERSISTENT_SCHEDULER_STATE` (removed)

Persisted the scheduler's observations to durable storage through memory-v2
and used them to rehydrate scheduler state after a restart, with a live
extension (incremental observation adoption) that let one client adopt
another's committed action runs. Added by Bernhard Seefeld in #3646
(2026-05-28); implemented and OFF by default throughout its life. Deleted by
server-execution v2 Phase 1 stage C (2026-08-04): the flag, its ambient
control point, the hello negotiation, the `scheduler.snapshot.list` RPC, the
commit-carried observation payload, and the seven observation tables all
left the tree, and the persisted form was REPLACED by the `scheduler_basis`
index ([`serving-loop.md`](../specs/server-side-execution/serving-loop.md)
§3b) — ids + seqs only, written by the serving loop when it lands. A store
that had opted in lost warm start once at the migration, by design; old
clients take the hello-degrade path (a server advertising nothing to
negotiate reads as "state absent, run fresh"). The archived specs:
[`persistent-scheduler-state.md`](../history/specs/persistent-scheduler-state.md),
[`per-doc-rehydration-persisted-form.md`](../history/specs/scheduler-v2/per-doc-rehydration-persisted-form.md),
[`incremental-observation-adoption.md`](../history/specs/scheduler-v2/incremental-observation-adoption.md).

### `eagerSourceAnnotation` / `EXPERIMENTAL_EAGER_SOURCE_ANNOTATION` (removed)

This flag gated the eager per-primitive stack capture and source-map walk that
populated debug `fn.src`. It was removed when builder source positions moved to
the compiler-generated `BuilderSourceSitesV1` sidecar: source locations are now
recorded once at compile time, persist with compiled module bytes, and are
served through a debug-only `WeakMap`. There is no runtime source-resolution
work left to gate, and identity, authorization, and scheduling remain
independent of `fn.src`.

TODO(gideon): drop this entry once no shell development build still in
circulation sets the flag. It is the one entry in this appendix that no
reference in the tree points at, so it earns its place only for the developer
whose local environment or deploy config still carries
`EXPERIMENTAL_EAGER_SOURCE_ANNOTATION` — the flag was environment-settable and
defaulted on in shell development builds, so those values outlive the code.
Once that has aged out, this entry is pure history and belongs in neither this
document nor any other.

### `systemPatternAutoUpdate` / `EXPERIMENTAL_SYSTEM_PATTERN_AUTOUPDATE` (removed)

The gate on rolling a same-toolshed system-source pattern forward in place.
Following a piece's source origin is no longer a deployment posture: it is what
opening a piece does, for every piece, described by
[`docs/specs/piece-source-lifecycle.md`](../specs/piece-source-lifecycle.md).
Nothing reconciles a piece nobody opened, so there is no fleet-wide behavior
left for a flag to select. `EXPERIMENTAL_SYSTEM_PATTERN_AUTOUPDATE` is ignored
wherever it is still set.

### `systemPatternAutoUpdateHome` / `EXPERIMENTAL_SYSTEM_PATTERN_AUTOUPDATE_HOME` (removed)

The second gate that held the **home** root (home.tsx) out of the system-pattern
update while the stable-addressing question was open: the home root carries real
user data (favorites, journal, the spaces list), and an in-place roll had to be
proven state-preserving first. `home-golden-replay.test.ts` pins exactly that
(seed representative home data, roll N→N+1 in place, prove every list
survives), and the 2026-07-21 estuary incident — a runtime migration bricking
every old-generation home root with no self-repair path because this flag was
off — made the cost of the extra gate concrete. Removed at the flag owner's
direction; the home root follows its origin like every other piece.

### `schedulerHistoricalMightWrite` (removed)

An `ExperimentalOptions` flag that preserved the scheduler's cumulative
"historical might-write" tracking for dependency scheduling, instead of the
current-known write set. It was confirmed deletable on 2026-06-11 and has been
removed from the code; under scheduler-v2's static write surface the writer map
is fixed at registration, so the discovered write history is obsolete. Several
scheduler-v2 spec documents still mention it as part of their migration history.

### `esmModuleLoader` / `CF_ESM_MODULE_LOADER` (removed)

The flag that selected the ESM module-record loader during the content-addressed
module-loading rollout. (An early draft of the plan called it
`EXPERIMENTAL_ESM_MODULE_LOADER`.) It was defaulted on, and then the flag and
the whole-bundle loader and cache it switched away from were all removed; the
ESM module-record loader is now the only loader. See
[`docs/history/specs/module-loading-implementation-plan.md`](../history/specs/module-loading-implementation-plan.md),
whose status header records the removal.

### `modernDataModel` / `MODERN_DATA_MODEL` (removed)

The flag that selected the fabric data model during its rollout. It was a
memory-config flag with a matching environment variable, carried in the memory
protocol's flag set so that peers agreed on which encoding was in use, and it
bifurcated cell-storage behavior along with the tests that pinned it — interned
symbols and the special numbers among them — for as long as the two encodings
coexisted. It ran from March 2026 until #3821 removed the environment variable
and the memory-config flag together; the fabric data model is now the only one.

[`docs/history/specs/persistent-scheduler-state/implementation_notes.md`](../history/specs/persistent-scheduler-state/implementation_notes.md)
cites it as the worked example of how to plumb a flag through the runtime,
shell, toolshed, and CLI, which is the pattern the persistent-scheduler-state
flag then followed.

---

### `markedSplicesV1` / `MEMORY_MARKED_SPLICES` (removed)

Gated whether a memory server advertised `markedSplicesV1` in `hello.ok`, so
that its clients sent a change to a long array as marked splices (`pinned` on
the `splice` op) instead of a `replace` at every shifted index. On the Topics
board, a new topic at the head of the 3,270-entry index went from 711,556
bytes of operations to one splice of 253. Added by Gideon Wald, with Bernhard
Seefeld's ruling, in #9982 (2026-11-20). It was off by default so that a
deployment turned it on only once every serving worker that may read its rows
read the mark (readers before writers). A serving worker of an older build
reads a stored marked splice as overwriting nothing, and under server
execution can let a delayed handler's write land over the change it stands
for. Removed once Estuary ran with it on: a server of this build advertises
the capability unconditionally (`getMemoryProtocolFlags()`), and toolshed
ignores the environment variable. The capability itself stays. A client
builds a commit with marked splices only on a connection that advertises it,
and checks again at the commit's first send, so a commit first sent to a
server that predates marked splices goes per index. A commit already sent
goes again unchanged after a reconnect, whatever the new connection
advertises, so that the store can answer it as the commit it took. Such a
resend reaches a server that predates the mark only after a rollback past it,
which under server execution a deployment must not make
([08-conflict-granularity.md](../specs/memory-v2/08-conflict-granularity.md)).

## Appendix B: Related toggles that are not experimental flags

The sweep that produced this registry also turned up toggles that look like
flags but gate operational, debugging, build, or test behavior rather than the
rollout of an in-progress feature. They are intentionally out of scope here; the
general configuration reference is
[`docs/development/CONFIGURATION.md`](./CONFIGURATION.md). Recorded so a future
sweep does not mistake them for missing experimental flags:

- **`CF_CFC_MODE`** — sets `cfcEnforcementMode` in the cf-harness and the fuse
  mount. It is the way to drive the enforcement dial in those tools, not a
  separate flag.
- **Shell debugging and preference toggles** (localStorage):
  `forwardWorkerConsole` (forward the web worker's console to the main thread),
  `telemetryEnabled` (browser OpenTelemetry), `showDebuggerView`,
  `themePreference`.
- **Runner diagnostics** (environment): `CF_TRAVERSE_CAPTURE`,
  `CF_TRAVERSE_CAPTURE_MAX`, `CF_TRAVERSE_DIAGNOSTICS`. What each one does is in
  [the configuration reference](./CONFIGURATION.md#runner-diagnostics).
- **CLI controls** (environment): `CF_EXEC_SHEBANG`, `CF_CLI_TRACE_TIMINGS`.
- **`CF_ADOPT_SERVER_FLAGS`** — set to `false` to stop a client that is not
  built alongside its server from adopting that deployment's posture, leaving
  it on its own environment. An escape hatch over the mechanism, not a flag
  over a feature; see
  [Clients that are not built alongside their
server](#clients-that-are-not-built-alongside-their-server).
- **Operational and build toggles**: `RATE_LIMIT_TRUST_FORWARDED_FOR`
  (deployment topology, not a feature dial — see CONFIGURATION.md),
  `MEMORY_ACL_MODE` (`off` / `observe` /
  `enforce` space-access policy), `MEMORY_DUMP_ENABLED` (state-inspector dump
  endpoint), `OTEL_ENABLED`, `PRODUCTION` (shell build mode). ACL mode is a
  permanent deployment policy ladder, not an experimental runtime feature.
- **Test controls**: `TEST_LLM`, `TEST_HTTP`, and the integration-test
  environment variables (`HEADLESS`, `PIPE_CONSOLE`,
  `CFC_BROWSER_PROFILE_COUNT`, `CF_WAITFOR_DELAY_MS`).

### `MEMORY_MINIMUM_CLIENT_GENERATION` (disabled)

**Status (2026-10-26):** client retirement is disabled. The memory server has no
admission decision based on client attribution. Its deprecated
`minimumClientGeneration` option accepts only omission or `0`; Toolshed's
`MEMORY_MINIMUM_CLIENT_GENERATION` accepts only unset or the exact string `0`.
Other values refuse startup, so a configuration change cannot enable retirement.
Attribution remains active. Producers retain a reserved `generation: 1` report
field for compatible readers; readers also accept reports that omit it. The
field has no admission meaning.

Any replacement retirement mechanism needs a runtime-wide update state that
survives replacement sessions, user guidance for updates and unconfirmed writes,
and tested behavior through reconnects, repeated reads, and navigation. See
[client attribution](../../runtime/memory/README.md#client-attribution).

## Compiled row host

The compiled-row fixture server accepts `measure_exports: true` in its private
`peers.json` configuration. This logs the selected export statement's loaded
row count, VM steps, and full-scan steps to local stderr for transport tests.
The option defaults to false and changes neither the peer response nor export
authorization.

The single-space executable accepts `--private-http-dir DIRECTORY` to serve its
ordinary HTTP API on a Unix socket. The directory requires owner-only access.
The fixed port supplies the logical origin and cookie name. With
`--operator-dir DIRECTORY`, a separate private socket accepts artifact
installation and reports work counts. The default is a loopback HTTP listener
with operator access disabled. These options belong to the experimental host
in `runtime/core/server`.

The compiled-row host's `CF_ROW_LOOPBACK_EFFECT_FIXTURE` setting enables a
named test capability for one loopback endpoint and a dedicated fixture
database. Its optional `pause_scheduled` field pauses automatic delivery
while retaining ordinary durable admission. Restart fault tests use the field
to verify queued work before enabling the worker. Regular fixture runs omit
it.


The local compiled-row host reads its startup artifacts from the catalog selected
by `CF_ROW_CATALOG`. Its default is the catalog produced by the workspace build.
The executable's `--catalog-path` prints the selection. On reopen, saved
partition settings must match the catalog.

`CF_ROW_RELEASE` starts the compiled-row host with the executable, catalog, and
browser assets pinned by a packaged release. The release catalog and
`CF_ROW_CATALOG` are mutually exclusive. `CF_ROW_IMPLEMENTATION` selects an
absolute path for the request-time implementation tracker, which defaults to the
tracker shipped with the release or maintained in the checkout. See
[Package and run a release](../../runtime/core/server/README.md#package-and-run-a-release).
