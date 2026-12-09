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

1. **Compile patterns ahead of time into visible algebra plus linear-memory
   WASM.** Keep a strict, total, cast-free TypeScript and JSX authoring profile
   (**Fabric TypeScript**) because coding agents excel at statically typed
   TypeScript with fast compiler diagnostics, and lower every pattern ahead of
   time into a content-addressed **`ArtifactBundle`** containing two substrates:
   - **`GraphIR`**: a typed relational and dataflow operator graph (projections,
     equi-joins, anti-joins, incremental aggregates, top-$K$ windows, reactive
     sink requests, static CFC label equations, `writeAuthorizedBy` manifests,
     and UI surface descriptors) that the scheduler and storage engine inspect,
     fuse, and share across viewers.
   - **`ComputeWASM`**: deterministic, fuel-bounded, zero-ambient-import
     WebAssembly pure kernels for scalar/record transforms and finite state
     handlers, eliminating SES compartment crossings (`355 µs` $\to$ `< 40 ns`)
     and load-time JS AST re-verification (`55.4 ms` $\to$ `< 0.5 ms`).
2. **Separate owned entities from stand-off assertions.** Replace monolithic
   mutable JSON arrays with two orthogonal storage primitives: single-owner
   typed **Entities** and multi-issuer **Assertions** (typed directed claims and
   stand-off **Aspects**) addressed via identity-only `ComparableCap<T>`
   capabilities. Backlinks, membership sets, and third-party annotations require
   zero write authority on the target entity, never conflict with target edits,
   never contaminate target integrity or confidentiality, and honor CFC row-set
   rules (§8.17) for existence-confidential links.
3. **Split the verifiable commit log from a binary tuple MVCC store with
   interned `u32` CFC labels.** Store the attested hash-chained history in
   append-only sequential log segments (`space.vlog`) with incremental state
   radix commitments, while serving current and recent MVCC snapshot reads from
   fixed-layout binary tuples in copy-on-write B+Trees (`space.hot`). Intern
   every distinct CFC atom, CNF confidentiality set, propagation-classed
   integrity set, and three-component store `LabelTriple` (`declared`,
   `derived`, `link-carried`, §8.12.8) to a 32-bit `LabelTripleId`, turning
   per-commit schema/flow walks into $O(1)$ integer table lookups and bitset
   operations.
4. **Persist only irreplaceable facts; maintain derivations incrementally on
   demand.** Never write deterministic derived values or UI trees into the
   commit log. Persist only authored state, external effectful sink settlements,
   and cross-boundary declassification/attestation receipts (**Tier 0**).
   Maintain shared `PerSpace` and `PerUser` pipelines incrementally in a
   disposable differential view cache (**Tier 1**), and keep `PerSession` state
   and fine-grained compiled UI template bindings strictly client-local
   (**Tier 2**). Drive work via reference-counted **Demand Leases** plus
   explicit **`StandingDuty`** declarations whose trigger confidentiality bounds
   both downstream effects and per-principal partition/quota accounting.
5. **Verify trusted UI gestures against MVCC snapshots and isolate monotonic
   security state from branching.** Compile `<UiAction>`, `<UiDisclosure>`, and
   `<cf-cfc-authorship>` into static **`UiSurfaceManifest`** descriptors so the
   server independently verifies reachability, rendered-text integrity, and
   bound capability arguments at `renderSeq` while checking fresh ACLs, grant
   revocations, and single-use `IntentOnce` nullifiers at `commitSeq`. Isolate
   monotone `declared` store policies, authority revocations, linear nullifiers,
   and permanent egress records in a branch-invariant **Global Security Ledger
   (`space.sec`)** so optimistic rollbacks, compensating multiplayer undo,
   copy-on-write rehearsal branches, and forward point-in-time recovery commits
   never violate CFC monotonicity or linearity.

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
| `note.test.tsx` cold compile + setup + first assertion | `8.1 s` setup (`5.7 s` compile); `303` linear `wish` reads | Multi-pass TS AST transform + JS emit + unindexed linear space scan per `wish` lookup |
| Estuary `Topics` write storm (production record) | `21 GB` SQLite, `2.29M` commits, `1.38M` `computed:` revisions | Writing derived and `PerSession` values as durable `commit.original` + `revision.data` JSON blobs |

### Why incremental tuning cannot remove `100x–1,000x`

These numbers share one root cause: **the runtime cannot see inside pattern
computations or data layouts.** Because a pattern compiles to opaque JavaScript
closures operating over untyped JSON envelopes (`{ value, cfc, internal }`),
the runtime must:

1. Re-interpret recursive JSON Schemas (`anyOf` branches, `$ref` cycles, link
   precedence) at runtime on every read, diff, and watch evaluation;
2. Materialize, freeze, hash, CFC-envelope, and persist intermediate closures'
   outputs and JSX virtual-DOM nodes as durable database documents because it
   cannot distinguish base state from pure views or fuse adjacent operators;
3. Execute user code inside heavy SES compartments and re-parse JavaScript ASTs
   to block ambient authority; and
4. Re-walk dynamic read traces on every transaction commit to derive CFC labels.

Removing two to three orders of magnitude of latency and memory requires making
**schemas static binary layouts**, **queries and label propagation static
algebra**, **custom logic linear-memory WASM**, and **derivations ephemeral
incremental views**.

```mermaid
flowchart TD
  FTS["Fabric TypeScript (.tsx)"] --> AOT["AOT Compiler & CFC Static Solver"]
  AOT --> GIR["GraphIR (Relational/Dataflow Algebra + Static CFC Equations + UiSurfaceManifest)"]
  AOT --> WASM["ComputeWASM (Deterministic Fuel-Bounded Pure Kernels)"]
  GIR --> IVM["Demand-Driven Differential IVM Engine (Tier 1 Cache)"]
  WASM --> IVM
  IVM <--> HOT["HotTupleStore (space.hot CoW B+Trees + Secondary Indexes)"]
  HOT <--> LBL["LabelInterner (u32 CNF Conf + Classed Integrity + LabelTriple)"]
  HOT --> VLOG["Verifiable Commit Log (space.vlog Hash Chain + State Radix Root)"]
  HOT <--> SEC["Global Security Ledger (space.sec Monotone Policy + Revocations + Nullifiers)"]
  IVM --> CLIENT["Client Replica (Local WASM + PerSession Store + Compiled UI Slot Templates)"]
  CLIENT --> CHROME["Trusted Host Chrome (SignedGestureAttestation -> MVCC Render-Basis Verifier)"]
  CHROME --> HOT
```

---

## 1. Authoring language and execution boundary

### 1.1 Why agent-only authoring favors a strict compiled profile

Two years ago, language models frequently hallucinated syntax in custom DSLs and
needed permissive JavaScript idioms with runtime reflection. Frontier coding
agents invert that constraint: they already have deep pretraining fluency in
TypeScript and JSX, and when given a fast, deterministic compiler with
structured error diagnostics, they converge reliably in one or two edit-check
iterations. What harms agent velocity—and runtime speed—is **implicit runtime
magic** (subtle JS closure capture rules, dynamic schema fallbacks, untyped
casts, and reactive feedback loops discovered only under load).

The authoring language is **Fabric TypeScript**: a strict, total, cast-free
subset of TypeScript and JSX using familiar module syntax, compiled ahead of
time (in `< 30 ms` via a Rust/SWC-based frontend) into a signed,
content-addressed **`ArtifactBundle`**:

1. **`GraphIR` (Declarative Relational & Reactive Topology):** All schema
   layouts, entity/assertion queries (`filter`, `project`, `join`, `withAspect`,
   `groupBy`, `aggregate`, `topK`), reactive dependencies, `StandingDuty`
   triggers, external reactive sinks (`fetchData`, `llmTurn`, `compilePattern`),
   verb exports, static CFC label transfer functions, `writeAuthorizedBy` slot
   tables, and `UiSurfaceManifest` templates. Because `GraphIR` is first-class
   algebra rather than opaque JS callbacks, the engine performs **column
   projection pushdown, index selection, operator fusion, multi-viewer query
   sharing, and compile-time CFC flow verification**.
2. **`ComputeWASM` (Deterministic Linear-Memory Pure Kernels):** Non-relational
   scalar and structural logic—string parsing, Markdown tokenization, domain
   formatting, custom reducers, and finite handler state-transition bodies—is
   lowered directly to **WebAssembly Core 2.0** modules running in isolated
   linear memory with:
   - **Zero ambient WASI or host imports** (only pure typed tuple-buffer ABI
     entry points: `(input_ptr, input_len) -> (output_ptr, output_len)` for
     pure kernels, and `(state_view_ptr, event_ptr, ctx_ptr) -> op_batch_ptr`
     for handlers);
   - **Canonical deterministic execution** (canonical NaN bit patterns,
     fixed-seed hashing, deterministic UTF-8 string collation matching
     `@commonfabric/text/utf8`, and explicit compiler-instrumented fuel counters
     trapping cleanly on budget exhaustion); and
   - **Native AOT/JIT execution speed** (`~20–40 ns` per host-to-WASM call
     via pre-instantiated linear-memory arenas, replacing the `355 µs` SES
     compartment boundary—an `~10,000x` reduction in boundary overhead).

### 1.2 Exact boundary: what is excluded vs. what remains expressible

The compiler rejects dynamic JavaScript features that defeat static memory
layout, determinism, ocap isolation, or algebraic query optimization, returning
machine-readable fix hints to the authoring agent:

