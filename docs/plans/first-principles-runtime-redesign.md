# First-principles fast runtime redesign

**Status:** proposed clean-room architecture and Phase 0 validation plan.

Common Fabric executes agent-authored reactive multiplayer programs
(**patterns**) whose information flows are governed by Contextual Flow Control
(CFC) and whose state transitions aim for an attested, verifiable append-only
execution log. Today, pattern logic accounts for roughly `0.1%` of wall-clock
execution time; the remaining `99.9%` goes to runtime machinery shaped around
what language models could reliably emit two years ago: arbitrary JavaScript
closures evaluated inside SES compartments, untyped JSON document envelopes
re-validated against recursive JSON Schemas on every read and write, durable
SQLite persistence of every intermediate `computed` value and virtual-DOM node,
and dynamic per-transaction CFC path walks.

This plan designs a replacement runtime architecture from first principles with
**performance as the primary design criterion**, holding **CFC soundness** and
**multiplayer reactivity** fixed as non-negotiable invariants and preserving a
clean path to **verifiable execution logs and hardware/software attestation**.

---

## The short version

1. **Compile Common Fabric TypeScript (CTS) ahead of time into visible algebra
   plus pooled linear-memory WASM.** Keep a strict, total, cast-free TypeScript
   and JSX authoring dialect (**CTS**) checked by a warm native type-checker
   frontend and lowered ahead of time into a content-addressed
   **`ArtifactBundle`** containing two substrates:
   - **`GraphIR`**: a typed relational and dataflow operator graph (projections,
     equi-joins, anti-joins, `BoundedFixpoint` reachability, label-stratified
     aggregates, `topK` windows, `EndorsedCallGate` boundaries, reactive query
     and command outbox sinks, static CFC label equations, `writeAuthorizedBy`
     manifests, and `UiSurfaceManifest` descriptors) that the storage engine
     and scheduler optimize, fuse, and share across viewers.
   - **`ComputeWASM`**: deterministic, fuel-bounded WebAssembly Core 2.0
     kernels operating over a per-call bump-allocated arena (`O(1)` reset +
     high-water-mark zeroing, zero GC) with an in-WASM transactional write-back
     overlay and a pure, deterministic host intrinsic table (`fabric_pure_v1`
     for UTF-16/UTF-8 strings, linear-time RE2 regexes, WHATWG URLs, JSON, and
     pinned-tzdb `Temporal`). Pooled by `ArtifactHash` per worker thread, this
     eliminates SES compartment crossings (`355 µs` $\to$ `< 40 ns`) and
     load-time JS AST re-verification (`55.4 ms` $\to$ `< 0.5 ms`).
2. **Separate owned entities from stand-off assertions.** Replace monolithic
   mutable JSON arrays with two orthogonal storage primitives: single-owner
   typed **Entities** and multi-issuer **Assertions** (typed directed claims
   and stand-off **Aspects**) targeting identity-only `ComparableCap<T>`
   handles. Reference-acquisition and selection confidentiality propagate into
   assertion existence labels; relation schemas declare explicit CFC §8.17
   `skipPolicy` (`"forbidden"` vs. `"audited"`) and route confidential
   assertions to per-principal `.uhot`/`.uvlog` partitions so backlinks,
   membership sets, and third-party annotations require zero target write
   authority, never poison public counts or `fail`-mode reads, and preserve
   column-exact provenance.
3. **Split the verifiable commit log from a binary tuple MVCC store with
   two-stage interned CFC labels.** Record history in reapable hash-chained
   commit headers (`space.vlog`) with checkpoint-amortized 160-bit natural-key
   arity-16 PATRICIA radix commitments over canonical 256-bit
   `LabelTripleDigest`s. Serve live reads from cache-aligned 16-byte slot
   directories in copy-on-write B+Trees (`space.hot`) backed by a `128 B`
   inline / `16 KB` slotted page arena / memory-first timing-normalized CAS /
   chunked Fugue text B-tree hierarchy. Intern structural `SlotLabelRecord`s
   to `u32` IDs (factoring `Expires(t)` timestamps and value-version witnesses
   out of the interner) and evaluate location-scoped value-intrinsic exchange
   rules via `TrustGate` CNF atoms + `boundaryProfileId` flow caches returning
   `validUntilSec` deadlines.
4. **Persist only irreplaceable facts; run label-stratified differential IVM on
   the server and view-Z-set sync to clients.** Never write deterministic
   derivations or UI trees to `space.vlog`. Persist only authored state,
   settled external sink receipts, and cross-boundary declassification or
   attestation certificates (**Tier 0**). Maintain shared `PerSpace` pipelines
   on the server via `(groupKey, existenceConfId)` stratified aggregates and
   `EffectiveMask(u, Op)` clearance equivalence classes (**Tier 1**), streaming
   `ViewRowInsert`/`Patch`/`Retract` Z-set deltas (plus zero-commit cleared
   WebSocket token streams for live 60 fps LLM output) to browser replicas that
   own `PerSession` state and compiled DOM slot bindings (**Tier 2**).
5. **Verify trusted UI gestures via live witness-cone watermarks and separate
   branch-global revocations from per-branch policy ratchets.** Verify
   `SignedGestureAttestation`s in `< 5 µs` by checking
   `lastChangeSeq <= renderSeq` across the surface's live **Point-Witness Read
   Cone** (plus lock-free foreign-space `VerifyReceiptFresh` checks and
   top-layer `<dialog>` / geometry-stationary Trusted Chrome). Keep
   `AuthorityEpochLedger`, domain-gated `LinearNullifierSet`, and post-send
   `PermanentEgressJournal` branch-global in `space.sec` (journaled in `space.vlog` with
   `(effectiveFromSecSeq, revokedAtSecSeq)` intervals for *then*-vs-*now* audit
   replay), while keeping `DeclaredPolicyRatchet` and `WriteAuthBindings` in
   per-branch CoW B+Trees so `setsrc` rehearsal branches never mutate live
   `main`.

---

## Measured baseline: where time and memory go today

Measurements taken on the current runtime (`Deno 2.9.8`, `Apple M5 Max`,
`enforce-strict` CFC posture) alongside production and benchmark profiles
establish five structural taxes that dominate execution:

| Workload / microbenchmark | Measured today | Dominant cost center |
| --- | --- | --- |
| `default-app-note-create` (`0` / `32` / `128` notes) | `25.9 ms` / `47.1 ms` / `88.6 ms` | $O(N)$ parent array rewrite, full-array JSON Schema re-traversal, `deepFreeze`, content hashing |
| `Topics` 50 sequential creates (CPU profile) | `284 ms` $\to$ `891 ms` per create | Pattern JS is `0.1%` (`0.6 ms`); JSON wire codec (`16%`), SQLite/queries (`13%`), `traverse.ts` (`12%`), `deepFreeze` (`10%`), `comparePaths` (`7.5%`), `hashOf` (`6.5%`) |
| `Topics` 100-item board seed (memory & wall time) | `274 s`, `2.6 GB` RAM (`~26 MB`/topic) | Persisting every `computed`, `.map()` coordinator, and `[UI]` VDOM expression as a mutable document |
| `eager-link-read` (`200` / `2,000` linked rows) | `16.2 ms` / `106.6 ms` (`53 µs`/row) | `6,001` `traverseSchema` calls (`0` memo hits) and `2,000` `getDocAtPath` hops to read two scalar fields |
| `cfc-prepare-ladder` (`P=8` / `P=200` written paths) | `1.8 ms` / `25.4 ms` (`79 ms` @ `R=800`) | Dynamic per-commit read-log walks, flow-template minting, JSON Schema `ifc` walks, canonical digesting |
| `ses-boundary` & `esm-verifier` (`451 KB` module) | `355 µs`/callback; `55.4 ms` body verify | SES realm/proxy boundary on every reactive invocation; Acorn JS AST re-parse on module load |
| `value-identity-shapes` & `codec-json` (`128` notes / `100` links) | `1.8 ms` `hashOf`; `838 µs` `deepFreeze`; `12.3 ms` link decode | Whole-tree JS object graph walks whenever a transaction allocates fresh object identities |
| `LunchPoll` 25-vote burst across 5 viewers | `18,124–60,713` selector evals; `46,917` schema walks | Re-evaluating `PerSpace` queries per session (`75%` duplicate) across up to `44` reader JSON Schemas |
| `note.test.tsx` cold compile + setup + first assertion | `8.1 s` setup (`5.7 s` compile); `303` linear `wish` reads | Multi-pass TS AST transform + `dom.d.ts` type-check + unindexed linear space scan per `wish` lookup |
| Estuary `Topics` write storm (production record) | `21 GB` SQLite, `2.29M` commits, `1.38M` `computed:` revisions | Writing derived and `PerSession` values as durable `commit.original` + `revision.data` JSON blobs |

### Why incremental tuning cannot remove `100x–1,000x`

These numbers share one root cause: **the runtime cannot see inside pattern
computations or data layouts.** Because a pattern compiles to opaque JavaScript
closures operating over untyped JSON envelopes (`{ value, cfc, internal }`),
the runtime must re-interpret recursive JSON Schemas (`anyOf` branches, `$ref`
cycles, link precedence) on every read, diff, and watch refresh; persist
intermediate `computed` and `[UI]` outputs as durable documents; isolate user
code inside heavy SES compartments; and re-walk dynamic read logs on every
commit to compute CFC envelopes.

Removing two to three orders of magnitude of latency and memory requires making
**schemas static binary layouts**, **queries and label propagation static
algebra**, **custom logic pooled linear-memory WASM**, and **derivations
ephemeral label-stratified incremental views**.

```mermaid
flowchart TD
  CTS["CTS Source (.tsx)"] --> TC["Warm Native Type & Schema Checker (tsgo + .fabi Summaries)"]
  TC --> BACK["Rust GraphIR & ComputeWASM Backend + Static CFC Solver"]
  BACK --> GIR["GraphIR (Relational/DBSP Algebra + EndorsedCallGates + UiSurfaceManifest)"]
  BACK --> WASM["ComputeWASM Pool (Bump Arena + TxOverlayBuffer + fabric_pure_v1 Intrinsics)"]
  GIR --> IVM["Server Tier-1 Stratified IVM (EffectiveMask Equivalence Classes + ExpiryTimerWheel)"]
  WASM --> IVM
  IVM <--> HOT["HotTupleStore (space.hot CoW B+Trees + Slotted Arena + Per-Branch Policy Ratchet)"]
  IVM <--> UHOT["Per-User Partitions (users/<hmac>.uhot + .uvlog Isolated Confidential Stores)"]
  HOT <--> LBL["LabelInterner (Two-Stage Location-Exact Exchange + Factored Expiry)"]
  HOT --> VLOG["Verifiable Log (space.vlog Header Chain + Amortized 160-bit Arity-16 Radix Root)"]
  HOT <--> SEC["Global Security Ledger (space.sec Then/Now ACLs + Nullifiers + Post-Send Egress)"]
  IVM --> CLIENT["Client Worker (View-Z-Set Replica + PerSession Store + Ephemeral LLM Token Sideband)"]
  CLIENT --> CHROME["Trusted Host Chrome (SignedGestureAttestation -> Live Witness-Cone Verifier)"]
  CHROME --> HOT
```

