# Compiled IFC-Relational Runtime Proposal

This document proposes a clean-sheet, performance-first runtime and compiler
architecture for Common Fabric. It keeps the system's core goals intact —
Contextual Flow Control (CFC), multiplayer by default, composable agent-authored
patterns, and verifiable execution — while reversing the 2024 architectural bet
that made all four run as dynamic, interpreted layers over unstructured
JavaScript and JSON.

**Status.** Architectural proposal. No deployment is scheduled until the Phase 0
vertical benchmark validates the projected latency, memory, and CFC conformance
properties on representative Topics and Lunch Poll workloads.

## Why the current runtime is slow

Two years ago, the pragmatic bet was that language models could only reliably
generate ordinary TypeScript and JSX. Accepting arbitrary JavaScript forced five
interlocking design choices across the runtime:

1. **Dynamic schema traversal on every read, write, and watch.** TypeScript
   types lower through 25 AST stages into large JSON Schemas that are
   interpreted dynamically on every `cell.get()`, write diff, server watch
   refresh (`GraphQueryWalk`), and UI render.
2. **Forensics-based CFC over an unstructured shared heap.** Because arbitrary
   JavaScript can alias mutable state across closures and dynamic paths, the
   runtime runs SES `lockdown()`, re-parses emitted CommonJS bytes on load,
   tracks every read through `Proxy` wrappers and rebased `CfcLabelView`s, and
   reconstructs flow soundness at commit time by walking the transaction journal
   and canonical activity digest (`runtime/runner/src/cfc/prepare.ts`,
   ~14.9k LOC).
3. **Document-per-cell JSON storage and sub-piece-per-item collections.**
   Iterating a list with `.map()` instantiates a full sub-piece per element
   (result doc, argument doc, internal manifest, reciprocal links, scheduler
   nodes). Appending to a board re-walks every element against its element
   schema.
4. **VDOM persisted as transactional cells.** UI trees serialize through
   storage, spawn a `cell.sink()` scheduler effect per dynamic node, prop, and
   child, and cross worker↔main-thread IPC in dozens of fine-grained calls.
5. **JSON text codec, `deepFreeze`, and canonical SHA-256 churn.** Values cross
   between mutable JS, frozen snapshots, JSON text codecs, SQLite patch logs
   replayed from periodic snapshots, whole-document wire pushes, and canonical
   SHA-256 hashing across every boundary.

### Measured baselines

Live microbenchmarks on an Apple M5 Max (`Deno 2.9.8`, revision `31b1d04166`)
and archived end-to-end profiles illustrate the compounding cost across those
five choices:

| Workload | Source | Measured Cost | Primary Mechanism |
| --- | --- | --- | --- |
| Handler dispatch (`plainWalk`, 1,184 rows) | `runtime/runner/test/handler-dispatch-cost.bench.ts` | **294.3 ms** (p75 268 ms) | User JS takes **0.207 ms**; the remaining 294 ms re-walks the same 1,184 rows 4–5× against JSON Schema (~1,400× overhead). |
| Handler dispatch (`scalarKey`, 1 scalar) | Same | **14.4–18.4 ms** | Fixed per-event dispatch floor burns nearly a 60 fps frame for one read. |
| 100× `cell.set()` + commit | `runtime/runner/test/scheduler.bench.ts` | **27.8 ms** (278 µs/write) | `100 raw tx.write + commit` takes **15.8 ms** (158 µs/write). |
| Eager linked read (2,000 rows, 2 hops/row) | `runtime/runner/test/eager-link-read.bench.ts` | **67.4 ms** (max 127.7 ms) | ~34 µs/row across link resolution, label checks, and schema traversal. |
| 100× `cell.get()` (complex schema / array key) | `runtime/runner/test/cell-read-path.bench.ts` | **11.0–33.3 ms** | 110–333 µs per read. |
| CFC `prepare` (800 reads, 200 writes, 1k entities) | `runtime/runner/test/cfc-prepare-ladder.bench.ts` | **18.0 ms** (4.3 ms flow, 10.2 ms digest) | Un-interned JSON atom comparisons, `hashStringOf` inside sorts, full activity digest. |
| Memory-v2 `trackGraph` cold (1,000 linked docs) | `runtime/memory/test/v2-query-coverage.bench.ts` | **25.6 ms** | 3,001 schema traversals + 1,000 snapshot/patch reconstructions. |
| Worker VDOM mount+unmount @128 children | `runtime/html/bench/worker-reconciler-mount.bench.ts` | **82.8 ms** (max 200 ms) | ~650 µs/child; single-child live update @32 children is **5.9 ms**. |
| ESM body verification (450 KB pattern) | `runtime/runner/test/esm-verifier.bench.ts` | **71.0–83.7 ms** | Re-parsing emitted CommonJS on cold module load. |
| SES Compartment eval / fresh callback | `runtime/runner/test/ses-boundary.bench.ts` | **15.6 ms** / **37.0 ms** | Shared creator cache callback is still **336.5 µs**. |
| Note create+remove @0 → @128 notes | `runtime/runner/test/default-app-note-create.bench.ts` | **25.9 ms → 79.7 ms** | Headless, no browser, no network; linear in collection size. |
| Seed 30 / 60 / 100 Topics | [BENCHMARKS.md](../development/BENCHMARKS.md) (M3 Max) | **33 s / 143 s / 274 s**; **0.95 / 1.6 / 2.6 GB** | **~26 MB/topic** peak RSS; 1,000 topics OOMs CI runners. |
| 217-topic CLI `cell get index` | [CLI topics board cost](../history/development/performance/2026-09-cf-cli-topics-board-cost.md) | **3.5–5.1 s** warm, **24.7 MB** inbound | 20,039 docs transferred to print **58 KB** (57 KB/topic doc, 66% metadata). |
| Weaver 93-space `cell:getCfcLabel` | [Weaver root label reads](../history/development/performance/2026-10-18-weaver-family-root-label-reads.md) | **6.3 s p50 / 301 s max** | Actual handler time is **3 ms**; 99.8% queues behind 5–76 s synchronous stalls. |
| Cold board reactivation after 30 s idle park | [Server-execution benchmarks](../history/development/performance/2026-09-25-server-execution-topics-lunch-benchmarks.md) | **21.9–22.8 s** | Dropping space discards runtime state; cold re-hydration re-walks everything. |

Across [Topics](../history/development/performance/2026-08-topics-create-off-screen.md),
[FabriChat](../history/development/performance/2026-10-fabrichat-room-load.md),
[Lunch Poll](../history/development/performance/2026-10-21-served-vote-work-census.md),
and [default-app](../history/development/performance/default-app-note-create.md),
**pattern code accounts for 0.07%–2.8% of CPU**. The remaining 97%–99.9% is
structural runtime tax across ~121k LOC in 14 core hot-path files.

## Non-negotiable goals

Any redesign preserves every core guarantee of Common Fabric:

1. **Full Contextual Flow Control (Layers 1–3).** As specified in
   `commonfabric/specs` under `cfc/`: Conjunctive Normal Form (CNF)
   confidentiality (`Clause[]` of `Atom | { anyOf: Atom[] }`), concrete
   integrity with propagation classes (`value-bound`, `hereditary`,
   `provenance`) and per-principal trust closure (`Concept(uri)`), PC taint
   including trigger reads, generic exchange rules (value-intrinsic,
   boundary-scoped, grant-guarded) evaluated to a fail-closed fueled fixpoint,
   the three-component store monotonicity model (`declared`, `derived` with
   freeze-at-creation `shape`, and `link-carried`), write authority, trusted
   rendered-text integrity, label-metadata confidentiality, existence/shape
   confidentiality, post-commit send outbox with create-only egress records,
   and prompt-injection containment on LLM and tool exits.
2. **Multiplayer by default.** Real-time social spaces, row-level clearance and
   dynamic ACLs, ephemeral per-session UI state, optimistic local
   responsiveness, and zero multi-client conflict storms.
3. **Verifiable execution and append-only log.** Deterministic replay,
   cryptographically committed receipts (`codeCID`, input/output commitments,
   label commitments, policy hash), authorization at commit time, and a small
   trusted computing base (TCB) suitable for confidential hardware attestation
   ([Verifiable execution](../specs/verifiable-execution/README.md)).
4. **Open-ended composability.** Independently agent-authored patterns compose
   across spaces and trust boundaries without trusting authors, and upgrade
   against contract baselines.

## Architecture overview