| Excluded construct | Why excluded | Expressible replacement in Fabric TypeScript |
| --- | --- | --- |
| `eval`, `new Function`, dynamic `import()`, runtime monkey-patching, `Proxy` | Defeats AOT verification and static `ArtifactHash` code identity | `compilePattern` reactive sink producing a verified `ArtifactCap`, mounted via `instantiate` |
| Arbitrary class instances, prototype chains, mutable module globals/singletons | Breaks instance isolation, deterministic replay, and binary tuple layout | Algebraic data types (discriminated unions + records) and scoped `state()` slots |
| `any`, `as unknown as T`, dynamic property keys on fixed records, runtime JSON Schema construction | Forces runtime schema interpretation (`traverse.ts`) and hides CFC field paths | Static generic schemas, `KeyedMap<K, V>` collections, and structural reader projections |
| Imperative `async` / `await`, Promises, `setTimeout`, `Date.now()`, `Math.random()` | Opens timing side channels (`TIMING_SIDE_CHANNELS.md`) and breaks replay determinism | Declarative reactive sinks (`fetchData`, `llmTurn`), quantized `#now/N` cadence wishes, and handler `ctx.eventTime` / `ctx.eventKey` |
| Unbounded loops or general recursion in pure kernels | Risks non-termination in shared serving waves | Relational collection operators + fuel-bounded structural iteration (`MAX_KERNEL_FUEL`) |
| Capturing reactive `Cell` handles inside untyped heap closures | Hides dependency edges from `GraphIR` and leaks subscriptions | Explicit `GraphIR` combinators and serializable `FactoryCap<In, Out>` bindings |
| Direct DOM / `window` access in pattern modules | Breaks server/worker execution and trusted UI isolation | Compiled JSX `cf-*` templates, or isolated `cf-iframe` browser guest bundles |

### 1.3 Validation against real `patterns/` workloads

Checking this boundary against representative non-trivial patterns in
`patterns/` confirms full expressibility without workarounds:

1. **Dynamic composition (`Note`, `Topics`, `Suggestion`):**
   - *Sub-pattern embedding and dynamic lists:* In `Topics` (`main.tsx` +
     `topic.tsx`), instantiating a `Topic` per board entry compiles to a
     **parameterized `GraphIR` template** backed by a `Topic` entity table—not
     $N$ JavaScript closure graphs in memory. Adding a topic inserts one binary
     tuple (`< 500 B`) rather than allocating `26 MB` of reactive JS closures
     and persisted derived documents.
   - *Capability discovery (`wish`):* `wish({ query: "#mentionable" })` in
     `Note` compiles to an $O(\log N)$ lookup against `idx_wish_catalog` keyed
     by `(interfaceSchemaId, tagHash)`, replacing the `303`-document linear scan
     observed in `note.test.tsx`.
   - *Runtime agent-generated code (`compileAndRun`):* In `Suggestion`, an LLM
     proposes new pattern source. The pattern emits a `compilePattern({ files })`
     reactive sink request; the out-of-process compiler service type-checks,
     solves CFC equations, compiles `GraphIR` + `ComputeWASM`, pins the
     resulting `ArtifactBundle` in CAS, and returns a typed `ArtifactCap` that
     `instantiate` mounts in `< 1 ms`.
2. **Multi-user collaborative workflows (`FabriChatRoom`, `Topics`, `Note`):**
   - `FabriChatRoom` combines `PerSpace` messages, reactions, and channel links,
     `PerUser` unread watermarks, and `PerSession` transient UI state
     (`editingMessageId`, reaction picker open state, scroll selection). All
     three scopes, mergeable keyed reactions, `NamespaceAllocateSeq` for
     `Topics` `createNamed` (`top/42`), and collaborative text operations
     (`CollabTextOp` for `Note` rich-text editing) are native `GraphIR` and
     storage primitives.
3. **LLM and agent tool loops (`cfc-agent-prompt-injection-demo`,
   `Suggestion`):**
   - Multi-turn agent loops (`agent()` and `llmDialog`) compile to a **reactive
     turn state machine** over an append-only `AgentTranscript` entity table.
   - Tool definitions (`defineItemTools`, `readWriteTools`, custom pattern
     verbs) compile to JSON-Schema tool manifests paired with typed handler
     dispatch targets.
   - Capability handles passed into the model context are serialized as
     turn-scoped opaque slot tokens (`{ "@cap": 7 }`) backed by the turn's
     server-side `CapabilityTable`—never raw entity UIDs that a prompt-injected
     model could guess or forge. When the model emits a tool call, the runtime
     resolves `{ "@cap": 7 }` from that turn's table, joins the current
     transcript's accumulated `pc` confidentiality and integrity into the tool
     handler's execution context, and enforces the target cell's or sink's
     `requiredIntegrity` / exchange rules before committing tool writes or
     continuing to turn $t + 1$.
4. **Bespoke client UIs (`iframe-signal-atlas`, `iframe-verb-list`,
   `iframe-cursor-canvas`):**
   - Arbitrary client libraries (React, D3, Phaser, Babylon.js, Canvas/WebGL)
     never run inside the pattern compute substrate. They ship as static client
     bundle blobs inside `<cf-iframe src={guestBundleBlob}>` running in an
     opaque `sandbox="allow-scripts"` null-origin browser iframe.
   - The host shell bridges the iframe over a typed, CFC-enforced `MessagePort`
     protocol supporting exactly four capabilities declared on `<cf-iframe>`:
     1. Path-scoped tuple subscriptions and mergeable writes (`iframe-verb-list`);
     2. Read/write projections into a client-side SQLite-WASM replica synced
        from typed entity tables (`iframe-signal-atlas`);
     3. Typed verb stream invocations (`sendEvent(streamSlot, payload)`); and
     4. Ephemeral peer-to-peer / WebSocket presence channels (`ephemeralRoom`)
        that broadcast transient cursor/viewport frames directly among active
        viewers with **zero durable commits** (`iframe-cursor-canvas`).

---

## 2. Design principles for security, privacy, and emergent composition

### 2.1 Four axioms for CFC + uncoordinated emergent composition

Combining Contextual Flow Control with the requirement that independently
authored patterns compose emergently—without shared knowledge, central schema
coordination, or mutual trust—yields four architectural axioms:

1. **Zero ambient authority in code (`Code != Principal`).** A compiled
   `ArtifactBundle` holds zero authority over spaces, entities, principals,
   clocks, or networks. Its `ArtifactHash` establishes only
   `VerifiedCodeIdentity(artifactHash, exportSymbol)` (CFC §3.5), which data
   owners may reference in `writeAuthorizedBy` (§8.15) or integrity-guarded
   exchange policies. Two patterns authored independently compose safely because
   authority enters exclusively through capability arguments passed at binding
   time.
2. **Column-exact least-privilege projection.** In an emergent ecosystem, an
   entity such as a `Person` or `Topic` accumulates fields of varying
   sensitivity (`displayName` is public; `privateEmail` or `draftNotes` is
   restricted). Because `GraphIR` compiles every consumer against a structural
   demand projection (`SELECT displayName, avatarBlob`), unused sibling fields
   are never read, never transferred to the client, and never joined into the
   consumer's `pc` taint.
3. **Conjunctive taint with location-scoped guarded release.** Confidentiality
   is represented in conjunctive normal form (`CNF`: a conjunction of
   disjunctive `Clause`s, CFC §3.2) and integrity as a conjunction of
   propagation-classed atoms (`value-bound`, `hereditary`, `provenance`, CFC
   §3.3). Value-intrinsic exchange rules evaluate per consumed source location
   before joining across inputs (CFC §4.6.3, §5.3), guaranteeing that combining
   an endorsed public template with an untrusted secret note never allows the
   template's endorsement to release the note's secrecy.
4. **Composition via capabilities, verb streams, and stand-off assertions—never
   foreign array mutation.** Patterns interact only by projecting readable
   fields, sending typed events to authorized `StreamCap<E>` verb ports, or
   publishing stand-off `Assertion`s in their own authority domain.

### 2.2 Strict object-capability discipline and external ID boundaries

Every internal reference in Fabric TypeScript is an unforgeable capability value
stored in a protected **Capability Slot Table** managed by the runtime kernel—it
is never a string or integer that pattern code can synthesize, slice, or parse:

```ts
// Phantom brands enforcing kernel-backed capability hierarchy.
declare const COMPARE_RIGHT: unique symbol;
declare const READ_RIGHT: unique symbol;
declare const WRITE_RIGHT: unique symbol;
declare const SEND_RIGHT: unique symbol;

/** Identity-only handle: permits equality joins and stand-off assertions only. */
export interface ComparableCap<T> {
  readonly [COMPARE_RIGHT]: T;
}

/** Read handle attenuated to structural projection P and link-carried label. */
export interface ReadCap<P> extends ComparableCap<P> {
  readonly [READ_RIGHT]: P;
}

/** Write handle gated by field writeAuthorizedBy and store policy. */
export interface WriteCap<T> extends ReadCap<T> {
  readonly [WRITE_RIGHT]: T;
}

/** Invoke-only verb stream capability. */
export interface StreamCap<Event> {
  readonly [SEND_RIGHT]: (event: Event) => void;
}
```

At the binary tuple layer, a capability slot holds an index into the owning
tuple's kernel-validated **Capability Descriptor Array**:
`{ spaceDidId, entityUid, rightsMask, projSchemaId, linkConfId }`. Raw strings
in pattern memory cannot be cast or deserialized into a capability slot. Deterministic content-derived entity addresses (`TrustedDerivedId`, CFC
§2.4) are minted exclusively by a privileged kernel primitive
`deriveEntityCap(namespaceCap, canonicalKey)` which stamps
`DerivedByTrustedHash` runtime integrity and joins the `canonicalKey`'s
confidentiality into the resulting handle's `linkConfId` and entity `shape`
label.

Where human-meaningful or external identifiers cross into the fabric, they pass
through three explicit boundary types:

1. **Scoped natural keys (`NamespaceCap<Key, Target>`):** Human-facing names
   such as `top/42` in `Topics` or `#general` in `FabriChat` are entries in an
   explicit `Namespace` entity, never global ambient lookup keys. Resolving
   `"top/42"` requires holding a `ReadCap` on that specific `Namespace`
   instance; the lookup joins the namespace row's confidentiality and integrity
   into the returned `link-carried` label, and unprivileged code without the
   `NamespaceCap` cannot probe or enumerate names.
2. **External data locators (`ExternalLocator` + split-mint ingestion):** URLs,
   Gmail message IDs, calendar UIDs, and Git commit SHAs are plain value structs
   (`{ system: "gmail", externalId: string }`) carrying zero fabric authority. A
   connector instance maintains its own private keyed index
   `(externalId) -> WriteCap<SyncedEmail>` inside its space partition. Inbound
   payloads enter through the **split-mint provenance seam**: the trusted ingest
   adapter strips any `{ "@cap": ... }` or link-shaped JSON keys as inert text
   and stamps `IngestedFrom(channelId, verifiedOrigin)` integrity plus the
   channel's declared confidentiality ceiling.
3. **Webhooks and unauthenticated external senders (`IngestChannel`):** External
   services without a Fabric DID post to `https://<host>/ingest/<bearerToken>`,
   where `<bearerToken>` encodes an unguessable 256-bit capability secret mapped
   to one `IngestChannel` row in the target space. The edge router validates the
   token against active (non-revoked) channels, enforces payload size and
   token-bucket rate limits, and appends an immutable entry directly to that
   channel's bound `Journal` entity—granting zero read feedback and zero ambient
   graph reachability.

### 2.3 Formalizing timing side-channel resistance via convergent reactivity

Following `docs/specs/sandboxing/TIMING_SIDE_CHANNELS.md`, the architecture
eliminates internal sub-second clocks and external network phase oracles by
enforcing **Deterministic Batch-Quiescent Convergent Reactivity**:

1. **Clockless, fuel-deterministic inner execution:** Neither `GraphIR`
   operators nor `ComputeWASM` kernels have access to wall-clock timers,
   `performance.now()`, `SharedArrayBuffer`, concurrent worker threads, or OS
   sockets. Within a turn, operator evaluation order is a deterministic function
   of the static `GraphIR` topological sort, so no internal race condition can
   convert execution latency into stored data bits.
2. **Coarse causal `eventTime` propagation:** At external ingress (user gesture,
   webhook arrival, scheduled cadence tick, or outbox response arrival), the
   host assigns `eventTimeSec = floor(wallClockUnixSeconds)` (`1 s` resolution).
   Every downstream handler, `StandingDuty`, and reactive derivation awakened in
   the resulting causal wave inherits that exact frozen `eventTimeSec`. Chained
   handlers cannot measure how long an upstream derivation took by comparing
   timestamps across waves.
3. **Per-source token-bucket ingress shaping:** High-rate external triggers
   (`$value` keystrokes, pointer streams, inbound webhook bursts) pass through a
   per-source token bucket (`BURST_CAPACITY = 8`, `REFILL_RATE = 1 token/s`):
   - Discrete verb events queue FIFO without drop, draining once per second
     after burst exhaustion;
   - Continuous value bindings (`$value`) coalesce to last-value-wins while
     queued, bounding sustained timing modulation from interactive sources to a
     `1 Hz` grid.
4. **Why egress (`fetch`, `llm`, `compilePattern`) is strictly reactive outbox
   state rather than imperative `await`:** If pattern code could write
   `const a = await fetch(u1); if (secret) heavyWork(); const b = await fetch(u2);`,
   an external adversary controlling `u1` and `u2` would observe $\Delta t$
   between the two HTTP arrivals as a high-precision wall-clock oracle over
   `secret` (`TIMING_SIDE_CHANNELS.md` Channel 7). Instead:
   - External requests are **declarative reactive sink projections** materialized
     into the space's `Outbox` table **only after** the synchronous wave reaches
     quiescence and commits, and **only if** the request's joined input label
     (`pc ⊔ argLabels`) satisfies the sink's CFC confidentiality ceiling and
     exchange policy;
   - All outbox intents produced in the same wave release together at the next
     quantized dispatch tick, erasing intra-wave ordering and compute-duration
     signals; and
   - When the external response arrives, the host injects it as a new quantized
     ingress transaction (`eventTimeSec = floor(arrivalSec)`), re-converging the
     reactive graph deterministically.
5. **Sealing the `pending` 1-bit readiness channel (CFC §8.17.6 rule 2):**
   Observing that an `llmTurn` or `fetchData` node flipped from `idle` to
   `pending` reveals that its upstream inputs changed. Therefore, the kernel
   stamps every sink output's `{ status, pending, error }` metadata slots with
   the **exact confidentiality join of the sink request's inputs**
   (`requestLabelId`). A public view cannot read or render the `pending` spinner
   of a secret-triggered sink unless an explicit release rule permits it.

---

## 3. Data model and uncoordinated composition

### 3.1 Entities + Stand-Off Assertions