---

## 1. Authoring language and execution boundary

### 1.1 Compiler pipeline, `GraphIR`, and pooled `ComputeWASM` ABI

Coding agents have deep fluency in TypeScript and JSX and converge rapidly when
given fast, deterministic compiler errors; what hurts both agent reliability
and runtime performance is implicit runtime reflection and dynamic JS semantics.
Patterns are authored in **CTS (Common Fabric TypeScript)**—a strict, total,
cast-free profile of TypeScript and JSX—and compiled ahead of time into a
signed, content-addressed **`ArtifactBundle`** via a two-stage native pipeline:

1. **Stage A — Warm Native Type & Schema Frontend (`8–15 ms` incremental):**
   Because schema layouts, structural demand projections (`TopicDemand extends
   TopicSummary`), generic CFC policy wrappers (`Confidential<T, ...>`,
   `RequiresIntegrity<...>`), and symbolic `FactoryCap` calls are strictly
   type-directed, a syntax-only stripper (such as SWC) is insufficient. A
   persistent warm native type-checker daemon (`tsgo` worker) pre-binds a
   minimal `fabric-stdlib.d.ts` (`< 1,500` lines—dropping `28,000+` lines of
   unused `dom.d.ts`) alongside content-hashed `.fabi` per-module interface
   summaries, emitting a fully resolved `TypedAST`.
2. **Stage B — Rust `GraphIR` & `ComputeWASM` Backend (`5–10 ms`):**
   Lowers `TypedAST` directly into two execution substrates:
   - **`GraphIR` (Declarative Relational & Reactive Topology):** Expresses
     binary tuple layouts, relational operators (`filter`, `project`,
     `equiJoin`, `antiJoin`, `withAspect`, `BoundedFixpoint` transitive closure
     with `maxDepth`, `groupBy`, `aggregate`, `topK`), `EndorsedCallGate`
     module boundaries, `DynamicInstantiate` factory supervisors,
     `StandingDuty` triggers, `QueryOutbox` and `CommandOutbox` sinks, static
     CFC label equations, `writeAuthorizedBy` manifests, `[FS]` FUSE lenses,
     and `UiSurfaceManifest` descriptors.
   - **`ComputeWASM` (Deterministic Arena-Allocated WebAssembly Core 2.0):**
     Lowers non-relational scalar/record expressions and handler bodies into
     stateless WASM modules with **zero mutable WASM globals** and **zero
     ambient or effectful imports**, linking only two deterministic interfaces:
     1. **`fabric_pure_v1` Host Intrinsics (fuel-metered, pure, pinned):**
        - *Dual-indexed UTF-8 strings (`str_*`):* Stored tuples hold canonical
          UTF-8 with a 1-bit `is_ascii` slice flag (`O(1)` byte = UTF-16
          code-unit fast path for `> 95%` of strings). Non-ASCII intrinsics
          (`str_len_utf16`, `str_slice_utf16`, `str_index_of_utf16`,
          `str_nfc_cmp`) preserve exact JS UTF-16 code-unit offsets end-to-end
          across collaborative text verbs (`shared-note`) without V8 copies.
        - *Linear-time NFA/DFA regexes (`regex_*`):* Rust `regex`/RE2-class
          engine charging $O(|\text{pattern}| + |\text{text}|)$ fuel, making
          catastrophic backtracking (`ReDoS`) impossible for both regex
          literals and dynamic `RegExp` rules (`self-improving-classifier`).
        - *Pinned-epoch standards (`temporal_*`, `url_parse_whatwg`,
          `did_validate`, `json_canonical_*`, `cap_eq`, `cap_same_space`):*
          Evaluate against content-addressed `TzdbSnapshotHash` and
          `UnicodeDataHash` tables pinned in the space's `PolicyManifest`,
          guaranteeing bit-exact replay across decades while keeping
          `ArtifactBundle` binaries `< 50 KB`.
     2. **Per-Call Bump Arena + `TxOverlayBuffer` + Worker-Global Pooling:**
        - Collection `.map`/`.filter`/`.reduce` on `EntityQuery` sets lower to
          `GraphIR`; operations on tuple-local arrays (`Offer[]`, `Panel[]`)
          allocate into a linear-memory **Bump Arena** (`8 MB` ceiling).
        - Authoritative handlers execute on the server against an in-WASM
          transactional write-back overlay (`tx_get_slot`, `tx_set_slot`,
          `tx_map_upsert`, `tx_spawn_entity`), preserving
          **read-your-own-writes** inside loops (`private-inbox` `retainOnce`,
          `notebook`), alias equality, and mutation-site `try / catch`
          validation.
        - **Worker-global `ArtifactHash` instance pool:** Because standard WASM
          guard pages reserve `4 GB` virtual memory per instance, instances are
          never allocated per space or per piece. Each worker thread pools
          stateless instances by `ArtifactHash` (`16 MB` static ceiling via
          pooling allocator) and runs `arena_ptr = arena_base` plus
          `memset(0, highWaterMarkPtr)` (`< 15 ns` for `4 KB` scratch) after
          every call—eliminating GC and preventing cross-principal scratch
          memory leaks across `5,000+` spaces on one host.

### 1.2 Exact boundary: what is excluded vs. what remains expressible

| Excluded construct | Why excluded | Expressible replacement in CTS |
| --- | --- | --- |
| `eval`, `new Function`, dynamic `import()`, prototype mutation, `Proxy` | Defeats AOT verification and static `ArtifactHash` code identity | `compilePattern` reactive sink producing a verified `ArtifactCap`, mounted via `DynamicInstantiate` |
| Arbitrary class instances, mutable module globals/singletons | Breaks stateless WASM pooling, deterministic replay, and tuple layout | Discriminated unions, plain records, and named `state()` slots |
| `any`, unchecked `as unknown as T`, dynamic unindexed record keys | Forces runtime JSON Schema walks (`traverse.ts`) and hides CFC paths | Static generic schemas, `KeyedMap<K, V>`, `@openUnion` fallbacks, and `decodeJson<T>() -> Result<T, DecodeError>` |
| Imperative `async`/`await`, Promises, `setTimeout`, `Date.now()`, `Math.random()` | Opens timing channels (`TIMING_SIDE_CHANNELS.md`) and breaks replay | `QueryOutbox` (`fetchData`), `CommandOutbox` (`enqueueCommand`), quantized `` `#now/N` `` wishes, and `ctx.eventTimeSec` / `ctx.eventKey` |
| Unbounded loops, general WASM recursion, backtracking regex lookaround/backrefs | Risks non-termination or `ReDoS` fuel exhaustion on shared workers | `GraphIR` operators + `BoundedFixpoint(maxDepth)` + fuel-bounded iteration + linear-time RE2 `regex_*` intrinsics |
| Capturing live reactive `Cell` handles inside opaque heap closures | Hides dependency edges from `GraphIR` and leaks subscriptions | `GraphIR` combinators and serializable `FactoryCap<In, Out>` values with typed `params` capability tables |
| Direct DOM / `window` access in pattern modules | Breaks server authority and trusted UI chrome isolation | Compiled JSX `cf-*` templates (`[UI]`, `[TILE_UI]`), `[FS]` projections, or network-sealed `cf-iframe` bundles |

### 1.3 Validation against real `patterns/` workloads

1. **Dynamic composition, recursive hierarchies, and `wish` (`Note`,
   `Notebook`, `Topics`, `KnowledgeGraph`, `Suggestion`):**
   - *Parameterized sub-patterns:* Mounting `Topic` per board item compiles to
     one parameterized `GraphIR` template over the `Topic` entity table
     (`< 500 B` per tuple vs. `26 MB` of closures and `computed:` docs today).
   - *Recursive hierarchies:* Nested `Notebook` parent chains, cycle checks on
     move, forwarding-link resolution (`topics/tools/sync.ts`), and $k$-hop
     neighborhoods (`knowledge-graph`) lower to
     `BoundedFixpoint(base, step, maxDepth)`, propagating path labels via edge
     joins and taking the CNF disjunction (lattice meet) across cleared
     witnessing paths.
   - *Uncoordinated `wish` discovery:* Consumers demand local structural shapes
     (`MentionablePiece`, not a central `interfaceSchemaId`). `idx_wish_catalog`
     indexes `(tagHash, pieceUid) -> (writerLayoutId, existenceConfId)`,
     scanning the compact `tagHash` range under `rowMode: "cleared"` and
     testing cached `isStructurallyProjectable(writerLayoutId, readerDemandId)`
     in $O(1)$ per candidate for both `.result` and `.candidates`.
   - *First-class factories & `compilePattern`:* Dynamic `FactoryCap<In, Out>`
     slots run under a generation-fenced `DynamicInstantiate` supervisor node
     that cancels superseded outbox work on factory switch while keeping curried
     capabilities in a hidden `params` tuple.
2. **Multi-user workflows, bidirectional connectors, and fault isolation
   (`FabriChatRoom`, `PrivateInbox`, `WeeklyCalendar`, `SharedNote`, `Loom`):**
   - Covers `PerSpace`/`PerUser`/`PerSession` scopes, `CollabTextOp` UTF-16
     edits, `[FS]` FUSE markdown lenses, `cap_same_space(a, b)` cross-space
     guards (`loom`), and `ClientEffect::Navigate`.
   - *Bidirectional OAuth connectors (`CommandOutbox`):* Handlers synchronously
     enqueue linear `OutboxCommand` mutations (`POST /messages/send`, `PATCH`
     with ETag, `oauthCredentialCap`, and `onSettle: HandlerCap<CommandResult>`)
     without awaiting inside WASM. Post-commit, the host OAuth vault injects
     and refreshes tokens transparently, guards execution with `IntentAttempt`
     nullifiers, and delivers `CommandResult` as a new quantized ingress wave.
   - *Per-tuple fault quarantine:* A pure `ComputeWASM` trap (`FuelExhausted`)
     inside a `GraphIR` row operator resets the arena in $O(1)$, substitutes
     the row's fallback/omission policy without killing board-wide pivots
     (`Topics` poison-pill lesson), and records a `RowFaultDiagnostic` stamped
     with the faulting row's `LabelTripleId`. Cross-space `ReadCap<P>` reads
     expose `RemoteState<P>` (`"ready" | "pending" | "unavailable"`), unifying
     `not-found`, `timeout`, and `cfc-denied` into `"unavailable"`.