Now that agents write all patterns — and perform better in strict,
compiler-checked languages with fast, local diagnostics — we invert the
compiler/runtime boundary: a **tailor-made Rust compiler** lowers a strict,
familiar surface language into a **Typed IFC-SSA IR** checked by a linear-time
verifier and executed by a **~25k–30k LOC Rust + WebAssembly runtime**.

```mermaid
flowchart LR
    subgraph Authoring["1. Agent Authoring and Compilation (<10ms)"]
        Src["Fabric-TS Pattern (Aspects + Views + Actions + UI)"]
        Comp["Rust Compiler: Type + Static IFC Checker"]
        IR["Compact Typed IFC-SSA IR + Manifest"]
        Src --> Comp --> IR
    end

    subgraph TCB["2. Minimal Rust Enclave / Node TCB (~25k-30k LOC)"]
        Ver["Linear-Time IR and IFC Verifier (<1ms)"]
        Wasm["Deterministic Wasm / Cranelift Sandbox (~5us)"]
        IFC["Interned Layer-1/2 CFC Engine (u32 Atom/Clause/LabelId)"]
        IVM["Incremental Dataflow Engine (DBSP Z-Sets + Label Buckets)"]
        Store["ECS / Columnar Binary Store (Materialized)"]
        Log["BLAKE3 Append-Only MMR Log + Receipts"]
        Out["Post-Commit Outbox (LLM / Fetch / Cross-Space)"]

        IR --> Ver --> Wasm
        Wasm <--> IFC
        Wasm --> IVM
        IVM <--> Store
        Store --> Log
        Log --> Out
    end

    subgraph Client["3. Browser / Native Client (120 fps)"]
        Proto["Binary Delta Stream (WebTransport / WS)"]
        LocalWasm["Same Wasm Action (Optimistic Intent Ring)"]
        Gate["TCB Display-Fit Gate (O(1) LabelId Cache) + Trusted Surfaces"]
        DOM["Compiled Fine-Grained DOM Slots"]

        IVM --> Proto --> Gate --> DOM
        DOM --> LocalWasm --> Proto
    end
```

---

## Pillar 1: Purpose-built typed-IFC language, linear-time verifier, and Wasm execution

### The language boundary: what "arbitrary JS" excludes vs. what `Fabric-TS` includes

The CFC specification (`cfc/08-09-runtime-label-propagation.md` §8.9.1.2)
already identifies the structural escape from dynamic journal forensics: code
executing inside a **runtime-owned non-interfering IR with explicit inputs and
no shared mutable heap** achieves exact per-element provenance by construction.

To preserve LLM pretraining fluency, the surface language (`Fabric-TS`) uses
familiar TypeScript, SQL, and JSX syntax while dropping the specific dynamic
JavaScript semantics that force SES, V8, Proxies, and runtime JSON Schema
traversal:

**Excluded dynamic JavaScript semantics:**
- **Shared mutable aliasing and opaque closures:** multiple mutable references
  to nested containers, or closures capturing mutable state across calls.
- **Dynamic reflection and untyped escape hatches:** `any`, `as unknown as`,
  dynamic property lookup on records (`obj[k]`), prototype chains, `Proxy`,
  `Reflect`, `eval`/`Function`, getters/setters, monkey-patching.
- **Ambient host authority and covert channels:** `Date.now()`, `Math.random()`,
  timers, `Promise`/microtask racing, `SharedArrayBuffer`, ambient `fetch`/DOM.
- **Imperative cross-collection scans:** opaque `for` loops reading arbitrary
  external cells that defeat incremental maintenance.
- **Arbitrary npm dependency trees inside the pattern TCB:** bespoke
  visualizations, editors, and games stay in `cf-iframe` behind a cleared,
  typed data channel.

**Included in `Fabric-TS` (four explicit syntactic worlds):**

| World | Constructs | Compilation and Runtime Property |
| --- | --- | --- |
| **Types** | Primitives (`bool`, `i64`, `f64`, `string`, `bytes`, `Timestamp`, `Decimal`), fixed-layout structs, discriminated unions (`Result`/`Option`/tagged ADTs), value-typed `List<T>` and sorted `Map<K, V>`, 24-byte `Ref<Aspect>`, `Opaque<T>` (syntactic `passThrough`), `CrdtText` (built-in collaborative rope), and CFC qualifiers (`Confidential`, `RequiredIntegrity`). | Fixed binary field offsets; zero runtime JSON Schema walking or `$ref`/`anyOf` resolution. |
| **Pure logic (`fn`, row expressions)** | Arithmetic, booleans, strings, exhaustive `match`/`switch`, `if`/`else`, value-semantic local `let` bindings (no shared mutable aliasing), pure helper calls, bounded/fuel-metered loops, and `map`/`filter`/`fold` over local value lists. | Static IFC tracks dataflow and PC taint exactly through branches and calls; compiles to native Wasm/Cranelift. |
| **Safe host builtins** | Linear-time regex (RE2 / Rust `regex`, guaranteed `O(n)`), Markdown/JSON/CSV parsers returning typed ADTs, calendar/date math against explicit `tx.clock`, crypto/hashing, CRDT text ops. | Native speed, deterministic, no catastrophic backtracking. |
| **Relational views (`view`)** | `from`, `join`, `leftJoin`, `with` (aspect composition), `where`, `groupBy`, `aggregate` (`count`, `sum`, `min`, `max`, `collect`), `orderBy`, `limit`, `union`, `distinct`, `withClearance`. | Compiles directly to `O(\|\Delta\|)` DBSP incremental operators carrying per-row `LabelId`s. |
| **State transitions (`action`)** | Explicit typed inputs, explicit `reads`/`writes` Aspect sets, deterministic mutations (`insert`/`update`/`delete`/`link`/`annotate`), optional `emit` to post-commit outbox sinks (`llm`, `fetch`, cross-space streams). | Atomic binary delta; static capability and write-authority verification; zero ambient I/O. |
| **UI (`ui`)** | Static HTML/component skeletons, reactive slots (`{expr}`, `@if`, `@for ... key`), action bindings, `<TrustedSurface>` wrappers. | Compiles to fine-grained DOM bindings + `O(1)` TCB display-fit checks. |

### Hybrid static + dynamic IFC and proof-carrying IR

- **Proved statically at compile time (zero runtime cost):** least-privilege
  field capabilities (`readonly`/`writeonly`), write authority
  (`writeAuthorizedBy` interned `(module_id, symbol_id)`), static label flow
  and branch PC taint (`pc ⊔ ℓ_val ⊑ ℓ_out`), syntactic `Opaque<T>`
  `passThrough` preservation (preserving all integrity classes including
  `provenance` without runtime hashing), and static sink integrity floors
  (rejecting LLM-tainted routing strings at compile time).
- **Emitted as surgical dynamic checks (only where inherently runtime):**
  row-derived labels, cross-space `Ref` dereferences, `Space(X)` ACL
  membership, revocable `policyState` grants, `Expires(t)`, and per-principal
  `Concept(uri)` trust closures. SSA values carry a compile-time `DynLabel` bit
  so statically-checked values pay zero runtime label overhead.
- **Linear-time IR verifier + Wasm execution:** The Rust compiler emits compact
  binary Typed IFC-SSA IR in <10 ms. The runtime's ~1,500-LOC Rust verifier
  checks types, memory bounds, fuel bounds, capabilities, and IFC constraints
  in a single linear pass (<1 ms vs. 71–84 ms for JS `esm-verifier`), then
  lowers to Cranelift/Wasmtime (~5 µs CoW instantiation vs. 37 ms SES
  `Compartment`). Wasm's linear memory, deterministic floats, zero ambient
  imports, and instruction-level fuel metering replace SES `lockdown()` and
  close timer/shared-memory covert channels structurally.

---

## Pillar 2: ECS / columnar binary store and interned integer CFC labels

### ECS aspects replacing document-per-cell JSON

Instead of storing every item and every `.map()` result as an independent
multi-document sub-piece with 57 KB of JSON metadata (~26 MB/topic in RAM),
state is modeled as an **Entity-Component-System (ECS) relational store**:

- **Entities** are lightweight 128-bit IDs (`(space_idx: u32, entity_id: u128)`).
- **Aspects (tables)** are typed, fixed-layout binary tables keyed by
  `EntityId` (or composite keys) stored **materialized** in memory-mapped
  B-tree / columnar pages (e.g., `redb` / LMDB / page store). Reading 2,000
  rows is a contiguous memory scan rather than replaying JSON patches from a
  revision log.