In `memory/v2`, all relationships are encoded by embedding link arrays inside
mutable JSON documents (`topic.references`, `target.backlinks`,
`board.topics`). That forces an author either to mutate a shared parent array
(demanding write authority on the target, serializing concurrent writers onto
one array revision, and mixing every writer's CFC taint onto the array) or to
perform closed-world $O(N^2)$ scans (`Topics` `crossrefTable`).

The redesigned data model separates **Entities** from **Assertions**:

- **`Entity<S>` (Single-Owner Structured Record):** Created by one pattern
  instance, stored as a fixed-layout binary tuple keyed by `entityUid: u128`,
  with per-field `writeAuthorizedBy` code-identity sets and per-field
  `LabelTripleId`s.
- **`Assertion<R>` (Multi-Issuer Directed Relation / Stand-Off Claim):** A
  first-class tuple stored in the **issuer's** authority partition, referencing
  one or more `ComparableCap` targets without mutating them:

```text
AssertionTuple {
  assertionUid:       u128,          // deterministic or random capability ID
  relationSchemaId:   u32,           // e.g. Mentions, MemberOf, ReviewAspect
  subjectCap:         ComparableCap, // source entity or collection handle
  targetCap:          ComparableCap, // target entity handle (no write right needed!)
  issuerPrincipalId:  u32,           // authenticated principal or space authority
  issuerArtifactId:   u32,           // VerifiedCodeIdentity of emitting module
  existenceLabelId:   u32,           // CFC LabelTriple governing row existence!
  payloadTupleBytes:  InlineOrSlice, // typed relation/annotation fields
  payloadLabelIds:    u32[K],        // per-column CFC LabelTriples on payload
}
```

Only the authorized issuer (`writeAuthorizedBy` on the assertion's owning
pattern instance) can update or retract its own `AssertionTuple`.

### 3.2 Validation 1: Backlinks and general membership-statement sets

Consider three uncoordinated actors referencing `Topic_42`:
- A public `Topic_19` whose body mentions `Topic_42`;
- An external GitHub PR connector asserting `LinkedPullRequest(PR_811 -> Topic_42)`;
- Alice's private `Note_Secret` (confidentiality: `User(Alice)`) mentioning
  `Topic_42` and adding `Topic_42` to Alice's private `"Promotion Packet"` set.

#### Write path (zero target contention, zero target write authority)
Each actor holds only a `ComparableCap<Topic>` (obtainable from any
`ReadCap<Topic>` by attenuation) and commits an `AssertionTuple` in its own
write partition:
- `Topic_19` emits
  `Mentions(Topic_19 -> Topic_42, existence = Public)`;
- The GitHub connector emits
  `Mentions(PR_811 -> Topic_42, existence = TeamEng)`;
- Alice's private note emits
  `Mentions(Note_Secret -> Topic_42, existence = User(Alice))` and
  `MemberOf(PromotionSet -> Topic_42, existence = User(Alice))`.

`Topic_42` itself undergoes **zero writes**, **zero revision increments**,
**zero conflict checks**, and **zero taint changes**.

#### Index and CFC row-set read path (§8.17 `fail` vs. `cleared`)
The storage engine maintains two native covering B+Tree indexes over assertions:
- **Reverse index (backlinks / inbound memberships):**
  `idx_assert_rev(targetUid, relationSchemaId, existenceConfId, assertionUid)`
- **Forward index (set members / outbound links):**
  `idx_assert_fwd(subjectUid, relationSchemaId, existenceConfId, assertionUid)`

Because independent principals may attach secret assertions to a public target,
every relational set scan over multi-issuer assertions must declare an explicit
CFC row-set mode (§8.17):

1. **`rowMode: "fail"` (strict closed-set read, default for authoritative
   accounting):** Every matching row in the index must satisfy
   `canFlow(row.existenceConfId, readerCeiling)`. If any matching row is
   uncleared, the query refuses with `CfcRowExistenceDenied` rather than
   returning a partial total.
2. **`rowMode: "cleared"` (policy-declared reader-cleared open-world view,
   implementing §8.17 `skip` for multi-issuer relation discovery):** The index
   scan filters entries directly by `canFlow(existenceConfId, viewerClearanceId)`:
   - When **Bob** (cleared for `Public` and `TeamEng`, not `User(Alice)`) views
     `Topic_42`, the reverse index scan visits only `(Public)` and `(TeamEng)`
     sub-ranges. Bob sees `Topic_19` and `PR_811`. Alice's private link is
     stored under `User(Alice)` (and if cross-space, inside Alice's own home
     space index!), so Bob observes **zero existence leak, zero count delta, and
     zero `spaceSeq` perturbation**.
   - When **Alice** views `Topic_42`, her composite view clearance includes
     `User(Alice)` (plus her local home-space replica join). She sees
     `Topic_19`, `PR_811`, and `Note_Secret` merged seamlessly. Crucially, the
     returned row for `Note_Secret` carries `rowLabel = User(Alice)`: if Alice's
     UI renders it, that UI slot is marked `User(Alice)`, and any attempt by a
     pattern to write `backlinks.length` back into a `Public` field on
     `Topic_42` is statically rejected by the compiler unless the query
     explicitly constrained the scan to `whereExistenceAtMost(Public)`!

### 3.3 Validation 2: Annotations without write authority or taint contamination

Stand-off **Aspects** model third-party or personal annotations—margin notes,
moderation flags, security review sign-offs, personal priority pins, or
untrusted LLM-generated summaries—attached to an existing entity without
touching the entity itself.

```ts
declare const COMPARE_RIGHT: unique symbol;

/** Identity-only capability handle permitting stand-off targeting and joins. */
export interface ComparableCap<T> {
  readonly [COMPARE_RIGHT]: T;
}

/** Stand-off aspect schema attached to any entity via ComparableCap. */
export interface AspectDef<Target, Payload, Cardinality extends "one" | "many"> {
  readonly aspectName: string;
  readonly cardinality: Cardinality;
  readonly marker?: { readonly target: Target; readonly payload: Payload };
}

/** Provenance-preserving wrapper returned for each joined aspect field. */
export interface Provenanced<T> {
  readonly value: T;
  readonly authorDid: string;
  readonly verifiedArtifactHash: string;
}

/** Declarative query builder supporting zero-contamination aspect left-joins. */
export interface EntityQuery<Row> {
  withAspect<K extends string, Target, Payload>(
    alias: K,
    aspect: AspectDef<Target, Payload, "one">,
    filter: { readonly issuer: "currentUser" | string },
  ): EntityQuery<Row & { readonly [P in K]: Provenanced<Payload> | undefined }>;

  withAspects<K extends string, Target, Payload>(
    alias: K,
    aspect: AspectDef<Target, Payload, "many">,
    options: { readonly rowMode: "fail" | "cleared" },
  ): EntityQuery<Row & { readonly [P in K]: ReadonlyArray<Provenanced<Payload>> }>;
}

// Concrete usage: combining a public Topic with a personal margin note
// and multi-issuer security reviews without touching Topic's storage or taint.
interface TopicRow {
  readonly cap: ComparableCap<TopicRow>;
  readonly title: string;
  readonly summary: string;
}

declare const PersonalMarginNote: AspectDef<
  TopicRow,
  { readonly privateComment: string; readonly priority: number },
  "one"
>;

declare const SecuritySignOff: AspectDef<
  TopicRow,
  { readonly verdict: "approved" | "changes-requested"; readonly rationale: string },
  "many"
>;

export function buildAnnotatedTopicsQuery(
  topics: EntityQuery<TopicRow>,
): EntityQuery<
  TopicRow & {
    readonly myMargin:
      | Provenanced<{ readonly privateComment: string; readonly priority: number }>
      | undefined;
    readonly signOffs: ReadonlyArray<
      Provenanced<{
        readonly verdict: "approved" | "changes-requested";
        readonly rationale: string;
      }>
    >;
  }
> {
  return topics
    .withAspect("myMargin", PersonalMarginNote, { issuer: "currentUser" })
    .withAspects("signOffs", SecuritySignOff, { rowMode: "cleared" });
}
```

Why this resolves both security and ergonomics cleanly:

1. **No target write authority required:** Emitting a `PersonalMarginNote` or
   `SecuritySignOff` writes an `AssertionTuple` authorized by the annotator's
   pattern and principal; `TopicRow`'s `writeAuthorizedBy` is never consulted
   or widened.
2. **Column-exact provenance and zero taint contamination:** In the joined
   projection tuple, each column keeps its own `LabelTripleId`:
   - `row.title` retains `Public` confidentiality and `AuthoredBy(TopicAuthor)`
     integrity;
   - `row.myMargin.value.privateComment` carries `Confidential(CurrentUser)` and
     `AuthoredBy(CurrentUser)`;
   - An untrusted LLM triage bot writing a `TriageSummary` aspect stamps
     `DerivedFromUntrustedLLM` on `row.triage.value` while leaving `row.title`
     and `row.signOffs` completely untainted. A downstream deployment gate can
     require `AuthoredBy(SecurityReviewer)` on `row.signOffs` without caring
     whether low-integrity bots also annotated the same topic.
3. **$O(1)$ incremental join cost:** `withAspect` compiles in `GraphIR` to an
   indexed hash/merge left-join over `idx_assert_rev(targetUid, aspectId)`.

---

## 4. Storage model

### 4.1 Concrete delta relative to `memory/v2`

| Dimension | `memory/v2` today | First-principles storage engine (`v3`) |
| --- | --- | --- |
| **Physical layout** | Single SQLite file per space storing full JSON twice (`commit.original` + `revision.data`) | Split **`space.vlog`** (append-only verifiable segment log), **`space.hot`** (mmap CoW B+Tree fixed binary tuples), and **`space.sec`** (branch-invariant security ledger) |
| **Head read cost** | Join `head` $\to$ `revision`, scan `selectLatestBase`, load `snapshot`, replay up to 10 JSON patches, JSON-parse, `traverseSchema` (`10–53 µs`) | Direct mmap slice read of fixed binary tuple slots (`< 200 ns`, zero JSON parse, zero patch replay, zero schema walk) |
| **Derived & UI values** | Stored in `commit` and `revision` (`1.38M` of `2.22M` rows on September `Topics`) | **Zero** derived or UI rows in `space.vlog` or `space.hot`; optional disposable `space.ivm` checkpoint |
| **CFC label storage** | Nested JSON `cfc` path-map trees inside every document, re-parsed and diffed per commit | Interned 4-byte `LabelTripleId (u32)` per tuple slot backed by in-memory bitset/table `LabelInterner` |
| **Scopes (`space`/`user`/`session`)** | All three persisted in one SQLite table keyed by `scope_key`, sharing one commit lock and watch loop | `session` is **100% client-local**; `user` lives in isolated per-principal B+Tree partitions (`userSeq`); `space` uses `spaceSeq` |
| **Conflict granularity** | JSON path prefix overlap + special `op_*` tables; namespace maps (`Topics` `names`) conflict globally | `(entityUid, slotId)` and `(mapUid, itemKey)` MVCC watermarks + native algebraic ops including atomic `NamespaceAllocateSeq` |
| **Watch fan-out** | Re-evaluates root selectors and JSON Schemas per session on server main thread | Evaluates `PerSpace` slot deltas **once per commit batch**, filtering outbound binary frames per session via `O(1)` `u32` clearance table lookup |

### 4.2 On-disk representation: hot binary tuples vs. verifiable history

Each space directory holds three coordinated files (plus out-of-line CAS blobs):

1. **`space.vlog` (Verifiable Append-Only Commit Log):**
   - Immutable, sequentially written `64 MB` segment files containing dense
     binary `CommitFrame` records (`seq`, `prevLogHash`, `stateRadixRoot`,
     `secLedgerRoot`, `principalId`, `sessionId`, `localSeq`, `eventTimeSec`,
     `artifactId`, `policyDigestId`, `readBasis`, `ops[]`, and `Ed25519Sig`).
   - Every commit updates an incremental 256-bit sparse radix tree over
     `(entityUid, slotId) -> H(rawSlotBytes || labelTripleId)`, embedding
     `stateRadixRoot` in the signed frame so light clients and external auditors
     can verify inclusion proofs and deterministic execution transitions without
     duplicating JSON documents.
   - Sealed historical segments compress with trained Zstd dictionaries (`~6–10x`
     smaller than `commit.original` JSON) and archive directly to cold object
     storage while keeping a compact `(sessionId, localSeq) -> (seq, resultHash)`
     deduplication Cuckoo/B-tree index hot for idempotent client retries.
2. **`space.hot` (Materialized Binary Tuple MVCC Engine):**
   - Copy-on-write page-aligned B+Trees (`4 KB` pages, dual superblock atomic
     root swap, zero WAL-checkpoint stalls for readers).
   - Every `SchemaLayout` assigns each field a static byte offset:

```text
BinaryEntityTuple Header (32 bytes):
  [0..16]   entityUid: u128
  [16..20]  schemaLayoutId: u32
  [20..24]  capTableOffset: u32
  [24..32]  headWriteSeq: u64

Per-Slot Directory Entry (12 bytes * F fields):
  [0..4]    labelTripleId: u32      // declared + derived(value/shape) + link-carried
  [4..8]    lastSlotWriteSeq: u32   // relative delta or epoch seq for slot-exact MVCC
  [8..12]   valueWordOrSlice: u32   // inline scalar/bool/offset into tuple tail arena
```

   - **Recent MVCC window in RAM/undo pages:** When a slot updates at `seq`, the
     previous `(slotId, oldWriteSeq, oldLabelTripleId, oldValueBytes)` is pushed
     into a bounded circular **MVCC Undo Arena** retained for the active
     snapshot horizon (e.g., last `5 minutes` or `4,096` commits). Point-in-time
     reads at `renderSeq` (for trusted UI verification or in-flight waves)
     reconstruct exact slot state at `renderSeq` in nanoseconds without scanning
     `space.vlog`.

### 4.3 Interned CFC labels and $O(1)$ policy checking

Across an entire populated space, millions of tuple slots share at most a few
thousand distinct combinations of CFC labels and write-authority policies. The
storage engine persists an append-only **`LabelInterner`** table mapped directly
into memory:

1. **`AtomTable`**: Interns canonical CFC atoms (`User("did:...")`,
   `Role("editors")`, `AuthoredBy("did:...")`, `VerifiedCode(hash, sym)`,
   `Expires(epochSec)`) to `AtomId: u32`. Time-bounded `Expires(t)` atoms index
   their expiry threshold in a side array so validity checks compare
   `minExpirySec > commitTimeSec` in one integer compare.
2. **`ConfTable`**: Interns minimal-antichain CNF confidentiality sets
   (`ClauseId[]`, sorted and absorption-reduced) to `ConfId: u32`, with a
   64-bit bloom/roaring summary mask for fast rejection.
3. **`IntegTable`**: Interns conjunctive integrity sets split into the three
   normative CFC propagation bitsets (`valueBound`, `hereditary`, `provenance`)
   to `IntegId: u32`. Identity/copy transitions (`passThrough`, `exactCopyOf`)
   preserve all three bitsets; non-copy derivations automatically mask out
   `valueBound` in one bitwise `&`!
4. **`WriteAuthTable`**: Interns `writeAuthorizedBy` sets of
   `(artifactHash, symbol)` pairs plus `requiredIntegrity` write floors (§8.15,
   §8.12.4.1) to `WriteAuthId: u32`.
5. **`LabelTripleTable`** (implementing all three §8.12.8 store components):
   maps `(declaredConf, declaredInteg, derivedValueConf, derivedValueInteg,
   derivedShapeConf, linkCarriedConf, writeAuth)` to `LabelTripleId: u32`.

Because `LabelTripleId`s are dense integers:
- `joinConf(a, b)` and `joinInteg(a, b)` hit an L1-resident `(u32, u32) -> u32`
  open-addressed memo cache (`< 5 ns` on hit);
- Overwriting a field updates `derivedValueConf` and `derivedValueInteg`
  (replace-on-overwrite, §8.12.8), leaves **`derivedShapeConf` frozen at
  entity/row creation**, checks `declared` monotonicity via
  `canUpdateStoreLabel(old.declared, new.declared)`, and verifies the writer's
  `(artifactId, symbolId)` is a member of `writeAuth`—all in `< 30 ns` per
  written slot; and
- Active `CfcGrant`s and exchange rules in a space increment a `policyEpoch: u32`
  only when ACLs or grants mutate, allowing `canFlow(labelTripleId, viewerPrincipalId, policyEpoch)`
  to memoize to a single dense bitmatrix!

### 4.4 Concurrency, conflict handling, and shared allocators

Transactions declare typed slot reads `(entityUid, slotId, basisSeq)` and emit
typed slot/collection operations:

- **Disjoint field writes never conflict:** Concurrent transactions writing
  `(topicUid, TITLE_SLOT)` and `(topicUid, STATUS_SLOT)` validate against
  independent `lastSlotWriteSeq` watermarks and commit in sequence without
  retrying.
- **Algebraic commutative operations:**
  - `KeyedMapUpsert(mapUid, itemKeyHash, tupleBytes, labelTripleId)` and
    `KeyedMapRemove`: conflict only on the identical `itemKeyHash` (`FabriChat`
    reactions and `LunchPoll` per-voter ballots never contend across voters).
  - `CounterDelta(entityUid, slotId, delta: i64, bounds?: [i64, i64])`: commutes
    whenever intermediate and final values remain within `bounds`, joining
    contributor `derivedValue` labels into an accumulator `ConfId` (§8.17.4).
  - `CollabTextOp(entityUid, slotId, baseTextSeq, opBytes)`: rebases character
    insertions/deletions via deterministic OT/Fugue sequence integration inside
    the commit thread without decoding surrounding fields.
- **Shared monotonic allocators and uniqueness constraints:**
  - **`NamespaceAllocateSeq(namespaceUid, prefix)`**: Allocates the next dense
    integer (`top/43`) at commit serialization time and binds the newly created
    `entityUid` in `namespaceUid`'s B+Tree in one atomic step. Patterns never
    read the `Namespace` counter during optimistic preparation; handlers receive
    a symbolic `AllocatedKeyRef` resolved during commit, eliminating the #1
    multi-user create bottleneck in `Topics`.
  - **`AssertUnique(indexId, keyTuple)`**: Checked against the secondary B+Tree
    at commit time under the space's single-writer MVCC serialization point
    (`~150 µs` group-commit batch throughput: `> 25,000` tx/s per active space).

### 4.5 Large blobs / CAS (CFC §17.4–17.5), client resync, and crash recovery

- **Timing-normalized label-bound CAS:** Payloads `> 4 KB` (images, large
  documents, `ArtifactBundle` binaries) live in `cas/<sha256[0..2]>/<sha256>`
  outside B+Tree pages. An append-only `cas_label_bindings` B+Tree maps
  `sha256 -> SmallVec<ConfId>` (§17.4). Every CAS read passes
  `(sha256, expectedConfId, callerClearance)` and always performs both the disk
  stat/header hash check and the label-membership scan in constant work: if the
  blob is missing **or** `expectedConfId` is not bound on that hash, the engine
  returns the identical `CasUnavailable` code so unprivileged callers cannot use
  CAS deduplication as an existence oracle over secret files (§17.5).
- **Client-side binary caching and watermark delta resync:**
  - Browser clients persist subscribed binary tuples and CAS artifacts in OPFS /
    IndexedDB keyed by `(spaceDid, spaceSeq, userSeq, watchQuerySetHash)`.
  - On reconnect, the client sends `{ spaceSeq, userSeq, queryDescriptors }`. If
    `headSeq - spaceSeq <= RETAINED_DELTA_WINDOW`, the server streams only the
    slot deltas `(entityUid, slotId, newBytes, clearedEffectiveLabelId)` where
    `lastSlotWriteSeq > spaceSeq` and `canFlow` passes for that viewer. If the
    client has been offline longer than the delta window, a 2-level page-digest
    exchange reconciles only changed `4 KB` B+Tree leaves.
  - Note the subtle CFC redaction transition: if a slot's `declared` label was
    tightened (or a viewer's grant expired) at `seq > clientSpaceSeq` so the
    viewer can *no longer* read a tuple they cached earlier, the delta stream
    emits an explicit `TombstoneEvict(entityUid, slotId)` frame instructing the
    honest client cache to purge the stale cleartext while refusing future server
    reads immediately.
- **Crash recovery:** `space.vlog` uses group-commit `fdatasync` before issuing
  `CommittedReceipt`s; `space.hot` flushes dirty CoW pages and flips its
  dual-root superblock asynchronously every `16 MB` of log growth. On restart
  after power loss, `space.hot` opens at its last valid superblock (`O(1)`) and
  replays the trailing `<= 16 MB` of typed binary ops from `space.vlog` in
  `< 20 ms`. Effectful outbox dispatches write an `IntentAttempt` record to
  `space.sec` + `space.vlog` *before* transmitting network bytes, preventing
  crash-loop duplicate execution of single-use effects (CFC §6.5).

---

## 5. Derived-value persistence and demand-driven execution

### 5.1 Exact three-tier criteria for storing vs. caching vs. recomputing

Consider a multi-stage reactive pipeline mapping base sources
$S_1, \dots, S_m$ through derived stages $D_1 \to D_2 \to \dots \to D_k$ into a
rendered UI view $V$. Writing $D_1 \dots D_k$ and $V$ into the commit log caused
the `21 GB` Estuary write storm and `26 MB`/item memory footprint. In the new
architecture, persistence is governed by a strict **Reproducibility &
Boundary Criterion**:

| Tier | What qualifies | Where it lives | Lifecycle & replay rule |
| --- | --- | --- | --- |
| **Tier 0: Durable Verifiable Store & Log** | 1. Base authored entity writes, assertions, and algebraic ops.<br>2. **External effectful sink settlements** (`fetchData`, `llmTurn`, `compilePattern` outputs + input-digest memo rows), because re-execution bills, mutates external state, or returns non-deterministic responses.<br>3. **Cross-boundary attested commitments & explicit declassification events** (CFC §8.12.7 modes 2b/2c), where a downstream space or auditor lacks read access to private upstream inputs $S_i$ and relies on the signed boundary tuple + receipt. | `space.vlog` + `space.hot` | Permanent part of the hash-chained execution log; required for deterministic historical replay. |
| **Tier 1: Ephemeral Incremental View Cache (IVM)** | Pure deterministic multi-input `GraphIR` operators shared across requests or viewers: relational joins (`withAspects`), reverse-assertion groupings (`crossrefTable`), inverted search/mention indexes, and `groupBy` / `topK` aggregates whose fan-in or state size makes per-read recomputation $> O(1)$. | In-memory DBSP / Z-set operator state + optional **disposable** `space.ivm` mmap checkpoint file | **Never enters `space.vlog`**. Keyed by `(artifactGraphHash, watermarkSeq)`. Evicted when space goes cold; rebuilt or fast-forwarded from `space.hot` deltas on wake. |
| **Tier 2: On-the-Fly Fused & Client-Local Projections** | 1. Single-consumer linear map/filter chains (fused at compile time into upstream/downstream operators so intermediate collections are never allocated).<br>2. Cheap scalar formatting (`snippet`, relative timestamps, badge labels).<br>3. All `PerSession` filtering/sorting and UI template slot projections. | Transient registers during scan, or client worker WASM linear memory | Zero server memory, zero disk I/O, zero network chattiness. |

Why this split is optimal along deep pipelines: in a five-stage pipeline
`RawMessages -> ParsedMentions -> TopicBacklinkCounts -> SortedLeaderboard -> LeaderboardUI`,
`RawMessages` is Tier 0; `ParsedMentions` fuses directly into the incremental
delta edge feeding `TopicBacklinkCounts` and `SortedLeaderboard` (two compact
Tier 1 indexed Z-sets in RAM taking `< 64 B` per topic); and `LeaderboardUI` is
Tier 2 on the viewing client. Appending one message writes **one** `RawMessages`
log frame (`~300 B`) and updates two in-memory B+Tree entries in `< 15 µs`—zero
derived commits.

### 5.2 Demand-driven triggering + autonomous background work

Execution is governed by reference-counted **Demand Leases** over `GraphIR`
nodes so unwatched pipelines perform zero work while standing background duties
execute reliably without leaking secret triggers:

1. **Pull-activated demand leases for interactive and cross-space readers:**
   - **Active viewers:** Mounting a compiled UI template acquires a demand lease
     on its bound `GraphIR` output queries, pushing viewport `LIMIT / OFFSET`
     bounds into `topK` operators so off-screen items (`Topics` rows `51..10,000`)
     never instantiate per-row subgraphs. When the last viewer closes the tab,
     lease counts drop to zero and Tier 1 operators pause at their current
     `watermarkSeq`.
   - **On-demand reads (`cf` CLI, verb calls, FUSE reads):** Acquire a one-shot
     snapshot lease at `headSeq`. Only the ancestor cone of the queried node
     advances from its `watermarkSeq` to `headSeq` (applying accumulated
     `space.hot` slot deltas), returns the projected value, and releases.
   - **Cross-space consumers:** Space B holds an expiring **Remote Demand Lease**
     on Space A's exported projection view. If Space B itself becomes idle (zero
     viewers and zero standing duties downstream), Space B suspends its upstream
     lease on Space A transitively.
2. **Autonomous work when nobody is viewing (`StandingDuty`):**
   - Background agents, household automation rules, scheduled rollups, and
     ingest-journal processors cannot rely on a browser staying open. Patterns
     declare explicit root demanders in `GraphIR`:

```ts
export interface ReadableQuery<Row> {
  readonly rowMarker?: Row;
}

export interface DutyContext {
  readonly eventTimeSec: number;
  readonly eventKey: string;
}

export interface StandingDutySpec<TriggerRow, OutOp> {
  readonly name: string;

  /** Root query or #now/cadence stream whose delta wakes this duty. */
  readonly watch: ReadableQuery<TriggerRow>;

  /** Principal whose authority and quota back background execution. */
  readonly sponsor: "spaceOwner" | "pieceCreator";

  /** Pure deterministic handler producing writes or outbox sink intents. */
  readonly run: (
    deltaRows: ReadonlyArray<TriggerRow>,
    ctx: DutyContext,
  ) => OutOp;
}
```

   - When a pattern is deployed or updated, the server registers its
     `StandingDutySpec` entries in the space's persistent **`DutyTable`**.
     Registered duties hold permanent demand leases **only** on their minimal
     `watch` ancestor cone; sibling UI views and unrelated derivations in the
     same space remain completely asleep.
3. **Preventing secret-trigger side channels in autonomous execution:**
   Suppose Alice deploys a household rule in a social space that watches a
   `User(Alice)`-confidential financial balance and sends Alice an alert when
   the balance drops below a threshold. Two potential leaks are closed by
   construction:
   - **Data and egress flow confinement:** The duty's execution `pc` is
     initialized to `join(watchPredicateLabels)`. Every tuple write or outbox
     sink request emitted by `run()` inherits `pc >= User(Alice)`. If `run()`
     attempts to mutate a `Public` space entity or trigger a `Public` webhook
     without an explicit integrity-qualified declassification policy, the CFC
     gate rejects the effect at compile time (when static) and at commit time.
   - **Partition and sequence isolation (hiding *whether* the duty fired):** Any
     `StandingDuty` whose `watch` cone depends on non-public (`> SpaceMembers`)
     confidentiality must target either the sponsoring principal's isolated
     `PerUser` partition (`userSeq`) or a private outbox queue keyed to that
     sponsor. Consequently:
     1. Firing the secret duty **never increments `spaceSeq`** and never writes
        to `space.vlog`'s shared public sequence stream (each `PerUser`
        partition maintains its own encrypted/gated `user.vlog` chain!);
     2. Background duty compute budgets are metered against the `sponsor`'s
        per-principal token bucket rather than a space-shared pool; and
     3. Private outbox dispatches release on a quantized cadence grid so
        co-members in the social space observe neither sequence gaps, quota
        starvation, nor commit-latency jitter when Alice's secret trigger fires.