3. **LLM streaming, tool loops, and external `agent()` runners (`Chatbot`,
   `DeepResearch`, `cfc-agent-prompt-injection-demo`, `Suggestion`):**
   - *60 fps live token streaming with zero commit amplification:* Pattern
     compute (`GraphIR` + `ComputeWASM`) never observes partial tokens (seeing
     only `{ status: "pending" }`, leaking zero 30–80 Hz timing clock). While
     the model streams, the server's `Outbox` worker buffers UTF-8 deltas in
     RAM, stamps `streamLabelId = join(exchangedRequestConf, LlmOutputInteg)`,
     and multicasts `EphemeralTokenDeltaFrame` over WebSocket directly to
     subscribed `<cf-chat>` / `<cf-message-beads>` clients cleared for
     `streamLabelId`—writing **zero** `space.vlog` commits during streaming and
     **one** Tier 0 settlement commit when the turn completes.
   - *Opaque capability slots & `PROMPT_INFLUENCE` caveats:* Handles in prompts
     serialize as turn-local `{ "@cap": slotIdx }`. When selected by the model
     as a tool argument, the resolved capability drops value-bound user-gesture
     integrity, attaches `Caveat("prompt-influence", transcriptSource)` to
     reference construction (CFC §6.4.2.1, §8.10.5.1), and bounds tool
     `ReadCap` dereferences by the loop's fixed `observationCeiling` (§8.17.3).
   - *External `agent()` runner leases:* `agent()` outbox rows transition
     `Queued -> Claimed(runnerPrincipal, leaseExpiry) -> Settled`; handle reads
     via `read_value` verify `canFlow(slotConf, runObservationCeiling)` and
     ratchet the run's observed taint before returning bytes, while
     `report_progress` updates a Tier 1 ephemeral milestone slot.
4. **Network-sealed `<cf-iframe>` bespoke UIs (`iframe-signal-atlas`,
   `iframe-verb-list`, `iframe-cursor-canvas`):**
   - Because HTML5 `sandbox="allow-scripts"` alone still permits outbound
     `fetch`/`WebSocket`/`<img>`/WebRTC exfiltration, every `<cf-iframe>` loads
     under a mandatory network-sealing CSP (`default-src 'none'; script-src
     'unsafe-inline' blob:; style-src 'unsafe-inline'; img-src data: blob:;
     font-src data: blob:; media-src data: blob:; connect-src 'none'`) with
     `RTCPeerConnection` and DNS-prefetch neutered prior to guest execution.
   - The host shell maintains a monotone per-iframe taint watermark
     `iframePcLabelId` (joining every tuple, SQLite-WASM projection row, and
     message ever delivered to that iframe) and gates **every** outbound
     `MessagePort` write, verb `sendEvent`, **and `ephemeralRoom` presence
     frame** against `canFlow(iframePcLabelId, targetAudienceCeiling)`—blocking
     cross-viewer covert exfiltration through cursor/presence broadcasts.

---

## 2. Design principles for security, privacy, and emergent composition

### 2.1 Four axioms for CFC + uncoordinated emergent composition

1. **Zero ambient authority in code (`Code != Principal`).** An
   `ArtifactBundle` holds zero ambient authority; its `ArtifactHash`
   establishes only `VerifiedCodeIdentity(artifactHash, exportSymbol)` (CFC
   §3.5) for `writeAuthorizedBy` (§8.15) and `EndorsedCallGate` exchange rules
   (whose callee-owned argument schemas enforce `requiredIntegrity` and
   `maxConfidentiality` coherently across all overlapping reads before any
   `GraphIR` operator fusion, CFC §8.7.2, §8.10.3).
2. **Column-exact least-privilege projection.** Consumers compile against
   structural demand projections (`SELECT displayName, avatarBlob`), so unread
   restricted sibling fields on the same entity never enter `pc` or cross the
   network.
3. **Conjunctive taint with two-stage location-scoped guarded release.**
   Confidentiality is CNF (`Clause[]`, CFC §3.2) and integrity is a
   propagation-classed conjunction (`value-bound`, `hereditary`, `provenance`,
   CFC §3.3). Value-intrinsic exchange rules evaluate at each consumed source
   slot using only that slot's `derivedValueInteg` *before* joining across
   inputs (CFC §4.6.3, §5.3), emitting deferred `TrustGate` CNF alternatives
   when a rule depends on an acting viewer's personal concept trust closure
   (§2.2, §4.8.9, Safety Invariant 11).
4. **Composition via attenuated capabilities, typed verb streams, and stand-off
   assertions—never foreign array mutation.**

### 2.2 Strict object-capability discipline and external ID boundaries

Capabilities are unforgeable kernel-table handles; pattern WASM never sees raw
`entityUid` bytes and cannot coerce strings into capabilities:

```ts
// Shown at module scope.

// Phantom brands enforcing the kernel-backed capability hierarchy.
declare const COMPARE_RIGHT: unique symbol;
declare const READ_RIGHT: unique symbol;
declare const WRITE_RIGHT: unique symbol;
declare const SEND_RIGHT: unique symbol;

/**
 * Identity-only handle permitting equality joins and stand-off assertions.
 */
export interface ComparableCap<T> {
  readonly [COMPARE_RIGHT]: T;
}

/**
 * Read handle attenuated to projection `P` and link-carried label.
 */
export interface ReadCap<P> extends ComparableCap<P> {
  readonly [READ_RIGHT]: P;
}

/**
 * Write handle gated by field `writeAuthorizedBy` and store policy.
 */
export interface WriteCap<T> extends ReadCap<T> {
  readonly [WRITE_RIGHT]: T;
}

/**
 * Invoke-only verb stream capability returning receipt `Result`.
 */
export interface StreamCap<Event, Result = void> {
  readonly [SEND_RIGHT]: (event: Event) => Result;
}
```

To close reference-selection laundering (the CFC §10 Router Attack and §8.2.4 /
§8.17.6 rule 1):
- Every `GraphIR` selection (`filter`, `join`, `topK`, `BoundedFixpoint`) with
  predicate/ordering confidentiality `S` dynamically attenuates every
  capability column in emitted rows:
  `cap.linkConfId := joinConf(cap.linkConfId, S)`.
- Capabilities passed into `ComputeWASM` occupy distinct per-reference slot
  indices (never deduplicated by `entityUid` across differing `linkConfId`s);
  calling `cap_eq(a, b)` or `cap_same_space(a, b)` joins both handles'
  `linkConfId` into the kernel output's `derivedValueConf`.
- Content-derived addresses (`TrustedDerivedId`, CFC §2.4) are minted solely by
  `deriveEntityCap(namespaceCap, canonicalKey)`, stamping `DerivedByTrustedHash`
  integrity and joining `canonicalKey` confidentiality into `linkConfId` and
  initial `derivedShapeConf`.

External or human-meaningful identifiers cross three explicit boundaries:

1. **Scoped natural keys (`NamespaceCap<Key, Target>`):** Names like `top/42`
   live inside an explicit `Namespace` entity; lookup requires a `ReadCap` on
   that `Namespace` and joins the mapping row's labels into `linkConfId`.
2. **External data locators (`ExternalLocator` + split-mint ingestion):** Plain
   data structs (`{ system: "gmail", externalId }`) carry zero fabric
   authority. Connectors map them inside private keyed indexes, while the
   split-mint ingest adapter neutralizes link-shaped JSON keys as inert text
   and stamps `IngestedFrom(channelId, origin)` provenance.
3. **Bearer webhooks (`IngestChannel`):** External callers post to revocable
   256-bit bearer-capability URLs that append immutable records to one bound
   `Journal` entity with zero read feedback or graph traversal.

### 2.3 Timing side-channel resistance via convergent reactivity

Following `docs/specs/sandboxing/TIMING_SIDE_CHANNELS.md`:

1. **Clockless, fuel-deterministic inner execution:** `GraphIR` and
   `ComputeWASM` have zero wall-clock, `SharedArrayBuffer`, or thread-race
   imports and evaluate in deterministic topological order.
2. **Coarse causal `eventTimeSec`:** Ingress waves freeze
   `eventTimeSec = floor(wallClockUnixSeconds)` (`1 s` grid) across the entire
   downstream causal wave chain.
3. **Per-piece-instance shaping & bounded ingress queues:**
   - Authenticated intra-space edits from a principal (`CollabTextOp` batches,
     poll vote bursts) commit directly at high throughput (`100+ ops/s`)
     because clockless inner execution exposes no sub-second observer inside
     WASM.
   - Cross-principal / untrusted reactive wakes and external `IngestChannel`
     deliveries are shaped **per target `(spaceDid, rootPieceUid, inputClass)`**
     —never per individual stream or event type, preventing multi-stream
     oscillator amplification (`TIMING_SIDE_CHANNELS.md` W3)—with bounded
     queues (`MAX_EVENT_BACKLOG_PER_STREAM = 256` and same-origin last-wins
     collapse, closing block-and-count elapsed-time oracles, W4).
4. **Post-quiescence reactive `Outbox` egress:** Both `QueryOutbox` and
   `CommandOutbox` stage intents only after wave quiescence and CFC boundary
   clearance, releasing external network requests on quantized dispatch ticks
   so external servers cannot measure intra-turn secret branch durations
   (Channel 7).
5. **Exchanged `pending` and sanitized `error` labels (CFC §5.2.1, §5.4.2,
   §8.17.6):** Sink `pending` and `status` slots receive the
   **sink-gate-exchanged** request confidentiality (stripping path-valid
   authority-only secrets such as `Policy.Gateway(Alice)` OAuth headers at
   `allowedPaths` so Alice's UI can render her loading spinner, while retaining
   all data and selection taint `S`), and `error` slots pass through §5.4.2
   structured error sanitization.

---

## 3. Data model and uncoordinated composition

### 3.1 Entities, Stand-Off Assertions, and Partition Placement

- **`Entity<S>`:** Single-owner typed binary tuple keyed by `entityUid: u128`,
  with per-slot `WriteAuthId` and `SlotLabelRecord`.