- **Typed references (`Ref`)** are 24-byte values
  `(space_idx: u32, aspect_idx: u32, entity_id: u128, link_label: LabelId)`,
  preserving CFC's "carry the reference, not the bytes" invariant natively.

### Storage engine changes (vs. `memory/v2`)

Replacing `memory/v2`'s SQLite JSON-patch engine changes six core storage
properties:

1. **Materialized head separated from the append-only log (no patch-replay
   reads).** Today, `head` stores only a pointer
   `(branch, id, scope_key, seq, op_index)` — reading an entity loads the latest
   `snapshot` row (taken every 10 revisions) and replays up to 9 JSON Patch rows
   from `revision` through `JsonCodecEngine`, while every commit writes four
   SQLite tables (`commit`, `revision`, `head`, periodic `snapshot`). In the
   redesigned store, each space holds two decoupled structures:
   - a **materialized CoW B-tree / columnar state store** where head is always
     packed binary (zero-copy point reads in ~50–200 ns, zero patch replay, zero
     JSON decoding); and
   - an **append-only BLAKE3 MMR binary log** of immutable, zstd-compressible
     segment files holding committed intents and deltas. Cold segments archive
     to object storage or truncate cleanly while keeping MMR roots intact,
     eliminating `compact-space` write-storm recovery.
2. **Dual addressing and native secondary indexes (CFC Spec §17).** Structured
   mutable rows live in Aspect tables with native secondary indexes (such as
   `Cites.by_dst` and `Topics.by_last_activity`) so queries and DBSP operators
   probe indexes directly instead of running `GraphQueryWalk` over JSON Schemas.
   Large or immutable payloads (files, compiled IR/Wasm modules, policy
   manifests, snapshots) live in a **BLAKE3 content-addressed blob store (CAS)**
   with append-only `labelBindings[hash]` and miss-indistinguishable access
   checks, while Aspect rows hold only the 32-byte hash and `LabelId`.
3. **Inline 12-byte interned CFC labels.** Each space maintains three small
   append-only interning dictionary tables (`cfc_atoms`, `cfc_clauses`,
   `cfc_labels`), and every Aspect row (plus optional per-column overrides where
   columns carry distinct labels) stores 12 bytes inline:
   `declared_label: u32` (monotone ratchet at admission), `derived_label: u32`
   (replaced on value overwrite), and `shape_label: u32` (frozen at row
   creation; re-minted only on delete and recreate). Unlabeled rows store
   `(0, 0, 0)`.
4. **Disjoint-key intent commits and O(1) CoW MVCC snapshots.** Replacing
   client-submitted OCC read-sets and `TouchedPathIndex` revision scans with
   authoritative intent execution over disjoint keys (`(board_id, topic_id)`,
   `(target, annot_id)`) eliminates multi-client conflict storms; explicit
   compare-and-swap (`expected_row_version`) applies only where an intent
   requests it. A Copy-on-Write B-tree yields O(1), lock-free MVCC read
   snapshots at recent `seq` values — directly powering ~10 µs on-demand
   `<TrustedSurface>` reachability verification at historical `seq` and instant
   CoW space cloning for rehearsal (`cf space clone`) instead of copying
   multi-gigabyte SQLite files.
5. **Clean scope separation (`space` / `user` / `session`).** Today, `scope_key`
   sits on every SQLite row so per-session UI writes durable head rows on every
   page load. In the redesigned store, `space` scope lives in the space's Aspect
   tables and MMR log; `user` scope lives in a partitioned per-user keyspace
   prefix (or as an Aspect in the user's Home Space referencing the social space
   entity via a 24-byte `Ref`); and `session` scope never hits durable storage
   at all.
6. **Delta-driven client cache (`PERF-1`).** Because storage feeds Tier-1 DBSP
   directly with binary row deltas instead of per-session `GraphQueryWalk`
   refreshes, clients cache materialized view tables locally (IndexedDB / OPFS /
   SQLite-Wasm) tagged with `(view_id, last_seq, policy_epoch)`. On reconnect,
   the client sends `(view_id, last_seq)` and receives only the binary deltas
   since `last_seq` (or a fresh snapshot if behind the retention window).

#### Embedded storage backend tradeoff

| Backend Choice | Advantages | Tradeoffs |
| --- | --- | --- |
| **CoW B-tree (`redb` / LMDB) + binary MMR log segments + CAS blobs** *(recommended)* | Zero-copy `mmap` reads (~50–200 ns), O(1) MVCC snapshots for `<TrustedSurface>` verification and instant CoW clones, tiny pure-Rust TCB, zero SQL parse/bind overhead. | Requires a dedicated inspection CLI (analogous to `cf inspect`) rather than opening a `.sqlite` file in `sqlite3`. |
| **SQLite (materialized binary-blob tables, no JSON patches) + MMR log** | Single-file operational familiarity and existing SQL inspection tooling; still ~100× faster than today once JSON codecs, patch replay, and schema walks are removed. | ~5–10 µs per read (SQL boundary + copy), no zero-copy `mmap`, larger C TCB inside enclaves, no O(1) CoW branching. |

### Validating ECS aspects on backlinks, membership sets, and annotations

Two core collaboration patterns that arrays and single-document pieces model
poorly become native primitives under ECS Aspects + DBSP:

#### 1. Backlinks and membership-statement sets (vs. arrays)

Storing a board's items in a parent array (`board.topics: Topic[]`) creates one
contended parent document, requires write authority on the parent, forces `O(N)`
array re-walks on append, and makes backlinks require full-board scans.

Instead, **membership and citations are independent statement aspects**:

```text
aspect InBoard {
  key board: EntityHandle;
  key topic: EntityHandle;
  added_by: Principal;
  added_at: Timestamp;
  index by_topic(topic);
}

aspect Cites {
  key src: EntityHandle;
  key dst: EntityHandle;
  excerpt?: string;
  index by_dst(dst);
}
```

- **Zero write contention and `O(1)` incremental updates:** Alice adding Topic A
  and Bob adding Topic B write disjoint keys `(board, A)` and `(board, B)`.
  Inserting `Cites(A, B)` emits one delta into `by_dst`, updating only `B`'s
  backlinks in ~5 µs.
- **Independent authorship and per-edge CFC labels:** Each statement carries
  its own 12-byte `(declared, derived, shape)` `LabelId` triple and its own
  write authority. Alice can add a private bookmark or cite a public topic from
  a private note without needing write authority on the target topic.
- **Existence-confidential backlinks (Invariant 14):** If Alice's private note
  `A` (`Confidential(Alice)`) cites public topic `B`, `Cites(A, B)` carries
  `shape_label = Alice`. Tier-2 clearance shows the backlink to Alice and
  withholds both the row and its count contribution from Bob.
- **Cross-space membership:** `topic` or `dst` can be a 24-byte cross-space
  `Ref`, letting personal statements in a Home Space reference entities in a
  social space cleanly.

#### 2. Annotations (writing separately, reading combined)

A connector writes a high-integrity `Email` aspect (`ConnectorObserved`), an AI
triage agent writes `TriageAnnotation` (`Caveat(prompt-influence)`), and a
household member writes `NoteAnnotation` (`Space(Household)`).

- **Writing separately:** Each annotation lives in its own Aspect collection
  keyed by `(target: EntityHandle)` (1:1) or
  `(target: EntityHandle, annot_id: AnnotationId)` (1:N), optionally in a
  different space. The AI agent never needs write authority on `Email`, and
  `Email`'s integrity is never contaminated at storage time by
  `prompt-influence`.
- **Reading combined ergonomically (over explicit scoped capabilities):**
  `Fabric-TS` provides first-class aspect composition (`with`) over explicitly
  passed collection capabilities (`TableCap`, `AspectCap`, `EdgeCap`), compiling
  to incremental DBSP `LeftJoin`s without ambient global table access:

```text
view InboxItem(
  emails: TableCap<Email>,
  triage_cap: AspectCap<TriageAnnotation>,
  notes_cap: AspectCap<NoteAnnotation>,
  cites_cap: EdgeCap<Cites>,
) = from e in emails
  with triage?: triage_cap[e.handle]
  with notes: notes_cap[e.handle]
  with backlinks: cites_cap.by_dst[e.handle]
  select {
    handle: e.handle,
    subject: e.subject,          // retains Email's LabelId (ConnectorObserved)
    priority: triage?.priority,  // retains Triage's LabelId (prompt-influence)
    notes,                       // each note retains its own LabelId & clearance
    backlinkCount: backlinks.count,
  };
```

- **Field-level CFC separation:** Combining aspects in a view preserves separate
  per-field `LabelId`s, so displaying an AI priority badge next to an email
  never taints the email's sender or routing fields.