---

## 6. UI rendering, precomputation, and trusted UI actions

### 6.1 Compiled fine-grained UI templates (zero VDOM cells in storage)

Today, JSX compiles into reactive `[UI]` VDOM cells that allocate `computed:`
documents, run JSON Schema validation, serialize across worker IPC, and drive
`WorkerReconciler` tree diffs (`139.8 ms` mount+unmount at 128 children).

In the redesigned runtime, JSX compiles at build time into **Static UI
Templates + Binary Slot Descriptors** inside the `ArtifactBundle`:

1. **Static HTML / `cf-*` skeleton shipped once:** All constant tag names,
   theme classes, layout structure (`<cf-screen>`, `<cf-vstack>`), and static
   attributes compile into an immutable `<template>` string table loaded once
   per `ArtifactHash`.
2. **Direct binary tuple-to-DOM slot bindings:** Dynamic expressions
   (`{row.title}`, `$value={draft}`, `<For each={topics}>`, `<Show when={open}>`)
   compile to integer `slotIndex` descriptors bound directly to the client
   worker's local binary tuple view.
3. **Typed-array `SlotPatchFrame` IPC:** When a subscribed tuple slot changes in
   the client worker, the worker checks `canDisplay(slotLabelId, surfaceCeiling)`
   (a single `u32` bitmatrix lookup) and posts a transferable binary
   `SlotPatchFrame` (`[instanceId, slotId, opKind, byteOffset, byteLen]`) to the
   main thread—no VDOM allocation, no JSON clone, and no `SharedArrayBuffer`
   (preserving Spectre cross-thread timer isolation).