- **`Assertion<R>`:** Multi-issuer directed relation / stand-off claim stored
  in the **issuer's** write authority domain, referencing `ComparableCap`
  targets without mutating them:

```text
AssertionTuple {
  assertionUid:          u128,
  relationSchemaId:      u32,           // declares skipPolicy & maxSharedConf
  subjectCap:            ComparableCap, // preserves issuer's subject linkConfId
  targetCap:             ComparableCap, // preserves issuer's target linkConfId
  issuerPrincipalId:     u32,
  issuerArtifactId:      u32,
  existenceLabelRecord:  u32,           // >= pc join subject.refConf join target.refConf
  payloadTupleBytes:     InlineOrArena,
  payloadLabelRecords:   u32[K],
}
```

**Mandatory CFC Non-Laundering & Placement Rules:**
1. *Reference-taint inclusion (CFC §8.2.4):* Committing an `AssertionTuple`
   enforces `existenceDerivedConf` equal to
   `pc ⊔ subjectCap.effectiveRefConf ⊔ targetCap.effectiveRefConf`.
   An assertion cannot publish a `Public` edge to a target handle learned
   through a `Secret` selection or link.
2. *Relation-governed `skipPolicy` & confidential partition routing (CFC
   §8.17.2, Safety Invariant 14):* Every `RelationSchema` / `AspectDef`
   declares `skipPolicy: "forbidden" | "audited"` and
   `sharedPartitionMaxExistenceConf` (defaulting to `Space(currentSpace)`):
   - Assertions whose `existenceEffectiveConf` flows to
     `sharedPartitionMaxExistenceConf` live in `space.hot`;
   - Confidential assertions (`User(Alice)`) that do **not** flow to
     `sharedPartitionMaxExistenceConf` are physically routed to the issuer's
     isolated `PerUser` store (`users/<hmac>.uhot` + `.uvlog`). This prevents
     any unprivileged member from attaching a `User(Mallory)` assertion to a
     public entity to DoS `rowMode: "fail"` readers or create a 1-bit refusal
     oracle!

### 3.2 Validation 1: Backlinks and general membership-statement sets

Consider three uncoordinated actors referencing `Topic_42`:
- Public `Topic_19` mentioning `Topic_42` (`existence = SpaceMembers`);
- An engineering PR connector asserting
  `Mentions(PR_811 -> Topic_42, existence = TeamEng)`;
- Alice's private `Note_Secret` asserting
  `Mentions(Note_Secret -> Topic_42, existence = User(Alice))` and
  `MemberOf(PromotionSet -> Topic_42, existence = User(Alice))`.