- **Open-ended discovery ("show all annotations on entity E"):** Aspects can
  declare conformance to a shared **Trait Aspect** (e.g.,
  `aspect SnoozeAnnotation implements EntityBadge { label: string, color: string }`).
  A space or shell hands a pattern an explicit scoped
  `badges: TraitViewCap<EntityBadge>` capability backed by a compact
  `(entity_handle -> SmallVec<AspectId>)` index, letting a view query
  `from b in badges[e.handle]` to incrementally union any pattern's annotations
  implementing that trait under Tier-2 viewer clearance — without ambient
  global scans.

### Interned (hash-consed) Layer-1 and Layer-2 CFC engine

Every immutable CFC atom, CNF clause, and label is hash-consed to a dense `u32`
ID (with `LabelId(0)` denoting public/unlabeled):

```rust
struct AtomEntry {
  hash: [u8; 32],           // BLAKE3 canonical hash, computed once at intern
  kind: AtomKind,           // User, Space, Origin, Policy, Caveat, Expires...
  prop_class: PropClass,    // 2 bits: ValueBound | Hereditary | Provenance
  flags: u16,               // IS_EXPIRES, IS_CAVEAT, IS_READ_FAILED, IS_SYSTEM_MINTED
  expires_ts: i64,          // Pre-parsed timestamp (0 if not Expires)
  payload: InternedPayload, // Compact typed fields (no JSON AST)
}

struct ClauseEntry {
  atoms: SmallVec<[AtomId; 2]>, // Sorted by AtomEntry.hash, deduplicated once
  hash: [u8; 32],
  flags: u16,
}

struct LabelEntry {
  conf: SmallVec<[ClauseId; 4]>, // CNF clauses, sorted + absorbed once
  integ: SmallVec<[AtomId; 4]>,  // Concrete integrity atoms, sorted once
  hereditary_mask: u64,          // Fast bitmask of hereditary integrity
  hash: [u8; 32],
}
```

| CFC Operation | Current Runtime (JSON + `deepEqual` + SHA-256) | Interned `u32` Engine |
| --- | --- | --- |
| Unlabeled fast-path check (§18.6.1) | Scan spaces, `fabricAwareEqual`, allocate Sets/Maps | `label_id == 0` (~0.3 ns, 0 allocs) |
| Per-row 3-component label storage | ~38 KB JSON metadata / label maps | **12 bytes** `(declared, derived, shape)` |
| Confidentiality join (`L1 ⊔ L2`) | Clone arrays, `deepEqual`, `hashStringOf` in `.sort()` | Memoized `(L1, L2) -> L3` (~5 ns on >99.9% hit) |
| Integrity meet (`I1 ⊓ I2`) | Clone scopes, `cfcCommitmentNormalForm`, hash | Filter `Hereditary` bits, sorted `u32` intersect (~15 ns) |
| Subsumption / ceiling / monotonicity | Nested loops + `deepEqual` + `JSON.stringify` path sets | Cached `(L1, L2) -> bool` (~5 ns) |
| Exchange-rule fixpoint | Un-indexed loops over JSON rules × clauses | Pre-compiled `AtomKind`-indexed matcher cached by `(label_id, principal_epoch, policy_epoch, grant_epoch)` |

Per-topic resident memory drops from **~26 MB** to **~1–4 KB** (~6,000×–10,000×
reduction), placing a 10,000-topic board inside ~30–50 MB of RAM.

---

## Pillar 3: Compiled incremental view maintenance (DBSP) with label-bucketed clearance

Every `view` compiles into a **DBSP / Z-set incremental dataflow graph** whose
tuples carry CFC labels as first-class fields:

`Tuple = (weight: i32, key: KeyBytes, value: RowBytes, val_label: LabelId, shape_label: LabelId)`

- Every operator (`filter`, `map`, `join`, `leftJoin`, `groupBy`, `aggregate`,
  `orderBy + limit`) processes only the changed delta `O(|Δ|)` rather than the
  full collection `O(|Table|)`.
- Joins mechanically propagate join-key labels into output `shape_label`
  (`a.shape ⊔ b.shape ⊔ a.key_label ⊔ b.key_label`), enforcing label-metadata
  and existence confidentiality (Invariants 12 and 14) by construction.

### Two-tier label-bucketed clearance for multiplayer

To avoid running `U` copies of a view for `U` connected users (the Lunch Poll
per-viewer fan-out and FabriChat per-session row bottlenecks) while preserving
strict row-level clearance:

```mermaid
flowchart LR
    Delta["Commit Delta (+1 row, LabelId=42)"]
    T1["Tier 1: Space-Wide IVM (Run ONCE per space)"]
    Bucket["Pre-Aggregated by (group_key, LabelId) (~10-50 distinct LabelIds)"]
    ACL["Reactive ACL and Grants Table (Delta on revoke)"]

    Alice["Tier 2: Alice Clearance (cached permits(Alice, LabelId))"]
    Bob["Tier 2: Bob Clearance (cached permits(Bob, LabelId))"]

    Delta --> T1 --> Bucket
    Bucket --> Alice
    Bucket --> Bob
    ACL --> Alice
    ACL --> Bob
```

1. **Tier 1 (space-wide, runs once):** Indexing, joins, and pre-aggregations
   run once per space, grouping aggregates by `(group_key, LabelId)`.
2. **Tier 2 (per-principal projection, `O(distinct_labels)`):** A 10,000-row
   table typically holds only ~10–100 distinct `LabelId`s. Clearance
   `permits(principal, label_id)` evaluates once per `(principal_epoch, label_id)`
   and folds only the cleared label buckets.
3. **Reactive revocation:** `Space(X)` ACLs and `policyState` grants are
   themselves reactive tables feeding Tier 2. Revoking a role or grant emits a
   single delta that bumps `principal_epoch` and retracts only the affected
   label buckets from live subscriptions.

### When derived values are stored (four-tier persistence criteria)

Today's runtime persists nearly every intermediate `computed`/`lift`/`.map()`
node as durable SQLite documents, multiplying disk, RAM, sync traffic, and
write contention across long pipelines. Under DBSP + ECS + MMR logs, derived
values follow a strict **four-tier persistence model**:

1. **Tier 0 — Stateless fused streaming (0 bytes stored, 0 bytes retained):**
   Linear per-row operators (`filter`, `map`, column projection, `union`,
   Adapter Views, Tier-2 per-principal clearance filters, and UI slot
   projections) satisfy `L(ΔA) = Δ(L(A))` and hold zero state. Adjacent linear
   stages fuse into a single Wasm loop with no intermediate storage or buffers.
2. **Tier 1 — Ephemeral operator state & narrow-waist checkpoints (working
   memory / discardable CoW cache, NEVER in the MMR log):**
   - *Minimal stateful DBSP indexes:* Join inputs pruned to only the downstream
     columns (reusing existing base-table indexes directly when aligned),
     16-byte `(count, sum)` accumulators per `(group_key, LabelId)` for
     invertible aggregates, and compact ordered key indexes for non-invertible
     aggregates (`min`/`max`/`top-k`) so deletes stay `O(log N)`.
   - *Narrow-waist fan-in checkpoints:* When a multi-source pipeline reduces
     many rows to a compact summary read by multiple downstream views (e.g.,
     100,000 raw rows → 50 summary rows), cache only the narrow waist in a
     discardable CoW checkpoint file tagged `(pipeline_ir_cid, input_seq_vector)`
     — never the wide intermediate fan-out.
3. **Tier 2 — Durable derived state (committed to Aspect tables & verifiable
   MMR log) ONLY when one of five semantic criteria holds:**
   - *Non-deterministic or external-effect outputs (`llm`, `fetch`, `agent`,
     external `clock`):* Non-reproducible, costly, and minting new external
     provenance (`Origin`, `Caveat(prompt-influence)`). Commit the effect's
     output once; keep deterministic formatting stages below it in Tier 0/1.
   - *Cross-space or external verifiable commitments:* Outputs exported with a
     `SignedReceipt` or crossing an egress sink so third parties can verify
     provenance without replaying private upstream history.
   - *Point-in-time semantic snapshots (freeze-on-write):* Values explicitly
     locked by an action (e.g., invoice totals, signed user approvals, or
     point-in-time CFC endorsements/declassifications under CFC §8.9.4) that
     must not change retroactively when upstream sources mutate.
   - *Stable entity identity minting:* Pipelines that mint new addressable
     `EntityHandle`s (e.g., connector ingestion or entity resolution) so other
     patterns can attach annotations and `Ref`s to a durable anchor.
   - *Explicitly memoized heavy irreversible reductions* whose recomputation
     exceeds cold-start budgets (e.g., OCR, embeddings) while remaining compact
     — using an ephemeral disk checkpoint unless one of the four semantic
     criteria above also requires MMR-log commitment.