### 6.2 Should UI state ever be persisted or precomputed?

- **Never persist VDOM or UI trees in durable storage.** Persisting UI trees
  couples presentation refactors to stored data, bloats commits by `10x–50x`,
  and leaks per-viewer layout work onto the write path.
- **Precompute disposable stateless Hydration Shells for cold load:** Cold-loading
  a 5,000-message `FabriChatRoom` today takes seconds because the client waits
  for pieces, modules, and watch graphs to bootstrap iteratively. Instead, the
  serving edge maintains an **ephemeral LRU Hydration Cache** keyed by
  `(artifactHash, rootEntityUid, headSpaceSeq, viewerClearanceProfileId)`. Each
  cache entry holds:
  1. The `ArtifactHash` reference (cached immutable in the browser HTTP/CAS
     cache); and
  2. The pre-projected binary tuple slice for the initial viewport (`LIMIT 50`
     rows + root fields) already filtered for `viewerClearanceProfileId`.
  On cold navigation, the browser receives the hydration frame in the very first
  WebSocket/HTTP response and paints the real interactive DOM in `< 30–50 ms`
  while the client worker initializes its WASM IVM replica seamlessly behind the
  first frame.

### 6.3 Trust model for trusted UI actions (CFC §3.8, §6.3, Safety Invariant 13)

A foundational CFC trust path allows a human user's explicit UI gesture to
authorize a sensitive action—declassifying private notes into an outbound email,
approving a payment verb, or granting space access—**provided** the gesture came
from a reviewed UI surface whose rendered labels, disclosures, and bound
arguments were neither spoofed nor silently swapped by untrusted code or prompt
injection.

#### How far the server can verify without trusting the client

Because both `GraphIR` and JSX templates are AOT-compiled into the signed
`ArtifactBundle`, every trusted control (`<UiAction>`, `<UiDisclosure>`,
`<UiPromptSlot>`, `<cf-cfc-authorship>`) emits a static, content-hashed
**`UiSurfaceManifest`** entry known to the server:

```ts
export interface UiSurfaceManifest {
  readonly artifactHash: string;
  readonly surfaceId: number;

  /** GraphIR boolean query proving this control is mounted and enabled. */
  readonly reachabilityQueryId: number;

  /** Exact GraphIR slot projections for bound capability/value arguments. */
  readonly boundArgumentProjections: ReadonlyArray<{
    readonly paramName: string;
    readonly querySlotPath: string;
  }>;

  /** Integrity required on every text/attribute slot inside authorship chrome. */
  readonly requiredTextIntegrityAtomIds: ReadonlyArray<number>;

  /** Exact GraphIR projections feeding required <UiDisclosure> summaries. */
  readonly disclosureProjectionIds: ReadonlyArray<number>;

  /** Scalar schemas for user-typed <UiPromptSlot> inputs (capabilities barred). */
  readonly localPromptSchemas: ReadonlyArray<{
    readonly slotName: string;
    readonly scalarType: "string" | "number" | "boolean";
  }>;
}

export interface SignedGestureAttestation {
  readonly artifactHash: string;
  readonly surfaceId: number;

  /** Space MVCC sequence watermark rendered by the client. */
  readonly renderSpaceSeq: number;

  /** User-partition MVCC sequence watermark rendered by the client. */
  readonly renderUserSeq: number;

  /** Signed ViewProjectionReceipts for any foreign-space data on the surface. */
  readonly crossSpaceReceipts: ReadonlyArray<Uint8Array>;

  /** Key identifying which row in a <For> list was clicked. */
  readonly rowKeyBytes: Uint8Array;

  /** Content hash of bound capability and scalar arguments at renderSeq. */
  readonly boundArgumentsDigest: Uint8Array;

  /** Content hash of rendered <UiDisclosure> summaries shown to the user. */
  readonly disclosureDigest: Uint8Array;

  /** Fresh scalar values typed directly by the user into <UiPromptSlot>s. */
  readonly localPromptValues: Readonly<
    Record<string, string | number | boolean>
  >;

  readonly gestureNonce: Uint8Array;
  readonly userDeviceSignature: Uint8Array;
}
```