1. **Zero target contention or authority:** Each issuer holds only
   `ComparableCap<Topic>` and writes in its own authority domain (`space.hot`
   for `Topic_19` and `PR_811`; Alice's `.uhot` partition for `Note_Secret`).
   `Topic_42` incurs zero writes, zero conflicts, and zero taint changes.
2. **Degree-proportional indexing (`O(k)` scan, not `O(|ConfIds|)`):**
   `idx_assert_rev` maps `(targetUid, relationSchemaId, assertionUid)` to
   `existenceConfId` (and `idx_assert_fwd` keys
   `(subjectUid, relationSchemaId, assertionUid)`). Looking up `Topic_42`'s
   backlinks scans only `Topic_42`'s actual shared edges ($k$ rows) plus the
   viewer's own `.uhot` overlay index!
3. **Normative CFC §8.17 `fail` vs. `cleared` (`skip`) semantics:**
   - Authoritative closed-set relations (e.g., `ApprovalGate`) set
     `skipPolicy: "forbidden"` and restrict `writeAuthorizedBy` / issuer roles:
     callers must use `rowMode: "fail"`, guaranteeing **no secret veto can ever
     be silently skipped**.
   - Open discovery relations (`Mentions`, `MemberOf`) declare
     `skipPolicy: "audited"`. Under `rowMode: "cleared"`, each index entry
     filters in $O(1)$ via the flow cache (recording runtime-private §8.17.2
     skip audit counters when shared `TeamEng` rows are withheld from a
     `Public`-only viewer):
     - **Bob** (`Public`-only) sees `Topic_19`; `PR_811` is cleanly skipped;
       Alice's `.uhot` assertion is physically absent from `space.hot` (`0`
       existence leak, `0` `spaceSeq` gap).
     - **Alice** merges `space.hot` + her `.uhot` overlay and sees `Topic_19`,
       `PR_811`, and `Note_Secret` (carrying `rowExistenceConf = User(Alice)`).
     - **Count/aggregate floor (§8.17.1):** Counting a viewer-cleared scan
       carries confidentiality `>= viewerClearance` (because even a `0` delta
       from Alice's private partition reflects `User(Alice)` state), whereas
       public badges explicitly query `whereExistenceAtMost(SpaceMembers)` over
       `space.hot`, carrying `SpaceMembers` label cleanly.

### 3.3 Validation 2: Annotations without write authority or taint contamination

Stand-off **Aspects** attach personal or third-party facets to any entity
without mutating the entity or risking veto-hiding:

```ts
// Shown at module scope.

declare const COMPARE_RIGHT: unique symbol;

/**
 * Identity-only capability handle permitting stand-off targeting and joins.
 */
export interface ComparableCap<T> {
  readonly [COMPARE_RIGHT]: T;
}

/**
 * Stand-off aspect definition governing cardinality and CFC §8.17 skip policy.
 */
export interface AspectDef<
  Target,
  Payload,
  Cardinality extends "one" | "many",
  Skip extends "forbidden" | "audited" = "forbidden",
> {
  /** Stable relation identifier in the space schema registry. */
  readonly aspectName: string;

  /** Whether a reader expects one issuer-scoped row or a multi-issuer set. */
  readonly cardinality: Cardinality;

  /** Relation-governed CFC §8.17 row-skip policy. */
  readonly skipPolicy: Skip;

  /** Phantom type witness binding target and payload schemas. */
  readonly witness?: { readonly target: Target; readonly payload: Payload };
}

/**
 * Provenance-carrying envelope for a joined stand-off aspect payload.
 */
export interface Provenanced<T> {
  /** Aspect payload fields, each retaining its own column label record. */
  readonly value: T;

  /** Authenticated principal DID of the aspect issuer. */
  readonly authorDid: string;

  /** Content hash of the verified pattern artifact that emitted the aspect. */
  readonly verifiedArtifactHash: string;
}

/**
 * Declarative query builder supporting provenance-exact aspect left-joins.
 */
export interface EntityQuery<Row> {
  /** Left-joins at most one stand-off aspect scoped to a specific issuer. */
  withAspect<
    K extends string,
    Target,
    Payload,
    Skip extends "forbidden" | "audited",
  >(
    alias: K,
    aspect: AspectDef<Target, Payload, "one", Skip>,
    filter: { readonly issuer: "currentUser" | string },
  ): EntityQuery<Row & { readonly [P in K]: Provenanced<Payload> | undefined }>;

  /**
   * Left-joins all matching multi-issuer aspects under a permitted row mode.
   */
  withAspects<
    K extends string,
    Target,
    Payload,
    Skip extends "forbidden" | "audited",
  >(
    alias: K,
    aspect: AspectDef<Target, Payload, "many", Skip>,
    options: {
      readonly rowMode: Skip extends "audited" ? "fail" | "cleared" : "fail";
    },
  ): EntityQuery<
    Row & { readonly [P in K]: ReadonlyArray<Provenanced<Payload>> }
  >;
}

// Invented example: annotating a bakery donut recipe with a personal tasting
// note (audited skip) and authoritative kitchen allergen checks (fail-only).
interface DonutRecipe {
  readonly cap: ComparableCap<DonutRecipe>;
  readonly flavorName: string;
  readonly glazeTempCelsius: number;
}

declare const BakerTastingNote: AspectDef<
  DonutRecipe,
  { readonly privateTastingNote: string; readonly rating: number },
  "one",
  "audited"
>;

declare const AllergenInspection: AspectDef<
  DonutRecipe,
  { readonly passed: boolean; readonly inspectorNote: string },
  "many",
  "forbidden"
>;

/**
 * Combines base recipes with personal notes and mandatory allergen sign-offs.
 */
export function buildAnnotatedRecipes(
  recipes: EntityQuery<DonutRecipe>,
): EntityQuery<
  DonutRecipe & {
    readonly tasting:
      | Provenanced<{
        readonly privateTastingNote: string;
        readonly rating: number;
      }>
      | undefined;
    readonly inspections: ReadonlyArray<
      Provenanced<{ readonly passed: boolean; readonly inspectorNote: string }>
    >;
  }
> {
  return recipes
    .withAspect("tasting", BakerTastingNote, { issuer: "currentUser" })
    .withAspects("inspections", AllergenInspection, { rowMode: "fail" });
}
```

**Exact Join Label Propagation (Zero Target Contamination, Zero Match Leak):**
- Base columns (`row.flavorName`) keep `DonutRecipe`'s untouched labels and
  `AuthoredBy(RecipeCreator)` integrity—even if 1,000 untrusted LLM bots attach
  low-integrity summary aspects to the same recipe.
- Note how TypeScript statically rejects `{ rowMode: "cleared" }` on
  `AllergenInspection` because its `Skip` parameter is `"forbidden"`, making
  secret-veto hiding a compile-time type error!
- Joined aspect presence (`row.tasting !== undefined`) carries match taint
  `J_match = left.rowConf ⊔ left.cap.refConf ⊔ assertion.existenceConf`,
  and joined payload column `k` carries
  `J_match ⊔ assertion.payloadEffectiveConf[k]`, preventing selection-taint
  laundering across the join.

---

## 4. Storage model

### 4.1 Concrete delta relative to `memory/v2`

| Dimension | `memory/v2` today | First-principles storage engine (`v3`) |
| --- | --- | --- |
| **Physical layout** | Single SQLite file per space storing full JSON twice (`commit.original` + `revision.data`) | **`space.vlog`** (reapable header chain + segmented ops + journaled `SecOp`s), **`space.hot`** (mmap CoW B+Trees + slotted arena), **`space.sec`** (`mmap` security ledger), and lazy **`users/<hmac>.uhot`/`.uvlog`** |
| **Head read cost** | Join `head` $\to$ `revision`, `selectLatestBase`, `snapshot`, replay patches, JSON-parse, `traverseSchema` (`10–53 µs`) | Direct mmap read of 16-byte cache-aligned binary slot directories (`< 200 ns`, zero JSON parse, zero schema walk) |
| **Derived & UI values** | Stored in `commit` and `revision` (`1.38M` of `2.22M` rows on September `Topics`) | **Zero** derived or UI rows in `space.vlog` or `space.hot`; optional disposable `space.ivm` checkpoint |
| **CFC label engine** | Nested JSON `cfc` path-map trees re-walked per commit | Structural `u32` `SlotLabelId` (expiry & value-version witnesses factored out) + two-stage `TrustGate` CNF + `boundaryProfileId` `validUntilSec` flow cache |
| **Scopes (`space`/`user`/`session`)** | All three in one SQLite table sharing one commit lock and watch loop | `session` is **100% client-local**; `user` has physical `.uhot`/`.uvlog` isolation (`userSeq`); `space` uses `spaceSeq` |
| **Conflict & allocators** | JSON path prefix overlap; `Topics` `names` map conflicts globally | `u48` per-slot MVCC watermarks + refcounted `CounterDelta` + synchronous `< 2 µs` commit-thread `Namespace.allocateSeq` |
| **Client sync** | Server main thread re-walks JSON Schemas per viewer session | Server runs authoritative handlers + stratified Tier 1 IVM once, streaming `ViewRowInsert`/`Patch`/`Retract` Z-set deltas with session-local `WireLabelId: u16`s |

### 4.2 On-disk representation: hot tuples, arenas, and amortized radix roots

1. **`space.vlog` (Reapable Header Chain + Amortized Natural-Key Radix Trie):**
   - Segments grow sparsely from `64 KB` up to `64 MB` roll-over (avoiding
     disk preallocation blowup across thousands of cold spaces).
   - **Header/payload separation for `reap.ts` and compaction:** Each commit
     chains a fixed `128 B` `CommitHeader`
     (`seq`, `prevHeaderHash = BLAKE3(prevHeader)`, `opsMerkleRoot`, `secSeq`,
     `eventTimeSec`, `checkpointRadixRoot?`), signed once per **group-commit
     batch footer** (`Ed25519Sig`). Archiving or reaping old `ops[]` payload
     segments on space deletion leaves the header hash chain verifiable, and a
     `< 2 KB`/session sliding ack window replaces unbounded
     `(sessionId, localSeq)` tables.
   - **Checkpoint-amortized 160-bit Arity-16 PATRICIA state commitment:**
     Hashing a 256-bit binary tree per slot on every commit would burn `25M+`
     hashes/s. Instead, state commitments key on unhashed
     `(entityUid_128 || slotId_32)` (keeping all fields of an entity under one
     shared 32-nibble prefix inside `4 KB` 16-way pages, `3–4` levels deep,
     `~5` BLAKE3 hashes per touched entity) over
     `BLAKE3(rawSlotBytes || canonicalLabelTripleDigest_256)`—never local `u32`
     IDs! `stateRadixRoot` updates over a dirty-slot bitmap once per
     `space.hot` superblock checkpoint (`100 ms` / `16 MB` epoch, or on
     explicit proof export), sustaining `> 25,000 tx/s` per active space.
2. **`space.hot` (16-Byte Cache-Aligned Slots + Four-Tier Payload Hierarchy):**
   - Copy-on-write `4 KB` B+Tree pages with dual-superblock atomic root swap:

```text
BinaryEntityTuple Header (32 bytes):
  [0..16]   entityUid: u128
  [16..20]  schemaLayoutId: u32
  [20..24]  slotCount: u16, flags: u16
  [24..32]  headWriteSeq: u64

Per-Slot Directory Entry (16 bytes * F fields, 4 slots per 64 B cache line):
  [0..4]    slotLabelId: u32          // structural declared + derived + link + writeAuth
  [4..10]   lastSlotWriteSeq: u48     // 2.8e14 commits: zero wraparound, zero sibling rewrite!
  [10..12]  capSliceDesc: u16         // per-slot owned slice in tuple cap array (O(1) cap GC)
  [12..16]  valueOrRef: u32           // inline scalar/<=128 B tail offset, arena handle, or CAS/Fugue ID
```

   - **Four-tier value placement (eliminating `1,600x` CoW page write
     amplification):**
     - `<= 128 B`: Inline in `BinaryEntityTuple` tail;
     - `128 B .. 16 KB`: Out-of-line **Slotted Variable-Length Page Arena**
       (`(pageId: u32, slotIdx: u16)`), so editing `title` or `status` never
       copies a `3.5 KB` `body` and editing `body` never splits primary B+Tree
       leaves;
     - `> 16 KB` & static blobs: **Memory-First Timing-Normalized CAS** (§4.5);
     - Collaborative text (`CollabTextOp`): Dedicated chunked **Fugue B+Tree**
       + materialized UTF-8 cache keyed by `textDocUid` ($O(\log L)$ causal
       piece-tree integration without bloating entity tuples).
3. **Multi-tenant `ACTIVE` / `COLD` lifecycle & physical `PerUser` isolation:**
   - Only `ACTIVE` spaces (`<= 256` per `toolshed` worker budget) hold open
     `mmap` regions, `LabelInterner` caches, or undo rings; `COLD` spaces hold
     **zero FDs, zero VMAs, and zero RAM**, waking via `open`+`mmap` in
     `< 150 µs`.
   - Each user's `PerUser` state in a space allocates `users/<hmac>.uhot` +
     `.uvlog` **lazily on first `PerUser` write** (readers create zero files),
     with its own superblock, `LabelInterner`, and background worker pool—giving
     true allocator, crash-recovery, and commit-latency isolation from
     `space.hot`.

### 4.3 Two-stage location-exact `LabelInterner` and factored `Expires(t)`

To achieve `< 30 ns` checks while honoring **every** normative CFC subtlety
(location-scoped value-intrinsic exchange §4.6.3/§5.3, boundary context
§8.10.5, non-union of within-slot integrity §8.12.8, user-scoped concept trust
closures §4.8.9, and `Expires(t)` cascades §8.12.6):

1. **Factored temporal & instance-bound witnesses (preventing `LabelInterner`
   explosion):**
   - `Expires(epochSec)` timestamps are factored **out** of `ConfTable` and
     `SlotLabelId` into a compact `(entityUid, slotId) -> minExpirySec: u64`
     side map + active **`ExpiryTimerWheel`** min-heap (`joinExpiry = min(a, b)`
     in 1 cycle; sliding TTLs mint **zero** new `SlotLabelId`s!).
   - Instance-bound integrity atoms (`GPSMeasurement(scope={valueDigest})`,
     `CaveatScreened(stage="value", valueRef)`, CFC §4.5.1, §10.1) intern only
     their schematic template `(GPSMeasurement, deviceId, boundToCurrentValue)`
     in `AtomTable`, binding validity dynamically to
     `(entityUid, slotId, lastSlotWriteSeq)` so any value overwrite or non-copy
     transform invalidates the witness in $O(1)$ without minting per-value
     `AtomId`s.
2. **Four normative integrity mask transitions (never one naive `&` mask):**
   `IntegTable` stores three disjoint bitsets
   `(hereditary, valueBound, provenance)`:
   - `passThrough` and `exactCopyOf`: preserve
     `hereditary | valueBound | provenance`;
   - Verified `GraphIR` `project`: keeps `hereditary | scopeProject(valueBound)`
     and zeroes `provenance` (CFC §3.1.6.1, §8.3);
   - Value-changing `transform` / `combine`: intersects `hereditary` only
     (zeroing `valueBound | provenance`);
   - `pcIntegrity` control-branch meet: plain intersection across all three
     classes (CFC §3.4).
3. **Component-separated `SlotLabelRecord` & Two-Stage `TrustGate` Exchange:**
   - `SlotLabelTable` stores `declared.{shape,value,iterate}`,
     `derived.{shape,value,iterate}`, `linkCarried.{conf,endorsements}`, and
     `writeAuth` (including `requiredIntegrity` and §8.15.9
     `requiredEventIntegId`), **never unioning integrity across components**
     (§8.12.8).
   - **Stage 1 (`observeSlot` at source read):** Selects the exact observation
     class (`shape`, `value`, `iterate`, or `pointer`) and runs value-intrinsic
     exchange rules against *only* `derivedValueInteg` (never `declaredInteg`).
     If a rule matches a concrete atom `I` against a user-relative `Concept(C)`
     (§4.8.9), `observeSlot` appends a synthetic disjunctive alternative
     `TrustGate(I, C, homePolicyId)` to that clause in `ConfTable`—preserving
     per-location evidence across shared Tier 1 `joinConf` with zero per-user
     IVM duplication!
   - **Stage 2 (`checkBoundary` at display, write, or sink):** Evaluates
     `(exchangedConfId, boundaryProfileId, viewerPrincipalId, policyEpoch)` to
     `validUntilSec: u64`, where `boundaryProfileId` interns
     `(sinkName, sinkClass, fieldRole, allowedPathId)` (enforcing §8.10.5
     `Caveat` routing vs. display distinction!) and resolves `TrustGate`
     alternatives against `viewerTrustClosure(viewerId)`. A check passes iff
     `evalTimeSec <= validUntilSec`.

### 4.4 Concurrency, refcounted counters, and commit-thread sequence allocation

- **Slot-granular MVCC (`u48` watermarks):** Disjoint slot writes on the same
  entity and disjoint `itemKeyHash` writes on `KeyedMap` never conflict.
- **Refcounted `CounterDelta` (preventing taint-poisoning DoS & undo taint
  creep):** Every `CounterDelta(entityUid, slotId, delta, bounds?)` enforces
  `canWrite(deltaConfId, counter.declaredConfId)` at commit, joins
  `counter.effectiveConfId` into conditional `bounds` checks, and maintains
  `SmallMap<ConfId, u32>` active contributor refcounts so `derivedValueConf` is
  the join of active strata and compensating undo decrements its exact `ConfId`
  refcount cleanly!
- **Synchronous commit-thread `Namespace.allocateSeq` (no symbolic strings in
  WASM):** Because authoritative `ComputeWASM` handlers execute on the server's
  single-writer commit pipeline in `< 2 µs`, calling
  `Namespace.allocateSeq("top/")` allocates the concrete integer (`43`) in RAM
  *synchronously* (`< 50 ns`, rolled back if the handler traps or CFC refuses)
  and passes real UTF-8 `"top/43"` into WASM—so the handler can format
  `"Created #43"`, hash it, and
  return `{ item, name: "43" }` as a `StreamCap` receipt with **zero**
  multi-user CAS retries! On the client, `SpeculationOverlay` mints provisional
  `"top/~local-1"` for local preview and submits only the verb event.

### 4.5 Timing-normalized CAS, View-Z-Set client resync, and crash recovery

- **Memory-first timing-normalized CAS (CFC §17.4–17.6):** `cas_label_bindings`
  maps `sha256 -> SmallVec<(ConfId, IntegId)>` (preserving full integrity +
  confidentiality per binding). On **CAS read**, the kernel checks
  `cas_label_bindings` and `checkBoundary` *purely in memory/B+Tree first* and
  **never calls OS VFS `stat`/`open`** on unauthorized or missing hashes
  (eliminating OS page/dentry-cache timing oracles!). On **CAS write**,
  incoming bytes always stream and `fdatasync` to a staging file before atomic
  link-or-discard so commit latency depends solely on caller payload size.
- **Hard server-client authority split & View-Z-Set differential sync:**
  - **Server executes:** All authoritative `ComputeWASM` handlers (making
    `writeAuthorizedBy` unforgeable), all commits, all `StandingDuty` runs, and
    all Tier 1 `GraphIR` IVM operators.
  - **Client worker executes:** `PerSession` store, Tier 2 local formatting/sort
    projections, and disposable `SpeculationOverlay` previews; clients submit
    only verb events, authorized direct UI-slot edits, and
    `SignedGestureAttestation`s.
  - **Never sync raw `4 KB` B+Tree leaves or filter by slot `lastSlotWriteSeq`**
    (raw leaves leak secret sibling columns/rows, and
    `lastSlotWriteSeq > spaceSeq` drops unchanged columns when `Topic #51`
    enters `LIMIT 50`!). Instead, the
    server streams **DBSP View-Z-Set transitions** per subscribed `queryId`
    with session-remapped `WireLabelId: u16`s (redacted per CFC §4.6.4.1 so
    co-holders' DIDs and foreign caveat sources never leak):
    - `ViewRowInsert(queryId, rowKey, fullProjectedTupleBytes, wireLabelIds[])`
      (`+1` entering view—always carries all projected columns!);
    - `ViewRowPatch(queryId, rowKey, dirtyColMask, colBytes, wireLabelIds[])`;
    - `ViewRowRetract(queryId, rowKey, "displaced" | "deleted" | "redacted")`
      (`-1` leaving view, purging OPFS/IndexedDB immediately on `"redacted"`).
  - Short disconnects replay an in-memory `2,048`-entry **View Delta Ring**
    (canceling `+1`/`-1` pairs); long disconnects reconcile a `1.2 KB`
    **Projected View-Row Digest List** (`50 rows * 24 B`), never raw pages.
- **Single-`fdatasync` crash recovery:** All `space.sec` mutations journal as
  `SecOp` records inside `space.vlog` (one sequential `fdatasync` per batch,
  zero dual-file torn-write window). On restart, `space.hot` and `space.sec`
  open at their latest superblock and replay `<= 16 MB` of `space.vlog` in
  `< 20 ms`.

---

## 5. Derived-value persistence and demand-driven execution

### 5.1 Three-tier persistence and label-stratified Differential IVM

| Tier | What qualifies | Where it lives | Lifecycle & replay rule |
| --- | --- | --- | --- |
| **Tier 0: Durable Verifiable Store & Log** | 1. Base authored entities, assertions, and algebraic ops.<br>2. **Settled external sink receipts** (`QueryOutbox`, `CommandOutbox`, `llmTurn`, `agent()`, `compilePattern` outputs + input-digest memos).<br>3. **Cross-boundary attested commitments & §8.12.7 declassification events**. | `space.vlog` + `space.hot` (or `.uvlog` + `.uhot`) | Permanent hash-chained log state required for deterministic replay. |
| **Tier 1: Label-Stratified Incremental View Cache (IVM)** | Shared multi-input `GraphIR` operators: label-stratified `groupBy` aggregates, `EffectiveMask`-partitioned `topK` windows, `BoundedFixpoint`, and inverted indexes. (Foreign-key and `withAspect` joins fuse directly as **stateless index-lookup delta probes** against `space.hot` pre/post-commit MVCC roots, avoiding `4x–6x` DBSP arrangement RAM duplication!) | Server RAM Z-sets keyed on `(tupleBytes, effectiveLabelId)` + disposable `space.ivm` checkpoint | **Never enters `space.vlog`**. Cold wake replays `space.vlog` pre-image frames (`-1 old`, `+1 new`) for `<= 8,192` commits, or bulk-scans `space.hot` (`~4 ms` / `10k` rows). |
| **Tier 2: Fused, Ephemeral & Client-Local Projections** | 1. Single-consumer map/filter chains (fused at compile time).<br>2. Ephemeral cleared LLM token multicast streams.<br>3. `PerSession` filtering/sorting and compiled UI `SlotPatchFrame` bindings. | Transient registers, WebSocket sideband, or client worker WASM | Zero server storage, zero `space.vlog` commits. |

#### Non-commutativity of `topK`, `groupBy`, and `antiJoin` with CFC clearances

Post-filtering a single space-wide `topK(50)` or `count` Z-set by viewer
clearance is unsound: if ranks `1..40` are `TeamA`-confidential, post-filtering
hands a `Public` viewer `10` rows instead of `50` (and leaks the count `40` of
secret rows!), while a single `count` entry either leaks private mentions or
taint-poisons public counts. Tier 1 IVM resolves this without
$O(\text{viewers})$ duplication:

1. **Label-stratified partial aggregates:** Abelian aggregates (`count`, `sum`)
   maintain `(groupKey, existenceConfId) -> partialAgg` (typically `1–4` strata
   per group, invariant across `policyEpoch`). A viewer at ceiling $P$ sums
   strata passing `checkBoundary(c, P)` (carrying ceiling $P$ on open-world
   `cleared` scans, or $L_0$ on `whereExistenceAtMost(L_0)` public badges).
2. **Operator-scoped `EffectiveMask(u, Op)` equivalence classes + personal
   overlays:** Each viewer's clearance is projected onto *only* the `ConfId`s
   present in operator `Op` (`EffectiveMask(u, Op)`), and `topK(K)` pushes
   below `PerUser` `withAspect` joins whenever sort/filter keys are
   space-scoped—collapsing 50 viewers into `2–4` shared role masks! Where
   `topK` sorts by a stratified count including personal strata, Tier 1
   maintains one sorted B+Tree per `SharedRoleMask` ($\le 8$) and merges User
   $u$'s sparse $m_u$-row personal `.uhot` delta on the fly in
   $O(K + m_u \log N)$.
3. **Zero-rebuild `policyEpoch` & `ExpiryTimerWheel` transitions:** Grant
   add/revoke (`policyEpoch++`) or `ExpiryTimerWheel` deadline passage does
   **zero** $O(N)$ base recomputation: it re-projects `EffectiveMask`
   ($M_{\text{old}} \to M_{\text{new}}$), diffs the $K$-row output in `< 50 µs`,
   and pushes `ViewRowRetract("redacted")` + replacement `ViewRowInsert`s.

### 5.2 Demand leases and side-channel-free `StandingDuty` execution

- **Pull-activated demand leases:** Active client queries, one-shot `cf`/FUSE
  reads, and expiring cross-space subscriptions ref-count `GraphIR` sink nodes;
  when ref-counts reach zero, Tier 1 operators pause at `watermarkSeq`.
- **Autonomous `StandingDuty` root demanders:**

```ts
// Shown at module scope.

/**
 * Typed reactive query handle whose row deltas can wake a standing duty.
 */
export interface ReadableQuery<Row> {
  /** Phantom row-type witness for query output projection. */
  readonly rowMarker?: Row;
}

/**
 * Deterministic execution context supplied to a standing duty turn.
 */
export interface DutyContext {
  /** Causal wave ingress timestamp quantized to a one-second grid. */
  readonly eventTimeSec: number;

  /** Deterministic idempotency key derived from the waking causal event. */
  readonly eventKey: string;
}

/**
 * Autonomous background duty registered in a space or per-user duty table.
 */
export interface StandingDutySpec<TriggerRow, OutOp> {
  /** Stable duty name within the pattern module manifest. */
  readonly name: string;

  /** Root query or quantized `#now/N` cadence stream waking this duty. */
  readonly watch: ReadableQuery<TriggerRow>;

  /** Principal whose authority and isolated quota back execution. */
  readonly sponsor: "spaceOwner" | "pieceCreator";

  /** Pure deterministic kernel emitting tuple writes or outbox intents. */
  readonly run: (
    deltaRows: ReadonlyArray<TriggerRow>,
    ctx: DutyContext,
  ) => OutOp;
}
```

  Binding `sponsor: "spaceOwner"` requires space-owner deployment authority
  (preventing unprivileged quota theft). Any `StandingDuty` whose `watch` cone
  exceeds `SpaceMembers` confidentiality executes on the sponsor's dedicated
  `PerUser` worker pool, writes exclusively to `users/<hmac>.uhot` + `.uvlog`
  (`userSeq`, isolated `LabelInterner`, isolated `user.sec` nullifiers), and
  charges a `(sponsorId, confTier)` token bucket—never incrementing `spaceSeq`,
  never contending on the `space.hot` commit thread, and releasing private
  outbox requests on quantized ticks.

---

## 6. UI rendering, precomputation, and trusted UI actions

### 6.1 Static UI templates and `RoleOnlyPrincipal` Hydration Shells

- **Compiled JSX templates (`[UI]` & `[TILE_UI]`):** Static HTML/`cf-*`
  skeletons ship once in `ArtifactBundle`; dynamic expressions bind directly to
  client worker view tuples and post transferable binary `SlotPatchFrame` typed
  arrays (framed by `pieceCodeEpoch`, zero VDOM documents, zero
  `SharedArrayBuffer`).
- **`RoleOnlyPrincipal` Hydration Cache:** Never persist VDOM. Instead, cache
  disposable `LIMIT 50` binary viewport slices at the serving edge keyed by
  `(artifactHash, rootUid, headSpaceSeq, policyEpoch, RoleOnlyPrincipal(role))`.
  Evaluating against synthetic `RoleOnlyPrincipal` (zero `User(did)` atoms,
  zero personal grants, empty personal trust closure) guarantees **zero**
  cross-viewer leak of authored OR-clauses (`User(Alice) ∨ User(Carol)`) or
  personal grants (`< 30–50 ms` first paint, followed immediately by the
  authenticated user's personal overlay delta).

### 6.2 Trust model for trusted UI actions (CFC §3.8, §6.3, Safety Invariant 13)

Every `<UiAction>`, `<UiDisclosure>`, `<UiPicker>`, `<UiPromptSlot>`, and
`<cf-cfc-authorship>` compiles to a static **`UiSurfaceManifest`** descriptor:

```ts
// Shown at module scope.

/**
 * Static manifest entry describing a compiled trusted UI action surface.
 */
export interface UiSurfaceManifest {
  /** Content hash of the verified pattern artifact defining this surface. */
  readonly artifactHash: string;

  /** Dense surface identifier within the artifact's UI template table. */
  readonly surfaceId: number;

  /** `GraphIR` predicate query proving this control is mounted and enabled. */
  readonly reachabilityQueryId: number;

  /** Exact `GraphIR` slot projections for bound capability and scalar args. */
  readonly boundArgumentProjections: ReadonlyArray<{
    readonly paramName: string;
    readonly querySlotPath: string;
  }>;

  /** Integrity atoms required on every slot inside authorship chrome. */
  readonly requiredTextIntegrityAtomIds: ReadonlyArray<number>;

  /** `GraphIR` projections feeding mandatory `<UiDisclosure>` summaries. */
  readonly disclosureProjectionIds: ReadonlyArray<number>;

  /** Structured caveat discharge bindings (CFC Safety Invariant 10). */
  readonly caveatDischarges: ReadonlyArray<{
    readonly caveatKind: string;
    readonly targetSink: string;
    readonly fieldRole: "content" | "routing";
  }>;

  /** Empty-mount scalar schemas for user-typed `<UiPromptSlot>` inputs. */
  readonly localPromptSchemas: ReadonlyArray<{
    readonly slotName: string;
    readonly scalarType: "string" | "number" | "boolean";
  }>;
}

/**
 * Device-signed gesture attestation submitted alongside a trusted UI commit.
 */
export interface SignedGestureAttestation {
  /** Expected active `ArtifactHash` of the target piece. */
  readonly artifactHash: string;

  /** Target surface index in `UiSurfaceManifest`. */
  readonly surfaceId: number;

  /** Space MVCC sequence watermark rendered by the client. */
  readonly renderSpaceSeq: number;

  /** User-partition MVCC sequence watermark rendered by the client. */
  readonly renderUserSeq: number;

  /** Coarse client gesture timestamp checked against 5 s short-intent TTL. */
  readonly gestureTimeSec: number;

  /** Signed `ViewProjectionReceipt` blobs for foreign-space surface inputs. */
  readonly crossSpaceReceipts: ReadonlyArray<Uint8Array>;

  /** Primary key bytes identifying the clicked row in a `<For>` list. */
  readonly rowKeyBytes: Uint8Array;

  /** Content hash of bound arguments computed at `renderSpaceSeq`. */
  readonly boundArgumentsDigest: Uint8Array;

  /** Content hash of rendered `<UiDisclosure>` summaries shown to the user. */
  readonly disclosureDigest: Uint8Array;

  /** Scalar values typed directly into empty-mounted `<UiPromptSlot>` boxes. */
  readonly localPromptValues: Readonly<
    Record<string, string | number | boolean>
  >;

  /** Unique 128-bit nonce preventing replay within the short-intent window. */
  readonly gestureNonce: Uint8Array;

  /** User device signature (and optional WebAuthn `txAuthSimple` assertion). */
  readonly userDeviceSignature: Uint8Array;
}
```

#### Four-step server verification (zero Undo-Arena cliff, zero TOCTOU hole)

1. **Live Point-Witness Read Cone verification (`< 5 µs`, immune to high-rate
   unrelated space traffic):**
   Instead of re-running historical queries inside a small commit-count undo
   buffer (which wraps in seconds under busy traffic and lacks historical
   secondary indexes), the server evaluates the surface's **Point-Witness Read
   Cone** (`reachability`, `boundArguments`, `disclosures`,
   `<cf-cfc-authorship>` text slots, and any `<UiPicker>` candidate row + its
   displayed option label) against **live `commitSeq` `space.hot` + Tier 1
   strata** and checks `lastChangeSeq <= renderSpaceSeq` across the cone:
   - If any disclosure, bound-argument, authorship-text, or picker-label slot
     mutated in `(renderSpaceSeq, commitSeq]` (or `artifactHash` mismatches
     `piece.activeArtifactHash`), the server aborts with
     `StaleDisclosureConflict` so the client refreshes;
   - If a non-disclosure reachability slot mutated, the server resolves just
     that `(entityUid, slotId)` from a time-bounded `15 min` mmap Undo Ring;
   - Thus a user reading a disclosure for 10 minutes while 500,000 unrelated
     chat messages land in the space commits cleanly in $O(1)$!
   - The server verifies display clearance, `boundArgumentsDigest`,
     `disclosureDigest`, structured `caveatDischarges` (Invariant 10),
     `requiredTextIntegrityAtomIds` across all authorship text *and*
     `<UiPicker>` option labels (joining candidate-query selection taint +
     option-row taint), and `commitTimeSec - gestureTimeSec <= 5` for short
     intents (§6.4.4, with `LongIntent` cancellation cells in `space.sec`).
2. **Local `<UiPromptSlot>` drafts and explicit client-OS boundary:**
   `<UiPromptSlot>` controls must mount empty (rejecting pattern-supplied
   pre-filled strings) and accept only Trusted Chrome input events; raw
   capabilities are barred (`<UiPicker>` binds server-verified `rowKeyBytes`).
   While local malware on a rootkitted client OS can simulate keystrokes for
   that user (mitigated optionally via WebAuthn Passkey hardware signing over
   `disclosureDigest`), pattern code and worker state can **never** forge
   unrendered capabilities, bypass text integrity, or replay stale authority.
3. **Lock-free foreign-space freshness recheck at `commitSeq` (CFC §8.2.5):**
   TTLs alone cannot establish revocation freshness. When `crossSpaceReceipts`
   are present, Space A performs a lock-free read-only
   `VerifyReceiptFresh(spaceBDid, seqB, policyEpochB, viewerDid, readBasisHash)`
   RPC against Space B's live `space.sec` and witness watermarks at `commitSeq`
   (failing closed if revoked or unreachable).
4. **Cross-browser Trusted Chrome anti-spoofing:**
   - High-consequence actions (declassification, external egress, ACL/grant
     changes) always open a **host-owned top-layer `<dialog>` (`showModal()`)
     confirmation sheet** immune to pattern layout shifts and CSS overlays,
     mandatory for any request originating from a `<cf-iframe>`.
   - Inline `<UiAction>` controls render inside closed Shadow DOM host chrome
     requiring `isTrusted === true`, Unicode BiDi control stripping on
     disclosures, zero ancestor `transform`/`filter`/`opacity < 1`, synchronous
     `getBoundingClientRect()` stationarity ($\Delta x = \Delta y = 0$), and
     $\ge 300\text{ ms}$ post-`requestAnimationFrame` paint and focus dwell
     (preventing programmatic focus-shift `Enter`/`Space` hijacking across
     Chromium, WebKit, and Gecko).

---

## 7. Rollback, undo, and branching

### 7.1 Separating Branch-Global `space.sec` from Per-Branch Policy Ratchets

Putting `DeclaredPolicyRatchet` or `WriteAuthBindings` in a branch-global table
would cause a `setsrc` rehearsal branch to mutate live `main`, and putting
`derivedShapeConf` in a monotone ratchet would violate CFC §8.12.8 (which
requires `derivedShape` to clear on delete/re-create). Security state therefore
splits cleanly into two layers:

1. **Branch-Global Security Ledger (`space.sec`, journaled as `SecOp(GLOBAL)`
   in `space.vlog` with `(effectiveFromSecSeq, revokedAtSecSeq)` intervals so
   live serving checks *now* while historical audit replay checks *then*):**
   - **`AuthorityEpochLedger`**: Space ACLs, `CfcGrant`s, `LongIntent`
     cancellations, and `IngestChannel` revocations—enforced live across *all*
     branches immediately.
   - **`LinearNullifierSet`**: Domain-separated 256-bit nullifiers gated by CFC
     §2.4 `canFlow(pc, nullifierLabel)` (preventing cross-confidentiality
     nullifier probing), recording pre-send `IntentAttempt(id, attemptNum)`
     claims (§6.5.3) and post-send `IntentConsumed(id)` markers.
   - **`PermanentEgressJournal`**: Written **only post-send** alongside
     `IntentConsumed` before clearing the `Outbox` entry (conforming to CFC
     §8.10.7: never overstating unsent egress!).
2. **Per-Branch Timeline-Monotone Policy Trees (CoW B+Trees in `space.hot`,
   forked $O(1)$ on rehearsal branches, clamped monotonically across Undo and
   PITR within a timeline, retained permanently across `dropSlot`, and
   ratcheted on merge):**
   - **`DeclaredPolicyRatchet`**: maps `(entityUid, slotId)` to
     `(declared.{shape,value,iterate}, declaredInteg, requiredIntegrityFloor)`.
   - **`WriteAuthBindings`**: `(entityUid, slotId) -> WriteAuthId` (preserving
     cross-pattern union entries when one piece upgrades, §8.15.8).
   - *(Note: `derivedShapeConf` lives on the live tuple/map entry itself—frozen
     while the entity/entry exists, deleted when removed, and freshly minted on
     re-creation per §8.12.8.)*

### 7.2 Concrete semantics of the five timeline operations

| Mechanism | How state updates | How security & CFC invariants hold |
| --- | --- | --- |
| **1. Transaction abort** | Resets WASM bump arena + `TxOverlayBuffer` before `seq` assignment. | Post-commit `Outbox` ensures zero external egress; pre-send `IntentAttempt` commits in its own durable micro-commit prior to network bytes. |
| **2. Optimistic client rollback** | Drops rejected entry from client `SpeculationOverlay` (`sinkPolicy: "suppress"`) and replays subsequent local verb intents atop new `SettledWatermark`. | Client never transmits raw ops for non-UI slots and never dispatches outbox requests locally. |
| **3. Multiplayer user-facing undo / redo** | **Server-side opaque pre-image forward commits.** `CommitFrame` pre-images stay server-only under `oldEffectiveLabelId` (preventing blind-overwrite pre-image leaks!). Undo references opaque `(targetSeq, slotId)` and commits a forward CAS copy (`cur == expectedNew`) or refcounted `CounterDelta(-d)`. | Kernel historical-slot copy strips `provenance` atoms, sets `derivedValueConf := oldDerivedConf ⊔ undoGesturePc` (retaining `oldDerivedValueInteg` without client forgery!), and enforces live ACLs, `WriteAuthBindings`, and `DeclaredPolicyRatchet`. |
| **4. Speculative / rehearsal branching & merge** | `fork(parentBranch, forkSeq)` snapshots `space.hot` *including* per-branch `DeclaredPolicyRatchet` + `WriteAuthBindings` in `< 50 µs` (`sinkPolicy: "quarantine"` or `"mock"`). | `setsrc` rehearsals safely test new `WriteAuthBindings` and tightened policies in isolation while consulting live `AuthorityEpochLedger` ACLs. Merging back submits a forward commit on `main` re-verifying every write against `main`'s policy trees and live ACLs. |
| **5. Space-level point-in-time recovery (PITR)** | Appends owner-quorum-signed `RecoveryCommit(targetSeq, reason)` at `headSeq + 1`, restoring entity/assertion values from `targetSeq` without truncating `space.vlog`. | Clamps restored slots to the branch's `DeclaredPolicyRatchet`; keeps `AuthorityEpochLedger` revocations, `LinearNullifierSet` claims, and `PermanentEgressJournal` intact. |

---

## 8. Schema evolution, live upgrades, and migration

### 8.1 Two-phase `setsrc` cutover, schema evolution, and CFC policy rebinding

1. **Named durable state slots & `pieceCodeEpoch` wave fencing:**
   Tier 1/2 nodes have zero stored footprint; durable state slots use explicit
   names (`state("draftTitle", StringSchema)`), retaining
   `DeclaredPolicyRatchet` entries permanently even across `dropSlot`. Every
   piece stores `pieceCodeEpoch: u64` checked in every handler and
   `StandingDuty` MVCC `readBasis`: when `setsrc` activates `ArtifactHash_B` at
   `seq = U`, any in-flight wave from `ArtifactHash_A` aborts cleanly
   (`ArtifactEpochSuperseded`) and re-runs under `B`, eliminating dual-version
   write storms. Connected clients receive an `ArtifactCutoverFrame` pausing
   slot patches until worker `ArtifactBundle_B` loads.
2. **Zero-version structural projections & Two-Phase Expand–Backfill–Cutover
   (never physical mutation on read touch):**
   - *Compatible evolution (`95%+` of changes):* Zero-copy
     `(writerLayoutId, readerProjectionId)` offset tables return default
     constants stamped with `(declaredFieldConfId, EMPTY_INTEG_ID)` (never
     forging writer integrity on schema-substituted defaults, CFC §8.10.3; new
     placeholder-owner policies bind to the recorded piece-creator principal
     without minting content `AuthoredBy` stamps, §8.15.4).
   - *Non-subtyping `migrateTuple` upgrades:* Mutating `space.hot` lazily on
     read page-touches would leave secondary B+Trees (`AssertUnique`, `topK`)
     stale and make `stateRadixRoot` depend on read traffic. Instead, for tables
     `> 4,096` rows, `setsrc` stages `ArtifactHash_B` and runs sequenced
     `MigrateBatchCommit(cursorUid, limit = 2048)` micro-batches (`<= 1.5 ms`
     each, logged in `space.vlog` while dual-maintaining live writes and
     building `idx_v2`), followed by an atomic `ActivateArtifact` commit—keeping
     `stateRadixRoot`, `AssertUnique`, and secondary indexes 100% deterministic.
3. **Scoped verb break certificates & two-class `Outbox` cutover:**
   - Verb compatibility checks both event inputs and `StreamCap<Event, Result>`
     receipt schemas against an in-space inverse demand index
     `idx_recorded_demands(targetPieceUid, memberHash)` so
     `cf piece setsrc --dry-run` reports exact caller blast radius; intentional
     breaks require **Scoped Break Certificates** naming the specific broken
     member/consumer rather than a blanket flag, alongside
     `InterfaceId@major.minor` declarations.
   - At `seq = U`, matching idempotent `QueryOutbox` requests are adopted by
     `B`; stateful `llmDialog` / `agent()` / `CommandOutbox` responses always
     record their settlement receipt and dispatch into `B` only when `B`
     declares a signature-compatible `sinkStableName` (otherwise marking the
     turn `InterruptedByUpgrade`, with `cf piece setsrc --drain-outbox`
     supported for zero-interruption deploys).
4. **Taint-preserving policy evolution & multi-decade replay:**
   `migrateTuple` runs inside the CFC kernel
   (`newDerivedValue = join(oldEffective, migratePc)`) and verifies
   `canUpdateStoreLabel` against `DeclaredPolicyRatchet`. Pinning every
   `ArtifactBundle`, `SchemaLayout`, `PolicyManifest`, `TzdbSnapshotHash`, and
   `UnicodeDataHash` in CAS guarantees bit-identical replay of commit `k` under
   its original `PolicyDigest` and `Then`-epoch `AuthorityEpochLedger`.

### 8.2 CFC specification correspondence & Phase 0 differential validation

Per `docs/development/cfc-spec-correspondence.md`, every security mechanism in
this design is classified before implementation:

| Mechanism | Spec correspondence class | Governing CFC section / required specs action |
| --- | --- | --- |
| Two-stage `SlotLabelRecord` + `TrustGate` CNF + factored `Expires(t)` & value witnesses (§4.3) | **Conforming implementation** | Exact algebraic bijection with CFC §§3.1–3.4, §4.4.5, §4.6.3, §4.8.9, §5.3, §8.10.5, §8.12.6, §8.12.8 |
| Label-stratified `(groupKey, ConfId)` IVM + `EffectiveMask` + `RoleOnlyPrincipal` hydration (§5.1, §6.1) | **Conforming implementation** | Preserves exact per-viewer §8.17 semantics and §3.1.8 OR-clause privacy |
| Network-sealed `<cf-iframe>` CSP + `iframePcLabelId` gate + ephemeral cleared LLM token stream (§1.3) | **Host arrangement** | Host boundary enforcement of CFC §5.1 sink ceilings and `TIMING_SIDE_CHANNELS.md` Channel 6 |
| Live Point-Witness Cone `renderSeq` check + lock-free `VerifyReceiptFresh` RPC (§6.2) | **Conforming implementation** | Exact point-in-time equivalence with §3.8, §6.3, §6.4.4, §8.2.5, Safety Invariants 10 & 13 |
| Multi-issuer stand-off `AssertionTuple` `.uhot` placement & `whereExistenceAtMost` count floor (§3.2) | **Semantic ruling check** | Aligns with §8.17.1–8.17.6; file `commonfabric/specs` PR formalizing multi-partition union under `skipPolicy: "audited"` |
| `RecoveryCommit` PITR clamping against per-branch `DeclaredPolicyRatchet` (§7.2) | **Semantic ruling + Lean proof** | File `commonfabric/specs` PR proving store monotonicity (§8.12.1) across partial historical state restores |

#### Phase 0 validation experiment (3-week prototype: `runtime/prism-proto`)

Build a standalone prototype of `LabelInterner` (two-stage `TrustGate` +
`ExpiryTimerWheel`), `HotTupleStore` + `space.vlog` + `space.sec`,
label-stratified Tier 1 IVM + `ViewRow*` delta emitter, and pooled
`ComputeWASM` (`fabric_pure_v1`), driving randomized multi-principal operation
and revocation traces side-by-side against `main` (`enforce-strict`) as a
**bit-exact query + CFC verdict differential oracle** across two workloads:
- **Workload A (`Topics` Scale Ladder):** `100` $\to$ `1,000` $\to$ `10,000`
  topics with `Namespace.allocateSeq`, RE2 mention parsing, `Mentions`
  backlinks (`Public`, `TeamEng`, and `.uhot` `User(Alice)`), stand-off
  aspects, and `RoleOnlyPrincipal` top-50 cold hydration.
- **Workload B (`LunchPoll` / `FabriChat` Burst):** `5–50` concurrent viewers
  with distinct clearances under `100`-vote / `200`-message bursts.

| Benchmark gate (Apple M-series, single space thread) | Current `main` | Phase 0 target | Expected improvement |
| --- | --- | --- | --- |
| `Topics` single `createNamed` @ `128` topics | `~300–890 ms` | **`< 0.4 ms`** | `> 750x` faster |
| `Topics` seed **`10,000` topics** (time & peak RSS) | Infeasible (`274 s` & `2.6 GB` @ `100`) | **`< 4.0 s` total, `< 160 MB` RSS** | `~1,000x` scale unlock |
| `2,000`-row 2-hop linked projection (`eager-link-read`) | `106.6 ms` (`6,001` schema walks) | **`< 0.3 ms`** (`0` schema walks) | `> 350x` faster |
| `25`-vote burst fan-out across `5` viewers | `~60,000` selector/schema evals | **`< 1.5 ms`** (stratified IVM + `ViewRow*`) | `> 200x` less server CPU |
| Cold artifact load + verification (`451 KB` pattern) | `55.4 ms` JS AST verify + `19.3 ms` SES | **`< 0.5 ms`** hash + pooled WASM | `> 100x` faster |

### 8.3 Coexistence (`BridgeMembrane`) and live space migration

1. **Stage 1 — CTS AOT compiler & `BridgeMembrane` (`v2 <-> v3` coexistence):**
   Compile cast-free `patterns/` modules directly to `ArtifactBundle`s while
   quarantining unmigrated legacy patterns behind a **`BridgeMembrane`**:
   - *Ocap anti-forgery:* `v3` capabilities cross into `v2` SES compartments
     only as frozen `BridgeCell` proxies registered in a kernel-private
     `WeakMap<BridgeCell, KernelCapDescriptor>`; forged `{ "$link": "/of:..." }`
     JSON strings created inside `v2` carry zero authority in `v3`.
   - *Zero `traverse.ts` contagion:* At bind time, the `v2` link's JSON Schema
     compiles once into a demand-leased binary-to-JSON boundary emitter leaf on
     `v3`'s `GraphIR`, preserving all three §8.12.8 store label components and
     all three integrity classes across the membrane.
2. **Stage 2 — Compiled UI templates, ephemeral LLM streaming & client-local
   `PerSession`:**
   Eliminates `[UI]` documents, `PerSession` server rows, and server-execution
   token-streaming regressions across compiled patterns.
3. **Stage 3 — `cf space migrate-v3` & `cf space clone` rehearsal:**
   Reads a `memory/v2` SQLite snapshot, drops `computed:` and `[UI]` rows
   (`> 80%` row reduction), interns `cfc` envelopes into `SlotLabelTable` +
   per-branch `DeclaredPolicyRatchet` + `space.sec`, packs `of:` entities into
   `space.hot` / `.uhot` + Fugue text B-trees, anchors the final `v2` SHA-256
   fingerprint in `space.vlog`, and verifies dual-read equivalence on rehearsed
   clones before atomic cutover.
4. **Stage 4 — Retire `traverse.ts`, SES pattern compartments, and `memory/v2`
   serving waves.**