4. **Tier 3 — Idle space eviction (0 RAM when parked):**
   When a space goes idle, Tier-1 narrow-waist DBSP checkpoints flush to a
   discardable CoW cache file and RAM drops to zero. On wake, remapping the CoW
   base store and narrow-waist checkpoints plus replaying only the binary deltas
   from `checkpoint_seq..head_seq` restores live state in ~5–20 ms.

**Worked multi-source pipeline example (Household Command Center — 5 sources,
67,500 base rows):**
- *Base sources* (50k emails, 5k calendar events, 2k texts, 10k transactions,
  500 PDFs): **Tier 2** durable base Aspects.
- *Stage 1* (30-day filter + normalize + Adapter Views → 1,200 rows): **Tier 0**
  fused stateless stream (0 bytes stored).
- *Stage 2* (cross-source join + group by topic → 40 label-bucketed
  accumulators): **Tier 1** ephemeral DBSP cache (~80 KB pruned join index +
  ~2 KB accumulators; never in MMR log).
- *Stage 3* (LLM collision detection & action plan → 6 items): **Tier 2**
  durable Aspect + MMR log (non-deterministic + `prompt-influence`).
- *Stage 4* (rank + per-parent Alice/Bob clearance) & *Stage 5* (DOM slots):
  **Tier 0** / client-only (0 bytes stored).

### Demand-driven execution and autonomous triggers

To avoid both eager push waste (maintaining hundreds of unwatched views) and
today's dynamic `DemandMirror` cost (300–500 ms per vote walking JSON Schema
closures to discover demand), downstream execution runs strictly when demanded
across three explicit demand classes:

1. **Live interactive demand (refcounted static DAG + keyed push-down):**
   - Every `view` is dormant (`refcount == 0`) by default and executes zero
     work on commits when unwatched.
   - Subscribing to a named view walks **backward along static compile-time DAG
     edges** (~10–50 pointer hops, never a schema closure walk) to increment
     `refcount` on upstream Tier-1 operators. All viewers of the same view share
     one Tier-1 refcount while Tier-2 fans out per-principal deltas.
   - **Parameterized key push-down (Magic Sets):** Subscribing to
     `TopicDetail(topic_42)` pushes `topic_42` backward into upstream indexes
     (`Cites.by_dst[topic_42]`, `Comments[topic_42]`). Commits to unrelated keys
     check `active_keys.contains(k)` in ~5 ns and perform zero downstream work.
     When the last subscriber leaves, `refcount` drops to `0` and the view
     deactivates immediately.
2. **Dormant / on-demand pull (`O(1)` version skip + coalesced catch-up):**
   - Keyed Tier-0 views probe the materialized CoW B-tree directly at `head_seq`
     (~10–50 µs).
   - Stateful Tier-1 views with a checkpoint at `frontier_seq` first compare
     each upstream Aspect's `last_modified_seq` against `frontier_seq`: if
     nothing upstream changed, `frontier_seq` advances to `head_seq` in ~10 ns.
     Otherwise, the runtime pulls only the binary deltas in
     `(frontier_seq, head_seq]`, cancels opposing updates (`+x`/`-x`), and runs
     one vectorized DBSP catch-up pass (falling back automatically to a fresh
     binary scan when the accumulated delta batch exceeds the base table size).
3. **Autonomous headless triggers ("while nobody is looking"):**
   - Work that must execute with zero connected clients (such as a household
     agent detecting schedule collisions in [why.md](../why.md), webhook
     ingestion, or scheduled wakes) declares an explicit, budgeted `trigger`
     that acts as a standing demand root when installed:

```text
trigger DetectScheduleCollision(
  events: TableCap<CalendarEvent>,
  emails: TableCap<Email>,
  alerts: TableCap<HouseholdAlert>,
) on delta(events, emails where e.tag == "school")
  coalesce 5s
  budget { fuel: 500_000, llm_calls: 1 / 60s }
{
  // Executes only when a matching delta commits, even with 0 clients connected.
}
```

   - **Narrow dispatch, coalescing, and budgets:** Unrelated commits check
     `armed_triggers_by_aspect[aspect]` in ~5 ns and wake nothing. Burst writes
     (such as a 500-email connector sync) coalesce into one delta wave before
     firing, bounded by explicit fuel, rate, and LLM budgets.
   - **Cross-space demand:** A view or armed `trigger` in Space B depending on
     a view in Space A holds one refcounted binary delta subscription on Space
     A, releasing it cleanly when Space B deactivates.
   - **Automatic CFC trigger-read PC taint (CFC §8.9.2):** Because the wake
     predicate is an explicit IR/DBSP filter, the runtime injects
     `trigger_delta.shape_label ⊔ predicate_label` directly into the trigger's
     initial `pc_label`, closing covert "trigger fired vs. did not fire" leaks
     without dynamic trigger-index scans while quantized wake windows preserve
     timing-channel resistance.

Commit-time dispatch therefore reduces to four fast steps:

```text
On Commit(seq, binary_deltas):
  1. Stamp `aspect.last_modified_seq = seq` for each touched Aspect (~10 ns).
  2. Step only active Tier-1 DBSP nodes (`refcount > 0`) whose pushed-down
     `active_keys` intersect `binary_deltas`, and push Tier-2 deltas to clients.
  3. Enqueue matching armed `trigger`s into their coalesced wave window with
     `initial_pc = trigger_delta_label`.
  4. Touch nothing for dormant views (`refcount == 0`).
```

---

## Pillar 4: Compiled client-side UI, optional precomputation, and server-verifiable trusted surfaces

### Decoupling UI from transactional storage

Persisting VDOM as mutable database cells is what couples rendering into SQLite
revisions, schema traversal, `cell.sink()` scheduler effects, and per-child
worker IPC. Instead:

1. **Zero VDOM in transactional storage.** The database and verifiable log store
   only typed aspects, references, labels, and intents. UI templates are
   immutable compiled artifacts cached by content hash.
2. **Compiled fine-grained DOM slots.** Each `ui` template compiles to a static
   DOM clone (`cloneNode(true)`) plus direct slot bindings (`TextSlot`,
   `AttrSlot`, `KeyedListSlot`) driven by local view deltas. Mutations within an
   animation frame write into one linear-memory typed-array command buffer and
   flush once per frame.
3. **Zero-overhead `CfcTrustedRenderProfile` (§18.4).** At every text/prop slot,
   the client TCB checks `render_cache[(viewer_epoch, label_id)]` in ~5 ns and
   verifies ambient text-integrity constraints against `LabelEntry.integ`
   synchronously (no async `cell:getCfcLabel` IPC queues).
4. **Local ephemeral session state.** Active tabs, scroll offsets, and unsent
   drafts live in local client memory, eliminating per-session head-row write
   amplification and server worker CPU spent on per-session rows.

### Optional precomputed UI cache for fast cold load

Separating VDOM from *transactional cells* does not preclude precomputation.
Because a `ui` template is a pure deterministic function
`Render(template_cid, view_state_at_seq, viewer_clearance)`, the server or edge
can optionally maintain an **ephemeral, discardable precomputed SSR/binary UI
snapshot** for hot views. On cold load, the client receives one compressed frame
containing pre-rendered HTML for instant first paint plus packed initial view
state and the compiled Wasm template to take over incremental `O(|Δ|)` updates.

### Server-side reachability verification for trusted UI actions

Trusted UI actions (such as `cfc-authorized-save` or confirming a sensitive
release) face two distinct adversaries: (1) an untrusted pattern running inside
an honest client, and (2) a compromised client fabricating an action claim.

Because `ui` templates are deterministic compiled projections over `seq`-versioned
space state, the server can **independently verify trusted-surface reachability
without storing VDOM**:

When the user activates `<TrustedSurface id="confirm-save">` at revision
`seq = 1042`, the client submits:

```text
TrustedActionIntent {
  seq: 1042,
  template_cid: Hash,
  surface_id: "confirm-save",
  surface_key: EntityId,             // item/row context inside @for
  displayed_snapshot_digest: Blake3, // hash of reviewed text/props shown
  action_id: ActionId,
  action_args: PackedBytes,
  gesture_sig: Sig,                  // session key, or WebAuthn/SPC for high stakes
}
```