When a client submits a commit backed by a `SignedGestureAttestation`, the
server runs a **four-step independent verification protocol**:

1. **Server-side MVCC reachability, argument binding, and text-integrity check
   at `renderSeq`:**
   Using its retained MVCC Undo Arena at `(renderSpaceSeq, renderUserSeq)`, the
   server re-evaluates `reachabilityQueryId`, `boundArgumentProjections`, and
   `disclosureProjectionIds` for `rowKeyBytes`:
   - It proves the control was genuinely reachable and enabled at `renderSeq`;
   - It proves the acting user held CFC read and display clearance for every
     input feeding the surface and its `<UiDisclosure>` at `renderSeq`;
   - It recomputes `boundArgumentsDigest` and `disclosureDigest` on the server
     and requires an exact match—making it **impossible** for a compromised
     pattern worker or prompt-injected state to substitute `attacker@evil.example`
     for the `recipientCap` that was actually bound to the rendered row; and
   - It inspects the `IntegId` of every slot rendered inside the enclosing
     `<cf-cfc-authorship>` boundary at `renderSeq` and verifies
     `satisfies(slotIntegId, requiredTextIntegrityAtomIds)` (CFC Safety
     Invariant 13).
2. **Local user inputs and drafts (`<UiPromptSlot>`):**
   Text freshly typed into a local draft box did not exist on the server at
   `renderSeq`. The server validates `localPromptValues` against
   `localPromptSchemas`, which **forbid raw capabilities** (if the user picks a
   capability target from a dropdown/autocomplete, `<UiPicker>` binds the
   selected `rowKeyBytes` from a server-verified candidate query at `renderSeq`,
   so the client cannot invent an unrendered capability!). Accepted scalar
   inputs receive `UserSurfaceInput(userDid, artifactHash, surfaceId, H(val), disclosureDigest)`.
   *Explicit client trust boundary:* If the user's own OS or browser binary is
   compromised by local malware, that malware can synthesize keystrokes and
   clicks on the user's behalf—no remote server can distinguish a compromised
   local OS from the human typing at the keyboard (unless paired with an
   external hardware authenticator via WebAuthn `txAuthSimple` or Passkey
   signing over `disclosureDigest`, which the protocol supports for high-value
   owner releases). What server verification **completely eliminates** is trust
   in pattern code, trust in worker state, unrendered argument substitution,
   text-integrity laundering, and stale authority replay.
3. **Multi-space data without cross-server locks:**
   When a trusted surface displays data from Foreign Space B alongside Home
   Space A, Space B's server issues an Ed25519-signed `ViewProjectionReceipt`
   (`spaceBDid`, `seqB`, `viewerDid`, `queryHash`, `tupleSliceBytes`,
   `labelTripleIds`, `issuedAtSec`)
   over its watched query projection. The client includes `crossSpaceReceipts`
   in the gesture; Space A verifies Space B's host signature, confirms
   `issuedAtSec` is within the policy freshness window, and feeds the attested
   tuple slice directly into the `UiSurfaceManifest` check.
4. **Visual spoofing defense and `renderSeq -> commitSeq` revocation gate:**
   - **Anti-spoofing in the browser:** Pattern templates cannot emit raw
     `<style>`, arbitrary `z-index`, `position: fixed`, or negative margins
     escaping their component box (`contain: layout paint style`). Every
     `<UiAction>` and its paired `<UiDisclosure>` render inside a **closed
     Shadow DOM Trusted Chrome frame** owned by the host shell, which requires
     `MouseEvent.isTrusted === true` and `IntersectionObserver` v2
     (`trackVisibility: true`) confirming 100% unoccluded visibility for
     $\ge 150\text{ ms}$ prior to activation. Cross-origin `cf-iframe` guests
     have **zero capability** to mint `SignedGestureAttestation`s; an iframe
     requesting a privileged action must trigger a host-rendered confirmation
     sheet outside the iframe frame.
   - **Revocation & TOCTOU check at `commitSeq`:** Between `renderSeq` and
     `commitSeq`, permissions may have changed. At `commitSeq`, the server
     checks **live (`commitSeq`)** `AuthorityEpochLedger` ACLs, **live**
     non-revoked `CfcGrant`s, **live** `Expires(t)` bounds, and **live**
     `LinearNullifierSet` membership, and aborts with `StaleDisclosureConflict`
     if any slot feeding `disclosureProjectionIds` or `boundArgumentProjections`
     mutated in `(renderSeq, commitSeq]`. Revocation takes effect immediately
     with zero TOCTOU grace hole.

---

## 7. Rollback, undo, and branching

### 7.1 Isolating the Branch-Invariant Global Security Ledger (`space.sec`)

Naive database snapshots, branches, or point-in-time rollbacks break
information-flow and capability systems in four fatal ways:
1. Rolling back a store policy could un-tighten a monotone `declared`
   confidentiality label (§8.12.8);
2. Forking or rolling back to an old `seq` could resurrect a revoked space
   member or revoked `CfcGrant`;
3. Rewinding across a single-use `IntentOnce` action could erase its consumption
   marker and permit replay of an external payment or message (§6.4); and
4. Deleting or rolling back a branch could erase audit records of real external
   network egress.

To make every rollback, undo, and branch operation structurally incapable of
violating these invariants, every space maintains **`space.sec`**, an
append-only **Branch-Invariant Global Security Ledger** that sits *outside* all
MVCC branch timelines and holds four strictly monotone state tables:

1. **`DeclaredPolicyRatchet`**: Maps `(entityUid, slotId) -> (declaredConfId, declaredIntegId, frozenShapeConfId, writeAuthId)`.
   Tightening updates ratchet immediately across all branches; widening requires
   an explicit §8.12.7 release certificate recorded in `space.sec`.
2. **`AuthorityEpochLedger`**: Current Space ACLs, active/revoked `CfcGrant`s,
   revoked `IngestChannel` tokens, and retired `ArtifactHash` bindings. Checked
   at the **current security epoch** on every read, watch push, and commit
   across *every* branch.
3. **`LinearNullifierSet`**: Append-only set of 256-bit nullifiers for every
   claimed `IntentAttempt`, consumed `IntentOnce` token, and single-use grant
   across *any* branch or timeline.
4. **`PermanentEgressJournal`**: Append-only audit log of every external request
   ever dispatched from the space (`seq`, `branchId`, `sinkKind`, `destDigest`,
   `payloadLabelId`, `timestampSec`).

### 7.2 Concrete semantics of the five timeline operations

| Mechanism | How state updates | How `space.sec` & CFC invariants hold |
| --- | --- | --- |
| **1. Transaction abort** | Discards uncommitted WASM linear-memory scratch buffer and staged `TypedBinaryOp` list before `seq` assignment. | External egress is strictly post-commit via `Outbox`. Single-use `IntentOnce` claims commit their `LinearNullifierSet` attempt marker in a dedicated pre-egress micro-commit (§6.5), so an abort never erases an in-flight attempt. |
| **2. Optimistic client rollback** | Client maintains a local `SpeculationOverlay` queue atop `confirmedServerSeq` with `sinkPolicy: "suppress"`. On server `ConflictError` or `CfcDenied`, drops the rejected overlay entry and replays subsequent local user intents against new `confirmedServerSeq`. | Suppressed local outbox rows never leave the client prior to server confirmation; no server state, nullifiers, or revocations are touched. |
| **3. Multiplayer user-facing undo / redo** | **Causal compensating forward commits**—never history truncation. Each user gesture tags its ops with `actionGroupId` and typed pre-images (`SetSlot(old -> new)`, `AssertClaim(uid)`, `CounterDelta(+d)`). "Undo" submits a *new* commit at `headSeq + 1` applying semantic inverses (`SetSlot(new -> old)` with CAS check `cur == new`, `RetractClaim(uid)`, `CounterDelta(-d)`). | 1. **Multiplayer safety:** If Bob edited `title` after Alice, Alice's undo CAS (`cur == Alice.new`) fails cleanly and offers a merge prompt instead of overwriting Bob.<br>2. **CFC soundness:** Overwriting a slot with its prior value replaces `derivedValue` taint with the prior value's provenance (§8.12.8) while checking current `DeclaredPolicyRatchet`, current `writeAuthorizedBy`, and current ACLs. Gesture groups that fired external egress are flagged `irreversibleEgress: true` in the UI. |
| **4. Speculative / rehearsal branching & merge** | `fork(parentBranch, forkSeq)` allocates an $O(1)$ CoW B+Tree root in `space.hot` sharing all immutable pages (`< 50 µs`, replacing multi-gigabyte `VACUUM INTO` copies for `cf space clone` rehearsals). Branches default to `sinkPolicy: "quarantine"` (recording outbox rows in `branch_quarantined_outbox` without network dispatch) or `"mock"`. | Branch reads and commits consult live `space.sec` (a revoked user loses branch access instantly; `IntentOnce` tokens consumed on a branch burn their global nullifier if real egress is enabled). **Merging back** submits a standard forward merge commit on the target branch that re-runs slot conflict checks against `(forkSeq, targetHeadSeq]` and re-verifies every written slot against target `DeclaredPolicyRatchet`, `writeAuthorizedBy`, and live ACLs. |
| **5. Space-level point-in-time recovery (PITR)** | Never truncates `space.vlog` or `space.sec`. An owner-quorum-signed `RecoveryCommit(targetSeq, reason)` appends at `headSeq + 1`, restoring entity and assertion values reconstructed at `targetSeq`. | Every restored slot's `declared` and `frozenShape` labels are clamped to `join(historicalLabel, DeclaredPolicyRatchet[slot])` (preventing policy downgrade); revoked ACL principals and grants in `AuthorityEpochLedger` remain revoked; burned `LinearNullifierSet` tokens remain burned; and `space.vlog` preserves an unbroken verifiable chain recording the recovery transition. |