Before executing the action, the authoritative server TCB performs **targeted
single-surface evaluation** (~10 µs — evaluating only the clicked
`<TrustedSurface>` subtree for `surface_key` against state at `seq = 1042` and
the viewer's clearance):

1. **Template attestation:** `template_cid` matches the reviewed module named
   by `writeAuthorizedBy` / surface policy.
2. **Reachability proof:** Evaluating branch guards (`@if`, `@for` membership,
   viewer clearance) at `seq = 1042` proves the surface was mounted and
   reachable — not hidden in a dead branch or bypassed by a rogue client.
3. **What-You-See-Is-What-You-Commit binding:** Recomputing
   `BLAKE3(reviewed_text_and_props)` from authoritative state at `seq = 1042`
   equals `displayed_snapshot_digest`, and the surface's compiled event binding
   produces the exact `(action_id, action_args)`.
4. **Freshness:** `seq = 1042` sits within the allowed staleness window and any
   single-use grant/nonce is unconsumed.

**Honest trust boundary:**
- **Proved without trusting the client:** Neither a malicious pattern nor a
  compromised client can invoke a trusted surface with arguments or displayed
  text that were unreachable at `seq`, and `(seq, template_cid, surface_id,
  displayed_snapshot_digest)` commit directly into the verifiable log receipt
  for third-party replay.
- **Where client trust still enters — and how to close it:** A compromised
  client viewing a legitimately reachable button at `seq = 1042` could still
  synthesize a click without human intent. For high-stakes actions
  (declassification grants, space admin changes, financial egress), binding
  `gesture_sig` to a hardware-backed **WebAuthn / Secure Payment Confirmation**
  assertion signing `displayed_snapshot_digest` closes even a compromised
  browser tab, while everyday interactions remain 120 fps with zero VDOM
  persistence.

---

## Pillar 5: Binary delta multiplayer, server-authoritative intents, and multi-core execution

1. **Named binary view delta streams:** Clients subscribe to named compiled
   views (with window/pagination parameters) rather than ad-hoc JSON Schema
   graph walks. The server pushes compact binary row deltas
   `(+entity_id, packed_row, label_id)` or `(~entity_id, field_mask, bytes)`
   over WebTransport / WebSocket, shrinking a 217-topic board survey from
   **24.7 MB** to **~40 KB** (~600× less bandwidth).
2. **Typed intent commits with lightweight local optimism:** Clients submit
   signed typed intents (`ActionId + packed args + UCAN`) rather than OCC
   mutations over derived documents, eliminating multi-client write storms and
   remote-echo loops. The client executes the same tiny Wasm action into an
   ephemeral **optimistic intent ring** over its local view for 0 ms perceived
   latency and pops it when the server's `seq` delta arrives — eliminating
   whole-document speculation overlays and ~1 s/vote producer currency proofs.
3. **First-class collaborative text:** Rich/collaborative text uses a native
   CRDT column type (`CrdtText`) compiled to Wasm on both client and server
   rather than JSON array patches.
4. **Multi-core space sharding and millisecond cold activation:** Each space
   runs as an independent actor across an N-core Rust thread pool (no
   single-threaded event loop where session flushes starve incoming frames).
   Because a space's materialized snapshot and pre-compiled Wasm fit in
   megabytes, cold activation takes **~5–20 ms** (vs. **22 s** today), allowing
   aggressive LRU eviction of idle spaces without cold-start cliffs
   ([serving-worker-heap.md](serving-worker-heap.md)).

---

## Pillar 6: BLAKE3 verifiable log, cheap receipts, and minimal enclave TCB

1. **BLAKE3 over canonical binary:** Fixed-layout binary rows, deltas, and
   interned labels already have one canonical byte representation — replacing
   canonicalized JSON + SHA-256 (10–29% of CPU and 160 MB of worker heap) with
   SIMD BLAKE3 (~5–10 GB/s, zero key sorting, zero tree allocations).
2. **Append-only BLAKE3 MMR log and ~30 µs receipts:** Every committed intent
   appends one record to a per-space BLAKE3 Merkle Mountain Range log carrying
   `seq`, `prev_mmr_root`, `actor_did`, `ucan_invocation_cid`, `module_ir_cid`,
   `policy_snapshot_cid`, `input_state_root`, `output_delta_hash`,
   `output_label_root`, `egress_commitments`, and `node_sig` (bound to the
   enclave attestation key). Generating a full `SignedReceipt`
   ([04-receipts.md](../specs/verifiable-execution/04-receipts.md)) costs
   ~30 µs and supports deterministic replay and light-client proofs.
3. **Post-commit outbox (§8.10.7):** External sinks (`fetch`, `llm`,
   cross-space sends) commit first, re-verify destination/grant bindings at
   flush, write a create-only permanent egress record, and commit its digest
   into the log.
4. **Enclave-grade TCB (~25k–30k LOC Rust):** Replacing Deno + V8 + TypeScript
   compiler + SES + 120k+ LOC runtime TS with a single static Rust binary
   (IR verifier ~2k LOC, Wasmtime/Cranelift sandbox, interned Layer-1/2 CFC
   engine ~3k LOC differential-tested directly against `commonfabric/specs`
   under `cfc/formal/`, DBSP + ECS binary store ~12k LOC, BLAKE3 MMR log +
   UCAN + transport + outbox ~8k LOC) makes reproducible enclave builds (TDX /
   SEV-SNP / Nitro) practical and auditable.

---

## Design principles: security, privacy, and emergent composition

The six pillars above are not independent optimizations. They are consequences
of trying to satisfy two demanding goals simultaneously — **strict data-attached
information flow control** and **emergent composition without a priori
coordination** (independent agents writing patterns at different times that
combine seamlessly over real data). Eight design principles govern every
substrate decision:

1. **Entities are identity anchors; Aspects are decentralized, uncoordinated
   facts.** No single "owner schema" freezes what facts may attach to an
   entity. Any pattern can attach a new Aspect (`TriageAnnotation`, `InBoard`,
   `Cites`, `Bookmark`) to an existing `EntityId` — in the same space or in a
   different space — without modifying the original creator's Aspect or needing
   write authority on it. Separating facts into independent Aspects also gives
   CFC natural taint and authority isolation: an AI agent's `prompt-influence`
   annotation never contaminates or requires write access to a connector's
   `ConnectorObserved` record.
2. **Independent statements over mutable containers.** Prefer membership and
   relation rows (`InSet(set_id, member_id)`, `Cites(src, dst)`) over mutating
   a parent's array. Third parties can organize, tag, link, and backlink
   entities they do not own, with per-statement authorship, per-edge CFC labels
   (including existence confidentiality on private links and backlinks), and
   zero multi-writer contention.
3. **Narrow structural traits and retroactive adapters, not closed
   hierarchies.** Patterns interoperate through small, open structural Traits
   (`Mentionable`, `Timestamped`, `EntityBadge`) rather than agreeing on
   monolithic schemas upfront. Even when Pattern A creates
   `CalendarEvent { summary, start_ms }` without knowing `TimelineItem` exists,
   a later pattern can publish a pure **Adapter View** projecting
   `CalendarEvent` into `TimelineItem` while preserving exact per-field CFC
   labels and never touching Pattern A.
4. **Carry the reference, never launder the bytes.** Cross-pattern and
   cross-space composition passes 24-byte typed `Ref` handles rather than
   copying extracted payloads. References preserve live target integrity,
   dynamic ACL revocation, and cross-space provenance — and let a pattern with
   zero clearance to read target bytes still organize, route, and hand off
   `Opaque<Ref>` handles safely.
5. **Field-level label separation across composition boundaries.** Combining
   multiple Aspects in a view (`from e: Email with triage?: TriageAnnotation`)
   keeps each output column's `LabelId` distinct instead of smearing one
   Aspect's taint across the whole joined record. Without per-field separation,
   rich multi-pattern compositions quickly accumulate so many restrictive
   clauses that nothing useful can act or release.
6. **Least privilege derived from structure, never granted by author
   reputation.** A pattern accesses only the exact Aspects, columns, and
   actions its verified IR statically references, filtered by the acting
   viewer's clearance. There is no first-party bypass, no author allow-list,
   and no ambient authority — code generated thirty seconds ago composes on the
   exact same footing as a system pattern.
7. **Evidence-gated, fail-closed, auditable boundaries.** Every relaxation of a
   policy (exchange rules, revocable grants, `<TrustedSurface>` user consent)
   consumes runtime-minted or cryptographically verified evidence, commits
   atomically with any single-use receipt, and fails closed on missing policy,
   unsynced ACL, or fuel exhaustion — never leaking existence through error
   shape or timing.
8. **Shared substrate, personal lens.** Social-space state stays plural and
   unencumbered, while personal annotations, private reading lists, user-scoped
   trust closures (`Concept(uri)`), and local UI preferences live in a user's
   own space/scope and join at view time.

### Object-capability (ocap) handles and external lookup boundaries

Fast binary ECS tables must **not** reintroduce ambient global authority or
forgeable primary keys:

- **Scoped collection capabilities, never ambient tables.** Untrusted pattern
  code cannot run a global `from e: Email`. Every Aspect collection or index is
  an explicit capability (`TableCap<T>`, `AspectCap<A>`, `EdgeCap<E>`,
  `TraitViewCap<Tr>`) passed as an input, minted locally, or obtained via an
  explicit scoped directory capability. The linear-time IR verifier enforces
  that every read, join, or write names a reachable capability.
- **Opaque, unforgeable `EntityHandle` / `Ref`.** Inside `Fabric-TS` and IR,
  handles have no constructor from integers, strings, or bytes and expose no
  raw bit representation or address ordering — only equality, hand-off, and
  dereference. On disk and on the wire, handles carry unguessable 128-bit
  capability IDs (CFC Spec §17).
- **Explicit external-key lookup boundaries.** Natural external identifiers
  (email `Message-ID`s, URLs, human-typed `top/42`, webhook IDs) are never
  conflated with handles. Resolving one requires holding an explicit
  `LookupCap<ExternalKey, Handle<T>>` (e.g., a connector index or board naming
  index) that checks existence confidentiality (`shape_label` + viewer
  clearance) with strict **miss-indistinguishability** (absent and unauthorized
  both return identical `None`) and propagates `key_label` into the returned
  `Ref`'s `link_label`.

### Convergent reactivity and timing side-channel resistance

Building on [TIMING_SIDE_CHANNELS.md](../specs/sandboxing/TIMING_SIDE_CHANNELS.md),
compiled DBSP + deterministic Wasm formalizes timing-channel resistance as four
structural invariants:

1. **Zero internal oscillators.** Pure `view` operators and Wasm code have zero
   access to wall clocks, `performance.now()`, timers, threads,
   `SharedArrayBuffer`, or `Promise` racing; instruction fuel is hidden from
   guest code and fails closed on exhaustion.
2. **Confluence eliminates arrival-order and compute-duration channels.**
   Because DBSP Z-sets form an Abelian group (`Δ₁ + Δ₂ = Δ₂ + Δ₁`), converged
   reactive state is invariant to arrival order and upstream execution speed.
   Modeling `fetch` and `llm` as **reactive post-commit outbox nodes** (never
   imperative `await fetch()`) prevents patterns from bracketing secret-dependent
   loops with external round trips to synthesize a fine clock (Channel 7) or
   encoding secrets into request dispatch timing. The trusted runtime owns both
   clock edges: outbound requests dispatch on quantized, canonically ordered
   outbox windows, and streaming completions (`partial`) enter the reactive
   graph on a coarsened grid (≤1 Hz).
3. **Unpredictable user events with sustained-cadence shaping.** User-triggered
   actions carry no sub-second clock and pass through per-pattern token-bucket
   shaping (realtime for bursts, floored to ~1 Hz sustained) so held keys cannot
   serve as a reference oscillator.
4. **Multi-step external workflows without reopening raw `fetch()`.** Sequential
   non-idempotent workflows such as OAuth 401 refresh + retry
   ([handler-callable-egress.md](handler-callable-egress.md)) are modeled as
   declarative workflow state machines emitting idempotent outbox requests and
   advancing on reactive completion deltas — keeping dispatch timing under
   runtime-owned quantized windows.

---

## Rollback, undo, and branching

Because the store combines a **Copy-on-Write (CoW) B-tree**, an **append-only
BLAKE3 MMR log**, and **signed-weight DBSP Z-sets**, rollback, undo, and
branching split cleanly into four operations — without ever rewriting verifiable
history or violating CFC monotonicity:

1. **Branching and forking (`O(1)` time, `O(0)` copied bytes).** Every
   committed `seq` in the CoW B-tree is an immutable root page pointer. Forking
   at `seq = S` records `(branch_id, parent, fork_seq: S, root_page: RootPageId(S),
   mmr_root: MmrRoot(S))` in ~10 µs. Branch writes allocate CoW leaves and
   append to a branch-local MMR segment, inheriting all CFC labels and ACLs at
   `S` while quarantining external outbox egress by default. Merging back never
   swaps raw pages: it replays the branch's intent log (or verified delta)
   against parent `head`, re-checking current ACLs, write authority, and CFC
   monotonicity at merge time.
2. **Transaction abort and client optimistic rollback.** A server-side abort
   (CFC denial, fuel limit, CAS mismatch) drops the uncommitted CoW write
   transaction and delta buffer with zero disk I/O. On the client, rolling back
   a rejected speculative intent `I` feeds its negated Z-set delta `-Δ(I)` into
   the local DBSP views — exact `O(|Δ|)` undo without recomputing views.
3. **User-facing logical undo / redo (multiplayer-safe).** Never truncates the
   MMR log or clobbers concurrent collaborators. `Undo(target_seq)` computes
   the selective inverse delta `-Δ(target_seq)` (checking against intervening
   overwrites, or applying CRDT inverse ops for `CrdtText`) and appends a **new
   forward commit** at `seq + 1`. `declared_label` ratchets never loosen on
   undo, and any already-flushed external egress stays permanently recorded in
   the create-only egress ledger.
4. **Space-level point-in-time restore (`RestoreCheckpoint(to_seq=S)`).** To
   recover from a buggy migration or write storm without rewriting verifiable
   history, the runtime computes the compensating delta
   `Δ_restore = State(S) - State(head)` from the CoW snapshot at `S` with
   fail-closed CFC clamping: `declared_label` ratchets and **ACL / grant
   revocations** applied since `S` are preserved by default (restoring old data
   never silently re-admits a revoked participant or loosens a tightened label
   without an explicit declassification grant), and permanent egress records
   stay intact. `Δ_restore` commits forward as `seq = head + 1` and converges
   DBSP views and connected clients in milliseconds.

---

## Schema evolution and migration

Moving from untyped JSON documents to compiled binary Aspect tables, static IFC,
and an append-only verifiable log raises a central durability question: how do
populated spaces evolve over months and years without downtime, breaking live
compositions, or laundering CFC labels?

### 1. Versionless, descriptor-indexed binary layouts

Following [DEVELOPMENT.md](../development/DEVELOPMENT.md) (design formats and
protocols without version numbers), Aspect binary layouts never rely on fragile
global struct version numbers (`v1`/`v2`) or blind positional offsets across
upgrades:

- Every field in an Aspect carries a **permanent numeric Field ID (`u16`)**
  (never reused after retirement), recorded in an immutable **Aspect Field
  Descriptor** addressed by its BLAKE3 CID in the space's schema registry.
- Stored rows carry a tiny `descriptor_id: u32` + presence bitmask + packed
  field slots. The runtime specializes an inline offset table per
  `(descriptor_id, reader_view_id)` pair, so field loads stay ~2 ns even when a
  single Aspect table holds rows written under several historical descriptors.
- **Routine changes cost zero data rewrites (`O(1)` metadata update):**
  - *Add an optional or defaulted field:* old rows have bit `k = 0` and read
    `None` or the declared default immediately.
  - *Rename a field:* pure metadata alias over the same `field_id`; zero
    migration and zero reader breakage.
  - *Deprecate/retire a field:* stop writing it and permanently tombstone its
    `field_id`; historical bytes remain readable until an optional compaction
    pass drops retired columns.

### 2. Decoupled aspects and verbs (solving the verb-evolution trap)

As [verb-evolution.md](verb-evolution.md) documents, coupling verbs into a
piece's stored argument/result JSON Schema causes ordinary changes (such as
adding a verb to `Note`) to break unrelated holders (`Board`), while leaving
verb outputs completely unchecked.

Under ECS Aspects and compiled `Fabric-TS`:
- **Aspects hold data; Actions (verbs) are separate declarations.** Adding a
  new `action` over `Note` leaves `Note`'s stored Aspect schema untouched, so
  holders never break.
- **Full bidirectional contract checking at upgrade time (<10 ms):**
  - *Aspect schemas:* may add optional/defaulted fields and secondary indexes;
    may not drop or incompatibly retype fields relied upon by active baselines.
  - *Actions (verbs):* inputs are contravariant (may add optional/defaulted
    parameters or relax required to optional); declared outputs are covariant
    (may add fields, never remove or narrow promised fields — closing the
    unchecked-output gap).
  - *Views:* declare only the narrow columns they actually read (row
    polymorphism), so adding columns or companion Aspects to an entity never
    breaks existing readers.

### 3. CFC label evolution under monotonicity

Schema upgrades interact directly with the monotone declared-label ratchet
(`cfc/08-12-store-label-monotonicity.md`):

- **Tightening a column's declared label** (adding confidentiality clauses,
  shrinking `anyOf` alternatives, raising a `requiredIntegrity` floor) is
  admitted automatically and takes effect monotonically on subsequent reads and
  writes.
- **Loosening a column's declared label** (dropping a clause, widening an
  audience, lowering an integrity floor) is **refused at upgrade admission**.
  Relaxation happens only through explicit CFC release routes (exchange rules,
  revocable grants, or intent-gated declassification events committed to the
  verifiable log).