---

## 8. Schema evolution, live upgrades, and migration

### 8.1 Evolving stored data, verbs, and CFC policies on live spaces

1. **Named structural state slots (retiring positional `{ $generated: N }`):**
   Because Tier 1 derived nodes and Tier 2 UI bindings are never written to
   `space.vlog` or `space.hot`, refactoring internal `computed` pipelines,
   reordering JSX elements, or splitting helper functions has **zero effect on
   stored addresses**. Durable pattern state uses explicit named declarations
   (`state("draftTitle", StringSchema)`) hashed to stable 64-bit `SlotId`s;
   renaming or deleting a durable state slot fails compile-time upgrade check
   unless accompanied by an explicit `renameSlot("old", "new")` or `dropSlot`
   directive in the module's upgrade manifest.
2. **Zero-version structural schema evolution:**
   Schemas carry no integer version numbers. Each written tuple stamps its
   writer `schemaLayoutId` (registered immutably in the space's append-only
   `SchemaRegistry`), while every reader compiles against a **structural demand
   projection** (`TopicDemand`):
   - *Compatible evolution (adding optional fields or fields with defaults,
     widening unions, adding new stand-off `Aspect`s):* Handled via **zero-copy
     projection tables** cached per `(writerLayoutId, readerProjectionId)`. Old
     tuples satisfy new readers in $O(1)$ by reading the default constant for
     absent slots without rewriting historical pages.
   - *Type-changing or invariant-splitting migrations:* When an owner upgrades a
     pattern (`setsrc`) with a non-subtyping field change, the upgrade bundle
     supplies a pure, fuel-bounded **`migrateTuple` WASM kernel**. For tables
     under `100,000` tuples, `setsrc` rewrites head tuples atomically in the
     upgrade commit (`< 50 ms`); for larger tables, migration runs lazily on
     page touch plus a background compaction duty while historical revisions in
     `space.vlog` remain immutable.
3. **Static verb and interface compatibility gates:**
   Before admitting a `setsrc` upgrade on a live piece, the engine checks every
   exported `StreamCap` verb and readable projection against both repository
   baselines and active in-space caller bindings:
   - Existing verb names permit **contravariant input widening** (new event
     fields must be optional or carry defaults) and **covariant result
     extension**;
   - Breaking an input requirement or changing output meaning requires minting a
     new verb name (preserving existing callers) unless the space owner signs an
     explicit rehearsal-verified `--break-callers` override.
4. **CFC policy evolution without label laundering + multi-year verifiable log
   replay:**
   - **Explicit `writeAuthorizedBy` re-authorization (CFC §8.15.6):** Upgrading
     a piece from `ArtifactHash_A` to `ArtifactHash_B` runs an authenticated
     setup commit under the piece updater's authority that explicitly updates
     `WriteAuthTable` bindings on that piece's slots (and binds any newly
     introduced fields' owner placeholders to the recorded piece-creator
     principal, never first-writer-wins).
   - **Zero taint laundering across migrations:** Every existing slot keeps its
     stored `derivedValue`, `derivedShape`, and `linkCarried` labels. When a
     `migrateTuple` WASM kernel computes `newSlot` from `oldSlots`, the CFC
     kernel sets `newSlot.derivedValue = join(oldSlots.effectiveLabels, migrateKernelPc)`
     and checks `canUpdateStoreLabel(oldSlot.declared, newSlot.declared)` against
     `DeclaredPolicyRatchet`—tightening `declared` confidentiality or raising
     `requiredIntegrity` succeeds automatically, whereas loosening `declared`
     confidentiality refuses unless paired with an owner §8.12.7 release!
   - **Self-contained historical log replay:** Because `space.vlog` pins every
     `ArtifactBundle` (`GraphIR` + `ComputeWASM`), `SchemaLayout`, and
     `PolicyManifest` (`PolicyDigest`, CFC Safety Invariant 15) in CAS by
     SHA-256, replaying commit `seq = k` years later executes the **exact**
     deterministic WASM bytecode and exact `PolicyDigest` active at `seq = k`,
     independently of every subsequent upgrade.

### 8.2 Phase 0 validation experiment: differential benchmark & CFC oracle

Rather than committing to a multi-quarter rewrite on faith, Phase 0 validates
both the performance thesis and CFC equivalence in a **timeboxed 3-week
prototype** (`runtime/prism-proto`, zero UI or legacy-compat dependencies)
tested directly against `main`:

1. **Scope of the Phase 0 prototype:**
   - Implement `LabelInterner` (`u32` CNF confidentiality, three-class integrity,
     three-component §8.12.8 `LabelTriple`, `canFlow`, `canUpdateStoreLabel`);
   - Implement `HotTupleStore` + `space.vlog` + `space.sec` (binary fixed-layout
     entities, `AssertionTuple` forward/reverse B+Trees, slot-granular MVCC,
     `NamespaceAllocateSeq`);
   - Implement core Differential IVM operators (`filter`, `project`, `equiJoin`,
     `withAspects`, `count/sum` aggregates, `topK`) + Wasmtime/V8-WASM pure
     kernel runner; and
   - Lower **two flagship real workloads**:
     - **Workload A (`Topics` Scale Ladder):** `createNamed`, body mention
       extraction, reverse backlink index (`rowMode: "cleared"` with mixed
       `Public` and `User(Alice)` private links), stand-off `ReviewAspect`
       annotations, and cold-load top-50 board projection at `100`, `1,000`, and
       `10,000` topics.
     - **Workload B (`LunchPoll` / `FabriChat` Multiplayer Burst):** `5` to `50`
       concurrent viewing sessions with distinct clearances under a `100`-vote /
       `200`-message burst mixing `PerSpace` keyed writes and `PerUser` state.
2. **Differential correctness & CFC conformance oracle:**
   Drive identical randomized operation and revocation traces through both
   `main` (`memory/v2` + `runner` under `enforce-strict`) and `prism-proto`,
   asserting **bit-exact agreement** on:
   - All cleared query projections across every principal;
   - Every CFC commit/read allow vs. deny decision and effective label envelope;
     and
   - All critical kernel test vectors from the committed CFC specification
     snapshot (`spec-snapshot.json`).
3. **Quantitative Phase 0 Go / No-Go performance targets (Apple M-series, single
   space thread):**

| Benchmark gate | Current `main` | Phase 0 target | Expected improvement |
| --- | --- | --- | --- |
| `Topics` single `createNamed` @ `128` topics | `~300–890 ms` | **`< 0.4 ms`** | `> 750x` faster |
| `Topics` seed **`10,000` topics** (time & peak RSS) | Infeasible (`274 s` & `2.6 GB` @ `100`!) | **`< 4.0 s` total, `< 160 MB` RSS** | `~1,000x` scale unlock |
| `2,000`-row 2-hop linked projection (`eager-link-read`) | `106.6 ms` (`6,001` schema walks) | **`< 0.3 ms`** (`0` schema walks) | `> 350x` faster |
| `25`-vote burst fan-out across `5` viewers | `~60,000` selector/schema evals | **`< 1.5 ms`** (`1` delta + `5` `u32` checks) | `> 200x` less server CPU |
| Cold artifact load + verification (`451 KB` pattern) | `55.4 ms` JS AST verify + `19.3 ms` SES | **`< 0.5 ms`** hash + WASM validate | `> 100x` faster |

### 8.3 Coexistence and migration path for existing patterns and spaces

Once Phase 0 passes its differential oracle and performance gates, migration
proceeds in four non-disruptive stages:

- **Stage 1 — AOT compiler frontend over the existing authoring surface:**
  Compile existing `patterns/` TypeScript/TSX modules directly to `GraphIR` +
  `ComputeWASM`. Patterns already moving to cast-free TypeScript
  (`cast-free-patterns`) compile cleanly; any pattern still using dynamic JS idioms receives precise
  diagnostics so an automated migration agent can rewrite them to typed
  `KeyedMap` / `Aspect` / reactive-sink forms. Unmigrated legacy patterns run in
  a quarantined **SES Compatibility Operator** at piece boundaries so spaces can
  mix `v2` and `v3` pieces during transition.
- **Stage 2 — Compiled UI templates & client-local `PerSession` store:**
  Lower JSX to static `<template>` + `SlotPatchFrame` bindings and move
  `PerSession` out of server commits, immediately eliminating `[UI]` and
  per-session write amplification for all compiled patterns.
- **Stage 3 — Offline space converter (`cf space migrate-v3`) & clone
  rehearsal:**
  Read a `memory/v2` SQLite snapshot (`head` documents, `cfc` envelopes, ACLs,
  active grants, `op_*` collaborative text state):
  1. Discard persisted `computed:` and `[UI]` documents (dropping `> 80%` of
     dead rows immediately);
  2. Intern all stored `cfc` envelopes into `LabelInterner` and populate
     `DeclaredPolicyRatchet` + `AuthorityEpochLedger` in `space.sec`;
  3. Pack base `of:` entities into fixed-layout binary tuples in `space.hot`;
     and
  4. Write a signed genesis anchor in `space.vlog` recording the final
     `memory/v2` commit sequence and SHA-256 database fingerprint.
  Rehearse every production space migration on a `cf space clone` copy first,
  running dual-read equivalence checks across all mounted patterns before
  cutover.
- **Stage 4 — Retire `traverse.ts`, SES pattern compartments, and `memory/v2`
  serving loop:**
  Once all live spaces cut over to `space.hot` + `space.vlog`, delete runtime
  JSON Schema interpretation on hot paths and archive the `v2` engine.