- **Update-added owner-scoped fields**
  ([piece-creator-owns-update-added-fields.md](piece-creator-owns-update-added-fields.md))
  bind to the entity's runtime-recorded creator principal rather than to the
  first writer after upgrade.
- **Write-authority upgrades (`writeAuthorizedBy`, CFC §8.15):** Changing an
  action's IR changes its `module_ir_cid`, which intentionally does **not**
  auto-inherit prior write authority; authority transfers only via explicit
  policy/delegation update or reviewed-module endorsement.

### 4. Three classes of migration and instant CoW rehearsal

1. **Class 1 — Additive, defaulted, renamed, and newly indexed changes (~90% of
   evolutions):** Zero-copy via Field ID descriptors. New secondary indexes
   build asynchronously from a CoW MVCC snapshot and catch up from the delta
   log before cutting over live.
2. **Class 2 — Structural or type-changing migrations (e.g., splitting a field,
   changing a union representation, factoring fields across Aspects):**
   - *Prefer Dual-Aspect + Adapter View first:* introduce a new Aspect or new
     `field_id`s alongside a pure Adapter View projecting old rows into the new
     shape, so old and new patterns coexist without destructive rewrites.
   - *CFC-preserving verifiable backfill (when rewriting stored bytes):* run a
     pure, deterministic migration `action` in batched commits inside the
     verified Wasm sandbox. Every rewritten row flows through the normal CFC
     engine and MMR log — propagating confidentiality mechanically, preserving
     `shape_label`, and dropping `value-bound` integrity unless the migration
     is explicitly endorsed.
3. **Class 3 — Instant upgrade rehearsal via O(1) CoW space clones:** Because
   the CoW B-tree clones a populated space in milliseconds rather than copying
   multi-gigabyte SQLite files, rehearsal against real data
   ([space-clone-rehearsal.md](../development/space-clone-rehearsal.md)) can
   run automatically before every live upgrade — verifying contract
   compatibility, CFC monotonicity, DBSP view convergence, and memory budgets
   on a writable clone first.

### 5. Long-term verifiable log durability across compiler upgrades

Every MMR log entry pins its `module_ir_cid`, `policy_snapshot_cid`, and the
immutable **Aspect Field Descriptor CIDs** used by its binary deltas. Because
the Typed IFC-SSA IR and field descriptors are minimal, self-describing, and
additive, a future runtime node can deterministically decode, verify, and
replay historical commits from genesis without maintaining legacy TypeScript
compiler versions or multi-stage AST pipelines.

---

## Projected performance budget

| Metric / Benchmark | Current (Measured) | Target | Improvement | Primary Enabler |
| --- | --- | --- | --- | --- |
| Handler dispatch (`plainWalk`, 1,184 rows) | **294.3 ms** (0.21 ms JS) | **0.1–0.3 ms** | ~1,000× | Binary scan + static IFC + Wasm |
| Fixed handler dispatch floor (`scalarKey`) | **14.4 ms** | **<0.05 ms** | ~300× | Compiled action, no schema walk |
| 100 cell writes + commit | **27.8 ms** | **<0.1 ms** | ~300× | Binary delta + materialized store + BLAKE3 |
| 2,000-row linked read (`eager-link-read`) | **67.4 ms** | **<0.15 ms** | ~450× | 24-byte `Ref` + columnar scan + `u32` labels |
| CFC commit prepare (800 R / 200 W) | **18.0 ms** (Loom: **1,079 ms**) | **<0.03 ms** | ~600–30,000× | Static IFC + interned `LabelId` |
| Pattern verify + load (450 KB module) | **78 ms verify + 15–37 ms SES** | **<1 ms + 5 µs** | ~100× | Linear-time IR verifier + Wasm CoW |
| UI mount @128 children | **82.8 ms** | **<0.5 ms** | ~160× | Compiled DOM slots + `O(1)` display gate |
| UI single-child update @32 children | **5.9 ms** | **<0.05 ms** | ~120× | Direct slot binding + 1 frame flush |
| Seed 100 Topics (time / RAM) | **274 s / 2.6 GB** (26 MB/topic) | **<0.2 s / ~2 MB** | >1,000× | ECS tables + DBSP `O(\|\Delta\|)` join + `u32` labels |
| 10,000-Topic board | **OOM (~260 GB) / hours** | **<2 s seed, <50 ms load, ~60 MB** | Unlocks scale | Columnar store + `orderBy/limit` IVM |
| 217-topic CLI survey wire payload | **24.7 MB** (20,039 docs) | **~40 KB** | ~600× | Named binary view delta stream |
| Cold space reactivation after park | **21.9–22.8 s** | **<20 ms** | ~1,000× | Memory-mapped snapshot + Wasm cache |
| CLI `cf` startup | **2.6–4.0 s** (817–1,464 modules) | **<15 ms** | ~200× | Native Rust CLI binary |

---

## Staged validation and rollout plan

This proposal can be de-risked incrementally before committing the full product:

1. **Phase 0 — Vertical proof benchmark (2–3 weeks).** Build a standalone Rust
   prototype of Pillar 2 (ECS binary store + interned `u32` Layer-1/2 CFC
   engine) and Pillar 3 (DBSP incremental joins/aggregates + Tier-1/Tier-2
   label-bucketed clearance). Benchmark the 100 / 1,000 / 10,000-Topic Board
   (with `InBoard`, `Cites` backlinks, and separate `Annotation` aspects) and
   1,184-vote Lunch Poll workloads head-to-head against the current runtime,
   and differential-test Layer-1/2 CFC behavior against `commonfabric/specs`
   under `cfc/`.
2. **Phase 1 — `Fabric-TS` compiler and linear-time IR verifier.** Implement the
   Rust parser, static IFC checker, Typed IFC-SSA IR verifier, and
   Wasm/Cranelift codegen. Compile `counter`, `lunch-poll`, and `topics`
   (including backlinks, annotations, and `<TrustedSurface>`), and measure
   agent authoring success rates against the compiler's diagnostics.
3. **Phase 2 — Client compiled UI, binary sync, and trusted-surface
   verification.** Build the Wasm client runner, binary view-delta transport,
   optimistic intent ring, compiled DOM slot renderer with `O(1)` display-fit
   gates, optional ephemeral SSR snapshot cache, and ~10 µs on-demand server
   `<TrustedSurface>` verification. Run `topic-board-navigation` and
   `topic-board-scale` (100 / 1,000 / 10,000) head-to-head.
4. **Phase 3 — Verifiable log, receipts, and enclave attestation.** Wire the
   BLAKE3 MMR append-only log, Ed25519 receipts, UCAN commit-time verification,
   post-commit outbox ledger, WebAuthn/SPC step-up for high-stakes trusted
   surfaces, and reproducible confidential-VM builds.

## Open questions for Phase 0–1

- **Cross-space aspect annotations and ACL churn:** Specify exact caching and
  invalidation semantics when an annotation aspect in Space A references an
  entity in Space B whose ACL or existence label mutates.
- **IR format and formal correspondence:** Decide whether the Layer-1/2 Rust
  evaluator is extracted from or differential-tested against the Lean model in
  `commonfabric/specs` under `cfc/formal/`, and pin the Typed IFC-SSA IR and
  Aspect Field Descriptor wire formats (additive, versionless self-describing
  descriptors).
- **Adapter View discovery and conflict rules:** Specify how multiple third-party
  Adapter Views implementing the same Trait over an entity compose (union vs.
  explicit preference) without introducing nondeterministic ordering or covert
  existence leaks.
