# Compiled IFC-Relational Runtime Proposal

This document proposes a clean-sheet, performance-first runtime and compiler
architecture for Common Fabric. It keeps the system's core goals intact —
Contextual Flow Control (CFC), multiplayer by default, composable agent-authored
patterns, and verifiable execution — while reversing the 2024 architectural bet
that made all four run as dynamic, interpreted layers over unstructured
JavaScript and JSON.

**Status.** Architectural proposal (revised after five-domain internal
adversarial reviews and an independent external review covering CFC §8.17
row-set semantics, operator commutativity, indexed-collection baselines,
freshness frontiers, reconciliation, and Phase 0 controls). **Decision scope:**
approve a narrower Phase 0 relational-and-CFC experiment against an independent
full-recomputation oracle and current `main`'s indexed-collection control; defer
any replacement-runtime decision until Phase 0 clears those gates.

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
| Handler dispatch (`plainWalk`, 1,184 rows) | `runtime/runner/test/handler-dispatch-cost.bench.ts` | **294.3 ms** (p75 268 ms; independent rerun 321.5 ms) | Emulated store, eager plain argument materialization, result check, send through commit callback. User JS takes **0.207 ms**; the rest re-walks the same 1,184 rows 4–5× against JSON Schema (~1,400× overhead). Note: Lunch Poll's real handler binds a handle, so Phase 0 compares plain walk, keyed lookup, and vote mutation separately at matched completion points. |
| Handler dispatch (`scalarKey`, 1 scalar) | Same | **14.4–18.4 ms** | Fixed per-event dispatch floor burns nearly a 60 fps frame for one read. |
| 100× `cell.set()` + commit (in-memory emulate) | `runtime/runner/test/scheduler.bench.ts` | **27.8 ms** (278 µs/write) | `100 raw tx.write + commit` takes **15.8 ms** (158 µs/write) with zero disk fsync. |
| Eager linked read (2,000 rows, 2 hops/row) | `runtime/runner/test/eager-link-read.bench.ts` | **67.4 ms** (max 127.7 ms) | ~34 µs/row across link resolution, label checks, and schema traversal. |
| 100× `cell.get()` (complex schema / array key) | `runtime/runner/test/cell-read-path.bench.ts` | **11.0–33.3 ms** | 110–333 µs per read. |
| CFC `prepare` (800 reads, 200 writes, 1k entities) | `runtime/runner/test/cfc-prepare-ladder.bench.ts` | **18.0 ms** (4.3 ms flow, 10.2 ms digest) | Un-interned JSON atom comparisons, `hashStringOf` inside sorts, full activity digest. |
| Memory-v2 `trackGraph` cold (1,000 linked docs) | `runtime/memory/test/v2-query-coverage.bench.ts` | **25.6 ms** | Fixture seeds `set` revisions: 3,001 schema traversals + 1,000 direct `set` decodes on cache miss (patch replay applies to `patch` revisions, measured separately). |
| Worker VDOM mount+unmount @128 children | `runtime/html/bench/worker-reconciler-mount.bench.ts` | **82.8 ms** (max 200 ms) | ~650 µs/child; single-child live update @32 children is **5.9 ms**. |
| ESM body verification (450 KB pattern) | `runtime/runner/test/esm-verifier.bench.ts` | **71.0–83.7 ms** | Re-parsing emitted CommonJS on cold module load. |
| SES Compartment eval / fresh callback | `runtime/runner/test/ses-boundary.bench.ts` | **15.6 ms** / **37.0 ms** | Shared creator cache callback is still **336.5 µs**. |
| Note create+remove @0 → @128 notes | `runtime/runner/test/default-app-note-create.bench.ts` | **25.9 ms → 79.7 ms** | Headless, no browser, no network; linear in collection size. |
| Seed 30 / 60 / 100 Topics *(historical list-based board)* | [BENCHMARKS.md](../development/BENCHMARKS.md) (M3 Max) | **33 s / 143 s / 274 s**; **0.95 / 1.6 / 2.6 GB** | **Historical list-board baseline** (~26 MB/topic peak RSS; 260 GB extrapolation is for that list board). Newer `main` (`93e7cf5ed0`) moves membership to an indexed collection with ordered SQL + `LIMIT 50` (1k/10k unmeasured; static-confidentiality mirrored columns, without general per-edge/per-member labeling). Phase 0 benchmarks against **current `main`'s indexed board** as the live control. |
| 217-topic CLI `cell get index` | [CLI topics board cost](../history/development/performance/2026-09-cf-cli-topics-board-cost.md) | **3.5–5.1 s** warm, **24.7 MB** inbound | 20,039 docs transferred to print **58 KB** (57 KB/topic doc, ~66% / ~38 KB is internal, schema, and argument metadata — not CFC label-map bytes). |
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
   `provenance`) and per-principal trust closure (`Concept(uri)`), dual
   `(pc_conf, pc_integ)` taint including trigger reads (Invariants 7, 8, 9),
   generic exchange rules (value-intrinsic, boundary-scoped, grant-guarded)
   evaluated to a fail-closed fueled fixpoint, module-policy artifact binding
   (Invariant 15), the three-component store monotonicity model (`declared`,
   `derived` with freeze-at-creation `shape`, and `link_carried`, plus
   container `iterate`), write authority, trusted rendered-text integrity
   (Invariant 13), label-metadata confidentiality (Invariant 12),
   existence/shape confidentiality (Invariant 14 and §8.17 fail-default
   row-set reads), post-commit send outbox with create-only egress records
   (§8.10.7), and prompt-injection containment on LLM and tool exits.
2. **Multiplayer by default.** Real-time social spaces, row-level clearance and
   dynamic ACLs, tab-durable client session state without server write
   amplification, optimistic local responsiveness, and zero multi-client
   conflict storms.
3. **Verifiable execution and append-only log.** Deterministic replay,
   cryptographically committed receipts (`codeCID`, input/output commitments,
   label commitments, policy hash), authorization at commit time, and a small
   core verification trusted computing base (TCB) suitable for confidential
   hardware attestation
   ([Verifiable execution](../specs/verifiable-execution/README.md)).
4. **Open-ended composability.** Independently agent-authored patterns compose
   across spaces and trust boundaries without trusting authors, support
   existing platform idioms (`Home`, `FabriChat`, `Loom`, `Topics`,
   `cfc-agent-prompt-injection-demo`), and upgrade safely against contract
   baselines.

## Architecture overview

Now that agents write all patterns — and 97%–99.9% of runtime overhead lives in
storage, CFC evaluation, incremental dataflow, and rendering rather than in
TypeScript syntax — we invert the compiler/runtime split without inventing a
bespoke language ecosystem or pulling a 400k-LOC JIT compiler into the enclave:

- Patterns are authored in a **strict TypeScript subset** (parsed with
  `oxc_parser` and type-checked with `tsgo`/`tsc`, reusing existing LSP,
  formatting, and LLM fluency) using explicit typed builders for `aspect`,
  `view`, `action`, `trigger`, and `ui`.
- The compiler lowers patterns into a **compact binary Typed SSA IR** verified
  in linear time (<1 ms) and executed directly by a **~2k–3k LOC zero-`unsafe`
  safe-Rust Typed SSA Bytecode VM** (with **one** shared cached `.wasm` build
  of that VM in the browser loading 2–15 KB IR blobs — eliminating Wasmtime +
  Cranelift from the enclave TCB).
- Security checks combine **static capability, `Opaque<T>`, and coarse
  sink-firewall verification** with **IR-instrumented dynamic `u32` label
  register tracking (`ConfClassId` + row-scoped `IntegId`, dual
  `(pc_conf, pc_integ)`)**, avoiding Jif/FlowCaml label-polymorphism thrashing
  while keeping per-operation overhead at nanoseconds.
- Storage flips to **single-WAL atomic commits** on a BLAKE3 MMR log (with
  per-segment Aspect posting indexes and a never-truncated Governance sub-log),
  an asynchronously flushed materialized binary ECS store (AEAD-encrypted and
  hash-chained in enclave mode), and incremental **BLAKE3-LtHash** state roots.

```mermaid
flowchart LR
    subgraph Authoring["1. Agent Authoring and Compilation (<10ms)"]
        Src["Strict TypeScript Subset (aspect / view / action / trigger / ui)"]
        Comp["oxc_parser + tsgo + Static Capability/Contract Compiler"]
        IR["Compact Typed SSA IR Bytecode (2-15 KB) + Field Descriptors"]
        Src --> Comp --> IR
    end

    subgraph TCB["2. Minimal Rust Core Engine / Enclave Node"]
        Ver["Linear-Time IR Verifier (~2k LOC, <1ms)"]
        VM["Zero-Unsafe Safe-Rust SSA Bytecode VM (~3k LOC, ~100ns load)"]
        IFC["Split Layer-1/2 CFC Engine (ConfClassId + Per-Row Integ, Dual PC)"]
        IVM["Demand-Driven DBSP Engine (Tier-1 Shared + Tier-2 Clearance)"]
        WAL["Single Atomic BLAKE3 MMR WAL + Posting Index + Governance Sub-Log"]
        Store["Recoverable Materialized Binary ECS Store + CAS Blobs"]
        Out["Split Outboxes: External Egress (§8.10.7) / Cross-Space Transport"]

        IR --> Ver --> VM
        VM <--> IFC
        VM --> IVM
        VM --> WAL
        WAL --> Store
        Store <--> IVM
        WAL --> Out
    end

    subgraph Client["3. Browser / Native Client (One Shared VM .wasm)"]
        Proto["Binary Delta Stream (WebTransport / WS)"]
        Conf["Confirmed View State + Rebaseable Pending Intent Ring"]
        Gate["TCB Display/Remote-Load/Text-Integrity Gate + Top-Layer Consent Dialog"]
        DOM["Hybrid DOM Bridge (Native Slots + SlotBindingHandle for cf-* + @virtualFor)"]

        IVM --> Proto --> Conf --> Gate --> DOM
        DOM --> Conf
        Conf --> Proto
    end
```

---

## Pillar 1: Strict TypeScript subset, linear-time IR verifier, and zero-`unsafe` SSA bytecode VM

### Why a strict TS subset + safe-Rust bytecode VM (instead of a bespoke language + Cranelift)

Two critical findings shape Pillar 1:

1. **Keep strict TypeScript syntax; do not build a bespoke language/LSP from
   scratch.** Over 97% of runtime slowness comes from Pillars 2–4 (storage,
   CFC, DBSP, UI), not TypeScript surface syntax. Parsing a strict TypeScript
   subset with `oxc_parser` (<2 ms) and type-checking with `tsgo`/`tsc` reuses
   IDE/LSP support, `deno fmt`, LLM pretraining fluency, and existing test
   tooling while still forbidding the dynamic JavaScript semantics that force
   SES and runtime forensics.
2. **Execute verified SSA IR in a zero-`unsafe` safe-Rust bytecode VM, not
   Wasmtime/Cranelift.** Pattern logic is 0.07%–2.8% of CPU once DBSP joins,
   binary scans, BLAKE3, and CFC run natively in Rust. Wasmtime + Cranelift
   adds ~350k–500k+ LOC to the enclave TCB, carries recurring JIT
   miscompilation sandbox-escape CVEs, adds 30–150 ms of cold AOT compile
   latency, fights opaque handles and descriptor-indexed `load_field` opcodes
   over flat linear memory, and forces 10–30 separate `.wasm` instantiations on
   a single `Home` or `Loom` screen. A **~2k–3k LOC zero-`unsafe` safe-Rust SSA
   bytecode VM** instantiates in ~100 ns, operates natively on opaque
   `Ref` handles, borrowed slices, and `u32` label registers, guarantees
   bit-for-bit cross-architecture determinism (including canonical `f64` NaNs),
   and compiles once into **one shared cached browser `.wasm`** that loads
   2–15 KB IR blobs in microseconds. (Native Cranelift compilation can remain
   an optional non-enclave tier if a compute-heavy workload ever demands it.)

### The language boundary: excluded dynamic JS vs. supported constructs

The CFC specification (`cfc/08-09-runtime-label-propagation.md` §8.9.1.2)
establishes that code running in a **runtime-owned non-interfering IR with
explicit inputs and no shared mutable heap** gets exact per-element provenance
by construction.

**Excluded dynamic JavaScript semantics:**
- **Shared mutable aliasing and opaque closures:** multiple mutable references
  to nested containers, or closures capturing mutable state across calls.
- **Dynamic reflection and untyped escape hatches:** `any`, `as unknown as`,
  dynamic property lookup on typed structs (`obj[k]`), prototype chains,
  `Proxy`, `Reflect`, `eval`/`Function`, getters/setters, monkey-patching.
- **Ambient host authority and covert channels:** `Date.now()`, `Math.random()`,
  timers, `Promise`/microtask racing, `SharedArrayBuffer`, ambient `fetch`/DOM.
- **Imperative cross-collection scans:** opaque `for` loops reading arbitrary
  external cells that defeat incremental maintenance.
- **Arbitrary npm dependency trees inside the pattern TCB:** bespoke
  visualizations, editors, and games stay in `cf-iframe` behind an explicit
  `IframeChannel` (Pillar 4).

**Supported constructs (strict TS subset with typed builders):**

| Construct | What Authors / Agents Write | Compilation and Runtime Property |
| --- | --- | --- |
| **Types** | Primitives (`bool`, `i64`, `i128`, `f64` with canonical NaN — disallowed in unordered incremental `SUM`/`AVG` because float addition is non-associative across batching/deletion orders like `1e16, -1e16, 1`; incremental sums use exact `i64`/`i128`/`Decimal`), structs, `closed` and `open` discriminated unions, value-typed `List<T>` and sorted `Map<K, V>`, unified opaque `Ref<T>` (same-space and cross-space), `Opaque<T>`, `ActionRef<E>`, `ComponentRef`, `JsonValue` ADT (for open external payloads), `CrdtText` (op-log sidecar), and CFC qualifiers. | Descriptor-indexed `load_field(row, field_id)` opcodes; zero JSON Schema walking on hot storage/view paths; reproducible deterministic reductions. |
| **Pure logic (`fn`, expressions)** | Arithmetic, booleans, strings, exhaustive `match`/`switch` (`open enum` requires a CFC-preserving wildcard arm), `if`/`else`, value-semantic `let` bindings (no shared mutable aliasing), pure helpers, fuel-metered local loops (`map`/`filter`/`fold`). | Compiles to verified SSA IR with explicit `pc_push`/`pc_pop` instructions; executes in zero-`unsafe` bytecode VM. |
| **Pinned deterministic builtins** | Content-addressed pure-IR/Wasm stdlib modules (`stdlib_ir_cid`) for Markdown/JSON/CSV parsers (errors inherit input taint; `schemaSanitize` obeys §8.10.5), calendar/TZ math against W1-coarsened `tx.clock`, CRDT ops; plus native pinned `is_rgi_emoji(s)` (~15 KB trie — Rust `regex` lacks `\p{RGI_Emoji}`), WHATWG `parse_url(s)`, linear-time `regex` (Unicode version pinned in `execution_profile_cid`), and CFC/ACL introspection (`current_principal`, `attested_authors`, `space_of`, `space_access`, `space_access_of`, `space_deleted`, `grant_space_access`, each automatically tainting `pc` per Invariant 12). | Bit-for-bit deterministic replay across years and architectures; zero ReDoS; locale/`Intl` formatting stays strictly client-side outside verifiable digests. |
| **Relational views (`view`)** | Explicit scoped capabilities (`TableCap`, `AspectCap`, `EdgeCap`, `TraitViewCap`), `from`, `join`, `leftJoin`, `with`, `where`, `groupBy`, `aggregate` (default `fail` per §8.17), `clearedAggregate` (explicit opt-in `skip` + audit), `orderBy` + keyset `limit`, `union`, `distinct`, `collect_ordered_distinct`, `OrderedList` (fractional keys). | Compiles to demand-driven DBSP with Tier-1 shared indexes and Tier-2 per-principal clearance. |
| **State transitions (`action`, `trigger`)** | Explicit typed inputs, explicit `reads`/`writes` capability sets, deterministic mutations, `tryEmit(action_ref, event)` (handling deleted/revoked target spaces gracefully), `SpaceSpawn` capability (atomic space creation + dynamic ACL grant map + root pattern binding), and post-commit outbox emissions (`llm`, `fetch`, `llmDialog`/`generateObject`, cross-space transport). | Atomic WAL delta; dynamic verification over pre-diff attempted writes (§8.10.2.1); zero ambient I/O. |
| **UI (`ui`)** | Static HTML/component skeletons, reactive slots (`{expr}`, `@if`, `@for`, `@virtualFor`), two-way component bindings, style-slot bindings, local pure UI partials, `<RenderSlot>` / `<DynamicRender variant="full|chip|tile">`, viewer-scoped `viewerCap("#profile")`, `<TrustedSurface>`, and `<IframeChannel>`. | Compiles to hybrid client DOM bridge + `O(1)` TCB display/remote-load/text-integrity gates. |

### Static capability checking + IR-instrumented dynamic `u32` IFC (avoiding Jif collapse)

Real multiplayer patterns (`FabriChat`, `Loom`, `cfc-row-label-records`,
`cfc-exchange-rules`) routinely touch `AuthoredByCurrentUser`, cross-space
`Ref`s, `Space(X)` ACLs, row-derived regex labels, and depth-3 `TransformedBy`
input witnesses — which cause full Jif/FlowCaml static IFC type systems to
collapse virally into `DynLabel` while inflicting label-polymorphism errors on
agents.

Instead, IFC enforcement splits cleanly at the seam where each technique excels:

- **Statically checked at compile/verify time (zero label-polymorphism
  burden):**
  - Scoped capability reachability (`TableCap`/`AspectCap`/`EdgeCap`/`ActionRef`,
    `readonly`/`writeonly` per field).
  - Syntactic `Opaque<T>` pass-through (moving a handle without inspecting its
    payload; `pc_conf` still joins into the forwarded `link_label` on
    conditional selection per §8.2.3/§8.13.4, and boundary-bound `provenance`
    atoms strip when leaving their originating boundary).
  - Coarse static sink firewalls (rejecting statically known `prompt-influence`
    types at high-integrity routing parameters before running anything).
  - Bidirectional contract compatibility and declared-label monotonicity checks
    at upgrade time.
- **Dynamically tracked per SSA register in the bytecode VM (complete CFC
  Layer 1–3 soundness):**
  - Every SSA register carries a lightweight `(conf_id: ConfClassId, integ_ref)`
    sidecar, and the compiler emits explicit `pc_push(cond)` / `pc_pop()`
    instructions around branches and early returns, tracking **both** `pc_conf`
    (CNF join) and `pc_integ` (plain witness intersection per §3.8.4).
  - Enforces **Robust Declassification (Invariant 7)** (`pc_integ` must satisfy
    policy thresholds; ambient `pc_integ` never auto-injects into value
    integrity) and **Transparent Endorsement (Invariant 8)** (endorsements fail
    if `pc_conf` exceeds endorser clearance).
  - Conforming fast-path skip (§18.6.1) triggers **only** when dynamically
    verified over the **entire transaction** (all consumed and carried labels,
    target row/aspect state, and applicable schema IFC flags — never a single
    `label_id == 0` check alone).
  - **Spec correspondence & flow-narrowing proof obligations
    ([cfc-spec-correspondence.md](../development/cfc-spec-correspondence.md)):**
    Interning and precompiled checks are conforming implementation experiments.
    Any narrower-than-default flow attribution under §8.9.1.2 still requires the
    executing host to sit in the acting user's trust closure, record runtime
    observations and trigger reads, check pre-diff **attempted writes**
    (including no-op writes and effects with no local delta, §8.10.1–§8.10.2.1),
    and fall back conservatively whenever predicted and observed flows diverge
    (or when the acting user does not trust the precision provider). Any
    proof-only profile departing from §8.9.1.2 requires a specs ruling with proof
    obligations before claiming equivalence. Mandatory narrowing conformance
    tests: first write to a policy-bearing field, no-op attempted write,
    unresolved reference, user distrusting the precision provider, and an effect
    with zero local state change.
  - Because interned joins hit cache in ~5 ns (and unlabeled checks take ~0.3 ns),
    10,000 VM ops add ~10–50 µs with zero static IFC annotation burden.

### First-class TCB LLM / Agent service (`llmDialog` and `schemaSanitizePromptInjection`)

Flagship agent patterns (such as `cfc-agent-prompt-injection-demo` and
`deep-research`) require multi-turn tool-calling loops and runtime LLM-authored
schemas (`subAgent({ prompt, resultSchema })` with
`schemaSanitizePromptInjection: true`). Rather than pretending a bare `emit
llm` suffices or re-introducing JSON Schema walking onto hot storage paths:

- `llmDialog` and `generateObject` live as a **dedicated TCB runtime service**
  that exports tool parameter schemas directly from Aspect Field Descriptors,
  runs `schemaSanitizePromptInjection` (§8.10.5: narrow typed fields declassify
  safely while open strings return as opaque pass-through handles, never
  clearing `PROMPT_INFLUENCE`), supports `cancel_outbox(token)`, and streams
  tokens directly to the authorized viewer's `<cf-chat>` UI without waking
  untrusted pattern reactivity (preserving smooth streaming UX with zero timing
  channel to pattern code).

---

## Pillar 2: Single-WAL binary ECS store and split interned CFC engine

### ECS aspects replacing document-per-cell JSON

Instead of storing every item and every `.map()` result as an independent
multi-document sub-piece with 57 KB of JSON metadata (~26 MB/topic in RAM),
state is modeled as an **Entity-Component-System (ECS) relational store**:

- **Entities** are unguessable 128-bit capability IDs (CFC §17).
- **Aspects (tables)** are typed, descriptor-indexed binary tables keyed by
  scoped capability and entity/composite key, stored materialized as **slotted
  row records** on disk (fixed columns first, varlen directory second) with hot
  Tier-1 DBSP tables projected into true in-memory SoA/columnar chunks.
- **Unified `Ref<T>`** replaces separate `EntityHandle` vs. `Ref` types in
  `Fabric-TS`. Internally, a cross-space reference packs
  `(space_idx: u32, aspect_idx: u32, entity_id: u128, link_label: u32)`
  (28 bytes, 32 bytes aligned; same-space references compact to 20 bytes in
  storage), preserving CFC's "carry the reference, not the bytes" invariant.
  Wire and cryptographic commitments always translate local `u32` dictionary
  indices to canonical `(SpaceDid, AspectCid, entity_id, LabelHash)` or
  per-session remapped opaque tokens — never leaking raw node-local `u32` IDs.

### Storage engine changes (vs. `memory/v2`)

Replacing `memory/v2`'s SQLite JSON-patch engine changes six core storage
properties — specifically designed to avoid multi-store split-brain, CoW
snapshot page-pinning bloat, and non-canonical B-tree hashing:

1. **Single atomic BLAKE3 MMR WAL + asynchronously flushed materialized store.**
   Today, `head` stores only a pointer requiring up to 9 JSON Patch replays per
   read, while every commit writes four SQLite tables. Conversely, writing
   synchronously to three separate stores (CoW B-tree + MMR log + CAS
   `labelBindings`) risks crash split-brain (violating CFC §17.3) and costs 4–5
   `fsync`s per commit. Instead:
   - **Stage immutable CAS payload bytes** (`blobStore[h]`, unreadable without
     a binding per CFC §17.4) *before* commit.
   - **Commit one atomic record to the BLAKE3 MMR WAL** (1 `fdatasync` per
     group-commit batch) containing `{ canonical_deltas, new_dict_entries,
     new_cas_label_bindings, staged_outbox_intents, metadata }`.
   - **Materialize into a recoverable write-buffered B-tree / LSM store**
     (carrying an `applied_seq` header, flushed in batches every 50–100 ms to
     cut CoW write amplification by ~50×–100×). On crash recovery, replay
     `applied_seq..mmr_head_seq`.
   - **Enclave storage security:** Plaintext `mmap` leaks confidential data to a
     malicious host and lacks sector integrity. In enclave mode, pages are
     **AEAD-encrypted bound to `(space_did, page_id, generation)` with
     hash-chained page pointers verified into an enclave-RAM LRU cache** (never
     raw host `mmap`).
   - **Per-segment Aspect posting index, history floor, & never-truncated
     Governance sub-log:** Each MMR segment footer stores
     `aspect_id -> [(seq, offset, len)]` so dormant view catch-up reads only
     Aspect X's commits (never scanning unrelated commits). Each space defines
     an explicit local **`history_floor_seq`**; segments older than
     `history_floor_seq` archive to external cold object storage (MMR roots
     authenticate supplied archive bytes — they cannot regenerate discarded
     intents, CRDT ops, descriptors, or execution profiles, so forks or full
     replays prior to `history_floor_seq` require fetching archived segments).
     A tiny never-truncated **Governance & Metadata sub-log** retains genesis,
     ACLs, delegations, policies, `creator` records, and Field Descriptors
     forever so genesis ACL verification
     (`verifiable-execution/05-log-and-authorization.md` §9.5) stays local.
2. **Incremental `BLAKE3-LtHash` state/label commitments + async Merkle
   checkpoints.** Plain `redb`/LMDB B-trees are not authenticated Merkle trees,
   and synchronous dual JMT/SMT updates blow sub-millisecond commit budgets.
   Each space maintains a fixed ~2 KB incremental homomorphic **BLAKE3-LtHash**
   accumulator over canonical `(key, canonical_row_hash, canonical_label_hash)`
   (`O(|Δ|)` update in ~1 µs, independent of `descriptor_id` compaction or local
   `u32` interning order) and builds an asynchronous whole-space JMT/SMT
   checkpoint every `K` commits for light-client inclusion proofs (matching
   `verifiable-execution/07-extensions-and-appendices.md` §15).
3. **No long-lived CoW B-tree snapshot pinning.** Pinning CoW B-tree pages for
   minutes/days halts page reclamation and causes multi-GB bloat under write
   storms. Instead:
   - Short-window point-in-time reads use a **bounded in-memory undo-delta
     ring** (reconstructing only the requested row at `seq`, never pinning disk
     pages).
   - Branching uses **delta-overlay branches** (`branch_deltas + fork_seq`,
     matching `memory-v2/06-branching.md` §6.2).
   - Long-term point-in-time restore reconstructs asynchronously from periodic
     cold snapshots + MMR replay.
4. **Native secondary indexes with inline clearance labels.** Secondary index
   leaf entries (e.g., `Cites.by_dst`, `Topics.by_last_activity`, and
   `TraitViewCap` keyed as `(entity_handle, aspect_id) -> shape_label`) embed
   `(shape_label, key_col_label)` so scans enforce Invariant 14 without random
   primary-table lookups or read-modify-write `SmallVec` contention.
5. **`CrdtText` as an op-log sidecar (not an inline row blob).** Storing a
   50k-edit CRDT rope inline rewrites ~1 MB per keystroke. `CrdtText` stores as
   an append-only op-log sidecar Aspect `(entity_id, field_id, op_seq) -> op`
   (compacted periodically to CAS) with in-memory materialized text + **stable
   anchors** (preserving external annotations across concurrent edits per
   `memory-v2/07-op-views-and-annotations.md` §7.4). Each `CrdtText` field
   enforces uniform column confidentiality (private suggestions attach as
   anchored separate Aspect rows per CFC §14.4.8.5) while tracking per-span
   integrity runs (`AuthoredBy`, `Caveat`) that materialize into whole-field
   `IntegritySummary` + `TransformedBy` (§14.4.8.3–§14.4.8.4).
6. **Clean scope separation (`space` / `user` / `session` / `ephemeral`) +
   delta client cache (`PERF-1`).**
   - `space` scope lives in the space's Aspect tables + MMR WAL.
   - `user` scope lives in a partitioned per-user keyspace prefix (or Home Space
     Aspect via `Ref`).
   - `session` scope persists asynchronously in **tab-scoped client storage
     (`sessionStorage` / OPFS)** with full `LabelId` tracking in client Wasm —
     zero server head-row writes while preserving F5 reload durability
     (`server-side-execution/scopes.md` §3) and preventing CFC taint laundering
     when durable fields copy into session drafts. Pending server-addressed
     session effects (such as cross-piece navigation targeting an originating
     tab per `scopes.md` L289–315) route via an ephemeral live `session_id`
     mailbox rather than writing durable head rows.
   - `ephemeral` scope (hover, scroll, transient flags) stays in volatile RAM.
   - Clients cache materialized views locally tagged with
     `(view_instance_id, params, principal, last_seq, policy_frontier)` and
     resync only binary deltas on reconnect. Honestly: previously delivered
     bytes cannot be cryptographically recalled from an offline device, so an
     honest client awaits fresh clearance before redisplaying a cached view
     after reconnect or principal switch.

### Validating ECS aspects on backlinks, membership sets, and annotations

Two core collaboration patterns that arrays and single-document pieces model
poorly become native primitives under ECS Aspects + DBSP:

#### 1. Backlinks and membership-statement sets (vs. arrays)

Storing a board's items in a parent array (`board.topics: Topic[]`) creates one
contended parent document, requires write authority on the parent, forces `O(N)`
array re-walks on append, and makes backlinks require full-board scans.

Instead, **membership and citations are independent statement aspects** using
unified opaque `Ref` keys, with **explicit issuer/authority semantics**:

```text
// Authoritative board membership: governed by board writeAuthorizedBy / ACL
aspect InBoard {
  key board: Ref<Board>;
  key topic: Ref<Topic>;
  topic_number: u64; // allocated atomically by the space's serializable action actor
  added_by: Principal;
  added_at: TimestampNs;
  index by_topic(topic);
}

// Multi-issuer citations / personal bookmarks: issuer-scoped key so independent
// issuers can add or retract statements about the same (src, dst) without overwriting each other
aspect Cites {
  key src: Ref<Entity>;
  key dst: Ref<Entity>;
  key issuer: Principal;
  excerpt?: string;
  index by_dst(dst);
}
```

- **Disjoint keys AND serializable shared allocators:** Alice adding Topic A
  and Bob adding Topic B write disjoint `InBoard` keys `(board, A)` and
  `(board, B)`. When a board also allocates a shared monotonic `topic_number`
  (`top/42`), the space's single serializable action actor assigns distinct
  numbers atomically with zero OCC retry loops — and Phase 0 benchmarks both
  concurrent topic creates and concurrent edits to the same topic.
- **Independent authorship and per-edge CFC labels:** Authoritative board
  membership (`InBoard`) enforces the board's write guard, while multi-issuer
  relations (`Cites`, personal bookmarks) key by `(src, dst, issuer)` (or an
  explicit ownership/merge rule) so independent issuers can add or retract
  edges with their own CFC labels without needing write authority on the target
  or clobbering another issuer's statement.
- **Concrete CFC §8.17 truth table (1 public edge + 1 private Alice edge):**

| Operation & Mode | Alice Receives | Bob Receives | Output Label Carried | Audited Release? |
| --- | --- | --- | --- | --- |
| Ordinary `count` (`readMode: fail`, default) | `2` | **Refusal** (withheld; never silently returns `1`) | `Public ⊔ Confidential(Alice)` (CNF join + hereditary meet) | No |
| Common-audience `count` (§8.17.4 — all contributors readable by board audience) | `2` | `2` | `Space(Board)` (common alternative) | No (no existence release needed) |
| Explicit `clearedCount` (`readMode: skip(PolicyRef)`) | `2` | `1` | Alice: `Public ⊔ Confidential(Alice)`; Bob: `Public` | **Yes** — container policy permission + audit log entry |

#### 2. Annotations (writing separately, reading combined)

A connector writes a high-integrity `Email` aspect (`ConnectorObserved`), an AI
triage agent writes `TriageAnnotation` (`Caveat(prompt-influence)`), and a
household member writes `NoteAnnotation` (`Space(Household)`).

- **Writing separately:** Each annotation lives in its own Aspect collection
  keyed by `(target: Ref<Entity>)` (1:1) or
  `(target: Ref<Entity>, annot_id: AnnotationId)` (1:N), optionally in a
  different space. The AI agent never needs write authority on `Email`, and
  `Email`'s integrity is never contaminated at storage time by
  `prompt-influence`.
- **Reading combined ergonomically (over explicit scoped capabilities):**
  `Fabric-TS` provides aspect composition (`with`) over explicitly passed
  collection capabilities (`TableCap`, `AspectCap`, `EdgeCap`), compiling to
  DBSP joins with Tier-2 clearance-safe `LeftJoin` fallback (so a private
  `TriageAnnotation` from Alice never makes public `Email E` vanish for Bob):

```text
view InboxItem(
  emails: TableCap<Email>,
  triage_cap: AspectCap<TriageAnnotation>,
  notes_cap: AspectCap<NoteAnnotation>,
  cites_cap: EdgeCap<Cites>,
) readMode skip(InboxReadClearancePolicy) =
  from e in emails
  with triage?: triage_cap[e.ref]
  with notes: notes_cap[e.ref]
  with backlinks: cites_cap.by_dst[e.ref]
  select {
    ref: e.ref,
    subject: e.subject,          // keeps Email's ConfClassId + target IntegId
    priority: triage?.priority,  // keeps Triage's ConfClassId + prompt-influence
    notes,                       // each note keeps its own clearance & labels
    backlinkCount: clearedCount(backlinks),
  };
```

- **Field-level CFC separation:** Combining aspects keeps per-source column
  labels separate (including separating target-own integrity from link-carried
  integrity for §18.4 text-integrity rendering), so displaying an AI priority
  badge next to an email never taints the email's sender or routing fields.
- **Open-ended discovery ("show all annotations on entity E"):** Aspects
  implementing a shared **Trait Aspect** (e.g., `EntityBadge`) register into a
  scoped `badges: TraitViewCap<EntityBadge>` backed by the clearance-gated
  composite index `(entity_ref, aspect_id, adapter_cid) -> shape_label` and
  sorted canonically by `(adapter_cid, entity_ref)` after Tier-2 clearance.

### Split interned Layer-1 and Layer-2 CFC engine

A single unified `LabelId` packing confidentiality *and* high-cardinality
per-row integrity/provenance atoms (`ExternalIngest{valueDigest}`,
`Origin{fetchedAt}`, `Expires(now + ttl)`, `TransformedBy{inputs}`,
`CaveatScreened{valueRef}`) would explode `distinct_labels` to `N`, leak
memory in append-only tables, and break Tier-2 bucketing.

Instead, the CFC engine splits **low-cardinality policy classes** from
**epoch-GC'd per-row provenance/integrity records**, while preserving all CFC
§8.12.8 storage components cleanly:

```rust
// Low-cardinality structural confidentiality equivalence class (used for DBSP bucketing):
struct ConfClassEntry {
  clauses: SmallVec<[ClauseId; 4]>, // Syntactically deduplicated CNF (NO pre-exchange Expires absorption!)
  min_expires_ts: i64,              // Coarse quantized expiry bucket (fail-closed rounded down; i64::MAX if none)
  flags: u16,                       // HAS_EXPIRES, HAS_MODULE_POLICY, HAS_SINGLE_USE_GRANT, HAS_VALUE_REF_GUARD
  canonical_hash: [u8; 32],
}

// Per-row / epoch-GC'd integrity + provenance record (reclaimed on row overwrite/delete):
struct IntegRecord {
  hereditary: SmallVec<[AtomId; 2]>,     // Sorted; includes IntegritySummary ONLY when basis != "surviving-content"
  non_hereditary: SmallVec<[AtomId; 2]>, // value-bound + provenance atoms (exact per-atom class)
  value_ref_bindings: SmallVec<[ValueRefBinding; 1]>,
  canonical_hash: [u8; 32],
}

// Per-row / per-column CFC component state (§8.12.8 — separate from schema declared_write_floor!):
struct RowCfcHeader {
  declared_conf_claim: ConfClassId, // Monotone ratchet (declared integrity claims are remove-only, separate from write floors!)
  derived_conf: ConfClassId,        // Replaced on value overwrite
  frozen_shape: ConfClassId,        // Freeze-at-creation (joined with container iterate/wildcard templates on read!)
  link_carried_opt: ConfClassId,    // Separate §8.12.8 link_carried component when row holds a Ref
  integ_record_ref: IntegArenaRef,  // Epoch-GC'd per-row integrity + scoped endorsements
}
```

Key soundness and scaling invariants of the split engine:
- **Factoring high-cardinality metadata out of `ConfClassId`:** `Origin`'s
  policy-matching tuple `(scheme, host, tls_pin)` sits in `ConfClassId` while
  per-fetch `(uri_path, fetchedAt)` stays in row provenance (unless an active
  policy rule predicates on path/time); `Expires(ts)` quantizes fail-closed
  downward into coarse retention buckets (e.g., 1–5 min) for bucketing while
  preserving exact `expires_ts` for boundary checks.
- **No `u64` hereditary bitmask overflow:** Partitioning `IntegRecord` into
  sorted `hereditary` and `non_hereditary` slices at intern time (evaluating
  `IntegritySummary.basis` per §15.1.1) handles arbitrary parameterized atoms
  with exact `O(|H1| + |H2|)` sorted `u32` intersection.
- **No pre-exchange semantic `Expires` absorption:** Syntactic clause dedup runs
  at intern time; subset absorption runs *only* after exchange-rule fixpoint so
  selective drop-rules and `inspectConfLabel` match §4.4.5/§4.6.4.1 exactly.
- **Cache validity & single-use safety:** Every exchange/clearance cache entry
  keys on `(conf_class_id, principal_epoch, policy_epoch, grant_epoch,
  boundary_context_id, boundary_integ_hash)`, stores
  `valid_until = min(min_expires_ts, trust_valid_until, grant_exp)`, **never
  caches** evaluations touching single-use grants or `valueRef` discharges (which
  re-verify `refer(currentValue) == valueRef` at discharge time per §8.10.5),
  and returns the consulted-grant CID/absent-marker witness vector for commit
  digests.
- **Expiration Cascade (§8.12.6):** A per-space min-heap **Expiration
  Scheduler** indexed by `expires_ts` emits DBSP `-1` retraction deltas and
  invalidates expired `ConfClassId`s on wall-clock ticks (quantized to the ≥1 s
  timing grid).
- **Invariant 12 & Invariant 15:** Cross-space label persistence applies
  §4.6.4.1's `public` / `commitment` (`{ digestOf }`) / opaque back-`reference`
  transform; client wire streams remap `ConfClassId`s to per-viewer opaque
  session-local IDs; and a CAS-pinned `policy_manifests` table enforces
  home-clause-only rewriting (`isHomeClause`, §4.4.5). Portable CFC artifact
  digests (`PolicyArtifactManifestV1`, `ExternalIngest.valueDigest`) retain
  spec-mandated JCS/SHA-256 unless/until a formal CFC spec amendment adopts
  domain-separated BLAKE3.

---

## Pillar 3: Demand-driven DBSP incremental views with clearance-safe bucketing

Every `view` compiles into a **DBSP / Z-set incremental dataflow graph** whose
tuples carry **structured column/path label maps** (preserving Principle 5
per-column separation, nested list/map path labels, optional field presence,
and post-parent membership creation per CFC §8.5 and §8.12.8) plus frozen
`shape_label`. Note on complexity: per DBSP theory, incremental step work is
**`O(|Δ_in| + |Δ_out|)`** — not universally `O(|Δ_in|)` — because one
high-degree hub key can match 10,000 rows (`|Δ_out| = 10,000`) and one ACL role
change can fan out across many groups, windows, and subscribers.

`Tuple = (weight: i32, key: KeyBytes, row: RowBytes, path_labels: StructuredLabelMap, shape_label: ConfClassId)`

### Operator commutativity, physical plans, and label rules

A clearance filter does **not** commute with non-monotone operators (`leftJoin`,
`orderBy + limit`, `distinct`). Every operator declares its logical order,
Tier-1 shared state, Tier-2 per-viewer work, and exact label propagation across
payload, membership, order, and multiplicity:

| Operator | Commutes with Clearance? | Tier-1 Shared Physical State | Tier-2 Per-Viewer Work | Label Propagation (Payload / Membership / Order / Multiplicity) |
| --- | --- | --- | --- | --- |
| `filter(p)` / `map(f)` | Yes | Stateless (Tier 0) | Per-row clearance check (`fail` or `skip`) | Payload joins `f`'s input labels; `shape_label` + container `iterate` join `p`'s predicate labels + view params `S`. |
| `inner join(A, B)` | Yes | Pruned B-tree/hash traces on join key | Filter emitted pairs by `A.conf ⊔ B.conf` | Column labels stay separated by source; `shape_label` joins `A.shape ⊔ B.shape ⊔ A.key ⊔ B.key`. |
| `leftJoin(A, B)` | **No** (private `B` would suppress `(A, None)`) | Separate indexed traces for `A` and `B` | Match cleared `B` per viewer; emit `(A, None)` when cleared `B` is empty | `A` columns keep `A` labels; `B` columns keep `B` labels (or `A.shape` when `None` under `skip` policy). |
| `aggregate` (`fail` default) | **No** (unless §8.17.4 common-alternative) | Accumulators by `(group_key, ConfClassId)` (spills >64) | Refuse if any non-empty bucket is uncleared; else fold + carry `⊔ L_b` | Value carries `⊔_{b ∈ all} L_b` (CNF join + hereditary meet); multiplicity/membership inherit group's `shape_label`. |
| `clearedAggregate` (`skip` opt-in, audited) | Only over exact `i64`/`i128`/`Decimal` Abelian ops (`COUNT`/`SUM`) | Accumulators by `(group_key, ConfClassId)` (spills >64) | Fold cleared buckets, suppress zero-weight empty groups, attach `⊔_{b ∈ cleared} L_b` | Value carries `⊔_{b ∈ cleared} L_b`; existence of withheld buckets gated by container release policy + audit log. |
| `orderBy + keyset limit` (Top-K) | **No** (private rows would evict public Top-K) | Full sorted index per sort key + **deterministic internal tie-breaker `(created_seq, op_index)`** (survives restart/migration without exposing raw capability IDs) | Stateful per-viewer keyset cursor (`O(K)` state) scanning cleared rows | Order/position taint joins sort-key labels across compared cleared rows; `OFFSET` disallowed. |
| `distinct` / `COUNT(DISTINCT)` | **No** (private duplicate would suppress public row) | Indexed `(val, ConfClassId)` multiset | Deduplicate over cleared tuples per viewer (or clearance equivalence class) | Output carries join of cleared witnesses; multiplicity collapsed only within cleared set. |

### Soundness rules for Tier-1 shared work vs. Tier-2 per-principal clearance

To share work across connected users without violating CFC Invariant 14 or
§8.17:

```mermaid
flowchart LR
    Delta["Commit Delta (+1 row, ConfClassId=42)"]
    T1["Tier 1: Space-Wide Monotone IVM (Run ONCE per space)"]
    Bucket["Pre-Aggregated by (group_key, ConfClassId) — Adaptive Spill >64 Buckets"]
    ACL["Reactive ACL, Grants, and Expiration Scheduler"]

    Alice["Tier 2: Alice Clearance (fail default / explicit skip + LeftJoin/Top-K/distinct)"]
    Bob["Tier 2: Bob Clearance (fail default / explicit skip + LeftJoin/Top-K/distinct)"]

    Delta --> T1 --> Bucket
    Bucket --> Alice
    Bucket --> Bob
    ACL --> Alice
    ACL --> Bob
```

1. **Explicit `readMode: fail | skip(policyRef)` (§8.17.1–§8.17.2):**
   - `fail` is the **mandatory default** on every `view` and `aggregate`: if any
     contributing Tier-1 bucket is uncleared for the viewer, the read fails
     closed (or yields the whole-set CNF join under §8.17.4 common-alternative).
   - Filter-before-aggregate (`clearedAggregate` / `clearedCount`) is a
     **distinct opt-in operator** requiring container policy permission and
     audit logging, and **attaches `⊔_{b ∈ cleared} L_b`** (CNF join +
     hereditary integrity meet) to its output value so cleared aggregates are
     never laundered to public.
2. **Non-monotone operators NEVER collapse across mixed labels in Tier 1:**
   - **`LeftJoin`:** Tier 1 holds separate `(left, right)` indexed traces;
     Tier 2 computes the `None` fallback per viewer so Alice's private
     `TriageAnnotation` never hides public `Email E` from Bob!
   - **`orderBy + keyset limit` (Top-K):** Tier 1 maintains the full sorted
     index (never truncating at `LIMIT 50`, which would let 50 private rows
     evict public rows); Tier 2 maintains a lightweight stateful per-viewer
     keyset cursor (`O(K)` per viewer). (`OFFSET` pagination is rejected in
     favor of keyset cursors.)
   - **`distinct` and `COUNT(DISTINCT)`:** Evaluated over cleared rows in
     Tier 2 (or per active clearance-equivalence class) so private duplicates
     cannot suppress public rows or double-count across buckets.
   - **Rolling time windows (`ts >= now - 30d`) and interval joins** (e.g.,
     schedule collision detection): Modeled explicitly as **Tier-1 stateful
     operators** (time-ordered expiration wheel / bucketed interval index), not
     stateless filters.
   - **Dynamic cross-space `Ref` joins:** Handled by a dedicated **Dynamic
     Foreign-Ref Join Operator** maintaining lease-scoped remote subscriptions
     with explicit `Pending`/`Denied` states and short cross-space ACL lease
     TTLs (failing closed if revocation heartbeats lapse).
   - **Predicate & query-parameter taint:** `where` predicate column labels,
     join-key labels, and parameterized view input labels `S` (§8.17.6 Rule 1)
     all propagate into output `shape_label`, container `iterate`, and emitted
     `Ref.link_label`.
3. **Adaptive bucket spill:** If `distinct_conf_classes` in a Tier-1 group
   exceeds 64, the operator spills automatically from per-`ConfClassId` buckets
   to **per-active-viewer-clearance-mask buckets** (bounded by connected
   session equivalence classes) so pathological label cardinality never degrades
   to `O(N × U)`.

### When derived values are stored (four-tier persistence criteria)

Derived values separate **caching for incremental speed** from **committing to
durable verifiable history**:

1. **Tier 0 — Stateless fused streaming (0 bytes stored, 0 bytes retained):**
   Pure per-row linear operators (`filter` on static predicates, `map`, column
   projection, `union`, Adapter Views, and stateless Tier-2 filters) fuse into
   one bytecode loop with zero intermediate storage.
2. **Tier 1 — Ephemeral operator state & narrow-waist checkpoints (working
   memory / discardable disk cache, NEVER in the MMR log):**
   - Minimal stateful DBSP indexes: pruned join inputs (reusing base-table
     indexes when aligned), 16-byte `(count, sum)` accumulators per
     `(group_key, ConfClassId)`, sorted indexes for Top-K/rolling-window/min/max,
     and narrow-waist fan-in checkpoints (e.g., 100,000 raw rows → 50 summary
     rows) tagged `(pipeline_ir_cid, input_seq_vector)`.
3. **Tier 2 — Durable derived state (Aspect tables + MMR WAL) ONLY under five
   strict semantic criteria:**
   - *Non-deterministic / external-effect outputs (`llm`, `fetch`, `agent`,
     external `clock`)* — commit the effect output once; keep deterministic
     formatting stages below it in Tier 0/1.
   - *Cross-space or external verifiable commitments* (`SignedReceipt` exports
     or egress payloads).
   - *Point-in-time semantic snapshots (freeze-on-write)* — locked by an action
     (invoices, signed approvals, CFC §8.9.4 point-in-time endorsements).
   - *Stable entity identity minting* (connector ingestion / entity resolution
     anchoring annotations and `Ref`s).
   - *Heavy irreversible reductions* (OCR, embeddings) kept as disk checkpoints
     and committed to the MMR log only when criteria 1–4 also require it.
4. **Tier 3 — Idle space eviction (0 RAM when parked):**
   Narrow-waist Tier-1 checkpoints flush to a discardable encrypted cache file
   and drop RAM (releasing enclave pages). On wake, reloading base pages +
   narrow-waist cache + replaying `(checkpoint_seq, head_seq]` restores live
   state rapidly.

**Worked multi-source pipeline example (Household Command Center — 5 sources,
67,500 base rows):**
- *Base sources* (50k emails, 5k calendar events, 2k texts, 10k transactions,
  500 PDFs): **Tier 2** durable base Aspects.
- *Stage 1* (30-day rolling expiration wheel + normalize + Adapter Views →
  1,200 rows): **Tier 1** compact time-wheel index (~30 KB) + **Tier 0** fused
  normalization stream.
- *Stage 2* (bucketed time-interval + entity join + GroupBy topic → 40
  `ConfClassId`-bucketed accumulators): **Tier 1** ephemeral DBSP cache (~80 KB
  pruned index + ~2 KB accumulators; never in MMR log).
- *Stage 3* (LLM collision detection & action plan → 6 items): **Tier 2**
  durable Aspect + MMR WAL (non-deterministic + `prompt-influence`).
- *Stage 4* (per-parent Alice/Bob clearance + keyset ranking) & *Stage 5* (DOM
  slots): **Tier 2 cursor** / client-only.

### Demand-driven execution and autonomous triggers

Downstream execution runs strictly when demanded across three explicit classes:

1. **Live interactive demand (refcounted static DAG + keyed push-down + LRU
   grace):**
   - Views are dormant (`refcount == 0`) by default. Subscribing walks backward
     along static DAG edges (and dynamic foreign-ref subscriptions where
     present) to bump `refcount`.
   - **Parameterized key push-down (Magic Sets) with cardinality promotion:**
     Opening `TopicDetail(topic_42)` pushes `topic_42` into `active_keys`
     (hydrating secondary-join keys atomically from the B-tree under the same
     `seq`). When `|active_keys| > 0.2 × |Table|`, the operator promotes
     automatically to shared full-table Tier-1 maintenance.
   - **Memory-bounded LRU grace cache (no zero-grace thrashing):** Dropping to
     `refcount == 0` parks the operator in a warm LRU cache rather than tearing
     it down immediately, preventing navigation Back/Forward hydration storms
     ([demand grace decision](../history/development/performance/2026-09-10-demand-grace-decision.md)).
2. **Dormant / on-demand pull (full freshness frontier + Aspect-indexed
   catch-up):**
   - Each Aspect tracks `(last_modified_seq, mutation_count)` per
     `ConfClassId` bucket (avoiding cross-principal timing leakage from private
     writes).
   - **Time, time zone, and remote freshness (Lunch Poll midnight rollover):**
     Comparing only local `aspect.last_modified_seq` is unsound when a view
     depends on wall-clock day boundaries, viewer time zone (e.g., Lunch Poll's
     "today" votes rolling from 2 to 0 at midnight with zero commits, with two
     viewers in different time zones seeing different sets), `Expires(t)`, or
     remote ACL revocations with no local write. Every parameterized view
     frontier therefore tracks
     `(bound_cap_seqs, remote_frontiers, policy_epoch, viewer_tz_bucket, valid_until_ts)`.
   - Only when `now < valid_until_ts` AND all local, remote, and policy
     frontiers match does the view skip in ~10 ns. Otherwise it computes
     `delta_count = current_mutation_count - frontier_mutation_count` in `O(1)`:
     if smaller than the base table and within `history_floor_seq`, it reads
     **only that Aspect's entries via the MMR segment posting index** in
     `O(|Δ_aspect|)` and runs one coalesced DBSP catch-up step; else it runs a
     fresh binary scan.
3. **Autonomous headless triggers ("while nobody is looking"):**
   - Autonomous work declares an explicit, budgeted `trigger` bound to an
     **explicit installed principal (or attenuated service principal)** whose
     current ACL and trust closure re-verify on every firing (auto-halting on
     revocation — never ambient space-wide clearance), with explicit wake
     semantics (`coalesce final_state` where opposing `+x`/`-x` cancel within
     the window vs. `on_event` where transient edge transitions still owe a
     notification, persisted durably across restarts until processed):

```text
trigger DetectScheduleCollision(
  events: TableCap<CalendarEvent>,
  emails: TableCap<Email>,
  alerts: TableCap<HouseholdAlert>,
) as principal(installed_by)
  on delta(events, emails where e.tag == "school")
  coalesce 5s
  budget_per_ceiling { fuel: 500_000, llm_calls: 1 / 60s }
{
  // Executes only on matching deltas while `installed_by` remains authorized.
}
```

   - **Normative CFC §8.9.2 trigger-read PC taint:** During the coalescing
     window, the runtime queues **all touched trigger-set row/column addresses
     and pre-image label snapshots** (even if `+x`/`-x` later canceled). At
     firing time, it joins `current_effective_label(addr) ⊔ pre_image_label`
     across every coalesced trigger address into `initial_pc_conf` and meets
     integrities into `initial_pc_integ` (checking Robust Declassification
     before any external egress).
   - **Ceiling-partitioned budgets & cycle breakers:** Fuel/rate/LLM budgets
     partition by `(trigger_id, ceiling_class)` so secret firings cannot starve
     public firings (closing the shared-budget covert channel). Cross-space
     trigger messages carry `(causal_root_id, hop_count, visited_space_bloom)`
     with a hard hop ceiling (`max_hops = 8`) plus a per-space commit-rate
     circuit breaker to prevent runaway trigger ping-pong storms.

---

## Pillar 4: Compiled client-side UI, hybrid Lit bridge, and sound `<TrustedSurface>` verification

### Decoupling UI from transactional storage — while supporting ~120 Lit `cf-*` components

1. **Zero VDOM in transactional storage.** The database and MMR log store only
   typed Aspects, references, labels, and intents. UI templates compile to
   compact immutable IR bytecode cached by `template_cid` in browser Cache API.
2. **Hybrid two-path Client DOM Bridge + `@virtualFor`:**
   - *Native HTML fast path:* `importNode(template.content, true)` + flat
     typed-array command buffer (opcodes + UTF-8 string arena) for plain HTML
     elements and scalar slots (`TextSlot`, `AttrSlot`, `ClassSlot`,
     `StyleSlot`).
   - *Lit `cf-*` & rich component path:* The ~120 stateful Lit web components
     (`cf-input`, `cf-form`, `cf-code-editor` hosting CodeMirror 6,
     `cf-markdown`, `cf-custody-seal`) bind synchronously to in-process
     **`SlotBindingHandle<T>`** objects exported by the single shared client
     Wasm VM (preserving `CellController` debounce/IME/local-edit wipe
     protection and `DOM_LIVE_PROPS` semantics with zero worker-IPC latency),
     plus a dedicated incremental `CrdtText` ↔ CodeMirror `ChangeSet` bridge.
   - *Mandatory virtualization (`@virtualFor`) & polymorphic composition
     (`<DynamicRender>`):* `@virtualFor` wires directly to Pillar 3's keyset
     windowed DBSP cursors so a 10,000-Topic board mounts only ~30–50 Shadow DOM
     rows. `<DynamicRender ref={r} variant="full|chip|tile" />` resolves
     heterogeneous third-party UIs via reference-only metadata (`Renderable`
     trait) while propagating enclosing render policies and piece-boundary
     markers (`cf-piece-menu`).
   - *Two-lane flush scheduler:* Synchronous microtask flush for local
     user-gesture and `session` edits (preserving transient user activation for
     `focus()`, `showModal()`, clipboard, and IME caret stability);
     `requestAnimationFrame` coalesced flush for remote server deltas and
     `@virtualFor` scrolling.
3. **Full `CfcTrustedRenderProfile` (§18.4) compliance in the client TCB:**
   - **Sound `O(1)` render cache:** Keyed by `(policy_id, sink_class /* display
     | remote_load | text_integrity(pred_id) */, viewer_epoch, label_id)`
     storing `{ admitted: bool, valid_until_ts: i64 }`. Separates strict
     `remoteLoadPolicyOf(policy)` (`REMOTE_LOAD_PROPS`: `src`, `href`,
     `cf-markdown.content`, `cf-iframe`, remote-loading CSS `style`/`theme`)
     from ordinary display ceilings, runs value-intrinsic exchange rules per
     source Aspect *before* column collapse, checks `now_ts < valid_until_ts`
     with a client-TCB expiration timer wheel, and ties `viewer_epoch` to
     reactive watches over all referenced foreign `(space_did, acl_seq)` and
     `(space_did, policy_digest, manifest_seq)` (§18.4.5).
   - **Strict text-integrity boundaries:** Templates mounted under an active
     `text_integrity_policy_id != 0` forbid uncertified static literals and
     undeclared text-sink props (§18.4.2–§18.4.3), verify `authored-by(subject)`
     strictly against **target-own integrity** (never link-chain integrity), and
     maintain a per-boundary **blocked-slot refcount** (`u32`) propagating
     `"blocked"` status upward to every enclosing `<cf-cfc-authorship>`
     (`boundaryNodeIds` invalidation).
4. **Public-only edge SSR vs. binary cold load for authenticated views:**
   - Edge SSR HTML caching is restricted strictly to **compiler-proved public /
     anonymous views** (`distinct_conf_classes == {0}`, zero `user`/Home-Space/
     `Concept` reads) — avoiding per-user cache explosion, cross-user leakage,
     and Lit Declarative Shadow DOM hydration complexity.
   - Authenticated/personalized views stream **one compressed binary Tier-2
     snapshot frame** over WebTransport/WS and mount ~40 `@virtualFor` rows via
     the cached client VM in <5 ms.
5. **First-class `<IframeChannel>` for `cf-iframe` escape hatches:**
   - Replaces the legacy JSON `CellHandle` bridge with read-only binary Z-set
     deltas over transferable `ArrayBuffer`s + typed `action` intents, gated by
     `remoteLoadPolicyOf(policy)`.
   - Maintains a monotonic `guest_pc_label` over all deltas delivered to the
     iframe instance (enforcing `max_input_label ⊑ min_output_label` on all
     guest intents, bridged SQLite writes, and presence messages), shapes
     `cf-iframe → pattern` messages through W3's 1-Hz token bucket, tears down
     and reloads the browsing context on ACL revocation or tightening exceeding
     the ceiling, and statically forbids `<cf-iframe>` inside `<TrustedSurface>`
     or `<cf-cfc-authorship verifyTextIntegrity>`.

### Sound `<TrustedSurface>` verification (closing `session`, TOCTOU, multi-space, and CSS attacks)

Real trusted surfaces (`TrustedSaveSurface`, `cf-custody-seal`,
`conversation-send`, `ParticipantChip` in FabriChat) combine authoritative
multi-space data with locally typed `UserInput` drafts (`draftTitle`,
`commandInput`), sit inside `session`-gated modals/tabs, and embed inside
untrusted parent patterns.

1. **Visual / CSS isolation against untrusted parent patterns (Adversary 1):**
   - For high-stakes consent (declassification grants, custody seals, external
     sends, admin writes), activating a pattern trigger opens a **client-TCB
     top-layer `<dialog>.showModal()`** mounted outside the pattern's DOM tree
     with closed Shadow DOM, `all: initial`, strict bidi isolation (`<bdi>` +
     control/format character stripping), and `event.isTrusted` verification
     (generalizing `cf-custody-seal.ts`).
   - Lower-stakes inline trusted surfaces enforce client-TCB CSS containment
     (`all: initial` reset boundary), `IntersectionObserver` v2
     (`trackVisibility: true`) dwell checks, and computed-style verification.
2. **Structured input partitioning, multi-space `seq_vector`, and confirmed-only
   rendering:**
   - `<TrustedSurface>` renders **strictly from confirmed server state** (never
     from the client optimistic intent ring, upholding Invariant 13).
   - Security-bearing reachability guards (roles, ACLs, state-machine phases)
     MUST be authoritative server predicates; `session`-scoped tab/modal flags
     are statically barred from security guards.
   - Editable drafts are typed as explicit **`UserInput<T>` slots** carried in
     `TrustedActionIntent`, committed alongside authoritative server fields into
     a **renderer-agnostic canonical `DisclosurePayload`** (identical across web
     templates and native `[VIEWS]` hosts, avoiding browser-vs-server `Intl`
     locale drift):

```text
TrustedActionIntent {
  seq_vector: Map<SpaceDid, Seq>,            // multi-space causal snapshot
  reviewed_row_versions: Vec<(Ref, RowSeq)>, // CAS versions of reviewed inputs
  acl_and_policy_epochs: EpochVector,
  ambient_policy_cid: Hash,                  // §18.4.1 text-integrity boundary
  template_cid: Hash,
  surface_id: SurfaceId,
  surface_key: Ref<Entity>,
  user_input_slots: PackedCanonicalBytes,    // explicit locally typed inputs
  displayed_snapshot_digest: Blake3,         // BLAKE3(DisclosurePayload || user_input_slots)
  gesture_nonce: Uuid128,                    // mandatory single-use receipt (§6.5.1)
  action_id: ActionId,
  action_args: PackedBytes,
  gesture_sig: Sig,                          // session key, or WebAuthn human-presence step-up
}
```

3. **Compare-and-swap review verification at `head` (closing TOCTOU):**
   - Before executing the action, the authoritative server TCB:
     1. Verifies `template_cid` matches `writeAuthorizedBy` / surface policy,
        `gesture_nonce` is unconsumed (recording `intentConsumed` atomically),
        and actor clearance/authority holds at **`head`**.
     2. **CAS-checks `reviewed_row_versions` and `acl_and_policy_epochs` against
        `head`:** failing closed on *any* drift to reviewed inputs, ACLs, or
        policy manifests between review and click (matching
        `docs/specs/cfc-custody-seal.md` and avoiding long-lived CoW snapshot
        pinning during slow human review; a short ~5 s undo-ring lookup
        distinguishes harmless unrelated commits from real reviewed-input
        drift).
     3. Evaluates only the single `<TrustedSurface>` subtree against the
        confirmed state + `user_input_slots` to prove reachability, exact
        `displayed_snapshot_digest` match (binding source labels/provenance as
        well as rendered text — tested specifically with **two differently
        labeled sources rendering the identical string** plus revocation
        between render and commit), and exact `(action_id, action_args)`
        binding (~100–250 µs including Ed25519/WebAuthn signature verification).
4. **Honest trust boundary for WebAuthn:**
   - Server verification proves without trusting the client that neither an
     untrusted pattern nor a compromised client could invoke the action with
     unreachable arguments or bypassed server guards, and commits the full
     witness into the MMR receipt.
   - Hardware-backed **WebAuthn** step-up proves **human presence** (stopping
     silent automated click synthesis by a compromised browser tab), **not**
     compromised-browser WYSIWYG (since WebAuthn authenticators do not render
     arbitrary disclosure text); true compromised-browser WYSIWYG requires an
     OS-trusted or out-of-band confirmation display.

---

## Pillar 5: Binary delta multiplayer, rebaseable client optimism, and multi-node sharding

1. **Named binary view delta streams:** Clients subscribe to named compiled
   views (keyset-windowed) and receive compact binary row deltas over
   WebTransport / WebSocket, shrinking a 217-topic board survey from
   **24.7 MB** to **~40 KB** (~600× less bandwidth).
2. **Typed intent commits + intent-ID reconciliation & rebaseable view-local
   optimistic overlay:**
   - Clients submit signed typed intents with a stable **`intent_id`**
     (`intent_id + ActionId + packed args + session auth / UCAN`) rather than
     OCC mutations over derived docs.
   - **Acknowledge explicitly by `intent_id` (not `seq` alone):** A server
     `seq` delta alone cannot acknowledge an intent whose visible view did not
     change (e.g., filtered out or empty delta), and exact replay returns the
     recorded durable outcome.
   - **Never mix optimistic deltas into confirmed DBSP Z-sets** (feeding
     `-Δ(I)` after a concurrent foreign overwrite produces negative
     multiplicities and phantom state, violating `memory-v2/09-invariants.md`
     INV-1/3/4, and fails when dependent prediction `B` relies on rejected
     prediction `A`). Instead, clients maintain `ConfirmedViewState` strictly
     from authoritative server `seq` deltas, and layer a tiny **rebaseable
     pending intent ring** (`View = Confirmed ⊕ Rebase(pending_ring)`)
     restricted to **compiler-verified view-local predictors** whose reads are
     satisfied by the client's active subscribed view (with deterministic
     client/server entity IDs derived from `(session_id, intent_nonce)`). When
     `intent_id` A is rejected, dependent predictions (`B` renaming A's draft)
     withdraw or re-execute cleanly; actions reading outside the client's
     window/clearance stay pending until the server outcome arrives.
3. **Multi-node routing, failover, and lease-scoped cross-space subscriptions:**
   - Spaces shard across multi-core Rust workers behind `memory-router`
     ([routed-mode-a.md](../specs/memory-v2/routed-mode-a.md)).
   - **Replicated MMR WAL + CAS blobs** (fenced before commit ack) are the
     durable source of truth for HA/failover; each worker's local B-tree is a
     fast-recoverable materialized projection.
   - Remote cross-space demand refcounts are **connection/lease-scoped** (so a
     crashed node never leaks remote Tier-1 views), with bounded per-subscriber
     delta queues falling back to checkpoints on lag.

---

## Pillar 6: Verifiable log, causal outbox, anti-rollback attestation, and honest TCB

1. **Canonical `LogEntry` (complete deterministic replay + multi-space
   witnesses):**
   Each committed intent appends one binary record to the space's BLAKE3 MMR
   WAL carrying:
   ```text
   LogEntry {
     seq: u64,
     prev_mmr_root: [u8; 32],
     execution_origin: UserIntent(actor_did, ucan_cid)
                     | AutonomousTrigger(trigger_id, installed_by_did)
                     | Migration(migration_id),
     tx_clock: TimestampNs,                     // W1-coarsened, monotonic + bounded
     module_ir_cid: [u8; 32],
     stdlib_ir_cid: [u8; 32],                   // pinned pure-IR/Wasm stdlib
     execution_profile_cid: [u8; 32],           // pinned regex Unicode + fuel + CFC spec commit
     policy_snapshot_cid: [u8; 32],
     read_basis_hash: [u8; 32],                 // local read keys + row_seq + canonical hashes
     foreign_read_witnesses: Vec<ForeignWitness>, // pinned (space_b, seq_b, mmr_root_b, proof)
     trusted_surface_witness: Option<TrustedWitness>,
     dict_delta_hash: [u8; 32],                 // newly interned atoms/clauses/descriptors
     output_delta_hash: [u8; 32],               // canonical (SpaceDid/AspectCid/LabelHash) encoding
     output_lthash_state_root: [u8; 32],        // O(|Δ|) BLAKE3-LtHash state root
     output_lthash_label_root: [u8; 32],        // O(|Δ|) BLAKE3-LtHash label root
     staged_outbox_intents: Vec<StagedIntent>,  // staging marker ONLY — never "sent"!
     batch_sig: Ed25519Sig,                     // per-commit or group-commit Merkle batch sig
   }
   ```
   Every `SignedReceipt`
   ([04-receipts.md](../specs/verifiable-execution/04-receipts.md)) derives from
   the canonical commitment encoding (never local `u32` IDs) and pairs with
   periodic async JMT checkpoints for light-client inclusion proofs.
2. **Causal split post-commit outboxes (Lean-proved CFC §8.10.7):**
   - **External Egress Outbox (`fetch`, `llm`, email):** `LogEntry(seq)` records
     only `staged_outbox_intents[]` (never a sent claim, avoiding the
     `commitTimeRecord_overstates` violation in
     `formal/Cfc/Proofs/EgressRecords.lean`). Flush re-verifies all four §8.10.7
     bindings (`valueDigest`, concrete `destination`, consumed intent, consulted
     grants/policy) **plus `Expires(t)`**; on refusal, any `grantConsumed`
     receipt remains permanently spent. On successful send, the runtime emits a
     **separate subsequent `LogEntry(seq' > seq)`** of type `EgressOutcome`
     atomically writing the create-only permanent egress Aspect and clearing the
     outbox row (strictly `send → record → clear`, with `X-Idempotency-Key` on
     retryable sinks and `UncertainAfterCrash` reconciliation for non-idempotent
     sinks).
   - **Cross-Space Transport Outbox:** Separate internal transport carrying full
     CFC labels (transformed per §4.6.4.1) and verifying destination space
     writer-fit / `writeAuthorizedBy` without stripping confidentiality or
     recording irrevocable external disclosure.
3. **Anti-rollback & non-equivocation for confidential enclaves:**
   - Hardware enclaves (TDX / SEV-SNP / Nitro) protect RAM/CPU, **not**
     untrusted host disks. Without external freshness, a malicious host can
     snapshot disk at `seq = 1000` and replay spent single-use grants or bypass
     ACL revocations.
   - Enclave production posture adds a **`2f+1` attested witness quorum** (or
     independent transparency log witness across operator domains) that
     countersigns `(space_did, seq, mmr_root)` before single-use grant
     consumption, ACL revocation finality, or external egress; clients verify
     MMR consistency proofs across checkpoints so equivocation produces
     cryptographic fraud proofs. (Single-host TEE deployments explicitly
     document that the host is trusted for freshness.) Enclave releases include
     an **attested enclave-to-enclave key handoff protocol** so patches do not
     brick sealed spaces.
4. **Honest layered TCB accounting:**
   Removing Wasmtime/Cranelift keeps the **Core Security & Execution TCB**
   genuinely small and auditable (~20k–25k LOC safe Rust: linear-time IR
   verifier ~2k, zero-`unsafe` SSA bytecode VM ~3k, full Layer-1/2 CFC kernel
   ~10k–15k differential-tested against `commonfabric/specs/cfc/formal/`, crypto
   + MMR/LtHash ~3k–5k), clearly separated from the **Storage/Dataflow/Platform
   layer** (DBSP + ECS binary store + posting indexes ~35k–60k LOC, TLS/QUIC +
   networking + `regex`/URL/CRDT crates, and the CVM guest kernel).

---

## Design principles: security, privacy, and emergent composition

Eight design principles govern every substrate decision:

1. **Entities are identity anchors; Aspects are decentralized, uncoordinated
   facts.** Any pattern can attach a new Aspect (`TriageAnnotation`, `InBoard`,
   `Cites`, `Bookmark`) to an existing entity — in the same space or another —
   without modifying the original creator's Aspect or needing write authority on
   it, preserving taint and authority isolation.
2. **Independent statements over mutable containers.** Prefer membership and
   relation rows (`InBoard`, `Cites`) over mutating a parent array, enabling
   uncoordinated third-party organization, per-edge CFC labels, and zero
   multi-writer contention.
3. **Narrow structural traits and depth-1 retroactive adapters.** Patterns
   interoperate through small structural Traits (`Mentionable`, `Timestamped`,
   `EntityBadge`). Pure **Adapter Views** (stratified strictly to base
   `Aspect -> Trait`, depth 1, structurally acyclic) project existing Aspects
   into new Traits retroactively without mutating the original pattern, keyed by
   `(entity_ref, source_aspect_cid, adapter_cid)` to avoid primary-key
   collisions.
4. **Carry the reference, never launder the bytes.** Cross-pattern and
   cross-space composition passes opaque `Ref` handles rather than copied bytes,
   preserving live target integrity, dynamic revocation, and safe routing by
   patterns with zero read clearance (`Opaque<Ref>`).
5. **Field-level label separation across composition boundaries.** Joined views
   preserve per-source column labels and keep target-own integrity distinct from
   link-carried integrity.
6. **Least privilege derived from structure, never granted by author
   reputation.** No first-party bypass, no author allow-list, no ambient
   authority.
7. **Evidence-gated, fail-closed, auditable boundaries.** Policy relaxation
   consumes verified evidence, commits single-use receipts atomically, and fails
   closed on drift, missing policy, unsynced ACL, or fuel exhaustion.
8. **Shared substrate, personal lens.** Social-space state stays plural while
   personal annotations, private reading lists, user-scoped `Concept(uri)` trust
   closures, and client session state join at view time via `viewerCap` and
   `Ref`s.

### Object-capability (ocap) handles and external lookup boundaries

- **Scoped collection capabilities, never ambient tables.** Untrusted code
  cannot scan an ambient global table. Every read, join, or write requires a
  reachable `TableCap`, `AspectCap`, `EdgeCap`, `TraitViewCap`, or `viewerCap`
  verified by the linear-time IR verifier.
- **Explicit capability-gated dereference & tainted handle equality:**
  Dereferencing a `Ref<A>` requires `deref(cap: AspectCap<A>, r: Ref<A>)`
  (preserving static DAG edges, read/write attenuation, and least privilege,
  joining `r.link_label ⊔ target_label` per §8.2.4). Comparing `r1 == r2` (or
  keying a `Map` on `Ref`) taints the result with `r1.link_label ⊔
  r2.link_label`; `Opaque<Ref>` forbids equality entirely (§8.13.5).
- **Explicit external-key lookup boundaries (`LookupCap`):** Natural external
  keys (`Message-ID`, URLs, `top/42`) resolve only through an explicit
  `LookupCap<ExternalKey, Ref<T>>` that enforces strict miss-indistinguishability
  (absent and unauthorized both return `None`), taints the **`Option`
  discriminant on both hit and miss** with `key_label ⊔ namespace_label`
  (§8.2.4), stamps `key_label` onto hit `Ref.link_label`, and confines unique
  external-key inserts per CFC §2.4 so colliding with a higher-labeled entry
  never leaks existence or clobbers it.

### Convergent reactivity and timing side-channel resistance

Building on [TIMING_SIDE_CHANNELS.md](../specs/sandboxing/TIMING_SIDE_CHANNELS.md):

1. **Zero internal oscillators + W1 coarsened `tx.clock`.** Pure `view`s and VM
   code have no fine wall clocks, threads, `SharedArrayBuffer`, or `Promise`
   racing. `tx.clock` obeys W1 strictly: **≥1 s grid-coarsened, causally frozen
   to the root event instant across chained events, and absent from `view`s**
   (which use grid-aligned `#now`).
2. **Fuel-sensitive noninterference:** Remaining fuel is hidden from guest code.
   Once an action branches on a secret, subsequent lower-level writes are
   disallowed (preventing secret-dependent fuel exhaustion from aborting public
   writes as a 1-bit termination channel); in Tier-1 DBSP, fuel budgets per
   tuple so exhaustion tombstones only that tuple under its own `ConfClassId`.
3. **Confluence + runtime-owned egress timing:** DBSP Z-sets form an Abelian
   group (`Δ₁ + Δ₂ = Δ₂ + Δ₁`), making converged state invariant to arrival
   order and compute duration. Keeping `fetch` and `llm` as reactive outbox
   nodes (with sequential multi-step workflows such as OAuth 401 refresh in
   [handler-callable-egress.md](handler-callable-egress.md) modeled as
   declarative workflow state machines) prevents bracketing secret loops with
   external round trips (Channel 7). Network adversaries observing presence,
   volume, or destination across windows follow CFC §9.7 Network Observability
   Tiers. Interactive LLM token streaming renders directly to the authorized
   viewer's `<cf-chat>` UI without waking untrusted pattern reactivity.
4. **Unified per-pattern `WakeShaper` + W4 cap + bucketed skip counters:** One
   per-pattern token-bucket shaper (realtime burst, floored ~1 Hz sustained) +
   W4 bounded backlog cap covers UI actions, `$value` input bindings,
   `cf-iframe → pattern` messages, client-visible server acks, and cross-space
   delta pushes, with payload timestamp scrubbing preserving trusted-envelope
   top-level timestamps (§6.2.1). Per-`ConfClassId` `last_modified_seq`
   counters prevent private writes from pushing public readers off fast paths,
   and CAS/lookup responses follow §17.5 timing bounds.

---

## Rollback, undo, and branching

Every rollback, undo, and branch operation respects a **non-forkable,
non-restorable Monotone Authority & Linearity Plane** pinned to `head`:
`ACLs`, `grantRevocations`, `grantConsumed`, `intentConsumed`, `intentAttempt`,
`intentCancelled`, `processedEvent`, `egressRecords`, `outboxState`,
`trustRevocations`, `declared_label` ratchets, `creator` bindings, and retired
`field_id` tombstones.

1. **Branching and forking (delta-overlay branches, no live CoW pinning):**
   Forking at `seq = S` creates a delta-overlay branch (`branch_deltas +
   fork_seq`, per `memory-v2/06-branching.md` §6.2) that **clamps the Monotone
   Authority & Linearity Plane to `head`** (so revoked users, tightened labels,
   and spent single-use grants are never resurrected on a branch!) and
   quarantines external outbox egress by default. Merging back performs **3-way
   row-level conflict detection** (`branch_head`, `parent_head`, `fork_seq`
   base): carrying non-deterministic Tier-2 outputs forward with full
   re-verification against `head` ACLs/monotonicity, re-executing deterministic
   intents from scratch on conflicting keys (§8.10.1), and merging `CrdtText`
   commutatively.
2. **Transaction abort & client optimistic rebase:** Server aborts drop the
   uncommitted write buffer and delta batch with zero disk writes. Client
   optimistic rejections drop the intent from `pending_ring` and rebase
   remaining pending intents cleanly over `ConfirmedViewState` (never mixing
   `-Δ(I)` into confirmed Z-sets).
3. **User-facing logical undo / redo (multiplayer-safe & anti-forgery):**
   `Undo(target_seq)` verifies caller read clearance over the full
   `Δ(target_seq)` footprint (returning normalized errors on denial so
   intervening private edits never leak via conflict oracles), checks
   `writeAuthorizedBy` / UI contracts, blacklists authority/receipt tables,
   **strips `value-bound` and `provenance` integrity** (retaining only
   hereditary meet + `TransformedBy(Undo, actor)` so Bob cannot forge Alice's
   retracted `AuthoredBy`/`Signature`!), mints fresh `shape_label`s on
   re-created rows, preserves tightened `declared_label`s and permanent egress
   records, and appends a new forward commit at `seq + 1`.
4. **Space-level point-in-time restore (`RestoreCheckpoint(to_seq=S)`):**
   Reconstructs `State(S)` asynchronously from periodic cold snapshots + MMR
   replay, clamps the entire Monotone Authority & Linearity Plane forward from
   `head` (no un-clamped override toggle — declared-label loosening is only
   permitted via CFC §8.12.7 route 2b/2c), filters out rows whose `Expires(t)`
   elapsed (`t < now`), enforces current `requiredIntegrity` floors and
   `writeAuthorizedBy`, mints fresh `shape_label`s for re-created rows under the
   restore PC, and commits forward as `seq = head + 1`.

---

## Schema evolution and migration

### 1. Versionless, lineage-owned descriptor layouts

Following [DEVELOPMENT.md](../development/DEVELOPMENT.md):
- **Single-lineage field ownership:** Third parties never add fields to another
  author's Aspect (they attach companion Aspects per Principle 1; forks mint a
  new `AspectId` + Adapter View). Within one Aspect lineage, each field carries
  a baseline-locked permanent numeric `field_uid` (checked by a compiler gate
  analogous to `check-cause-assignments`, never reused after retirement),
  stored in an immutable **Aspect Field Descriptor** CID.
- Stored rows carry `descriptor_id: u32` + a **descriptor-local active-slot
  presence bitmask** (`0..K-1`, avoiding 64-evolution bitmask saturation) +
  packed slots, accessed via specialized `(descriptor_id, reader_view_id)`
  inline offset tables (~2 ns).
- **Additive / defaulted / renamed changes cost zero data rewrites:**
  - *Add optional or defaulted field:* inherits enclosing Aspect confidentiality
    by default (§4.2.2.1); schema default installation obeys §8.15.4
    (runtime-recorded, non-attributed — never minting `AuthoredBy`).
  - *Rename a field:* pure metadata alias over the same `field_uid` (policy
    paths and projections bind to `field_uid`, never fragile string names).
  - *Sum types & primary keys:* Primary keys are **immutable per `AspectId`**
    (key changes use a new `AspectId` + Adapter View / Class 2 backfill).
    Discriminated unions distinguish `closed enum` (frozen) from `open enum`
    (permanent `u16` variant IDs + mandatory CFC-preserving wildcard arm `_ =>`).

### 2. Decoupled aspects and verbs (`verb-evolution.md` parity)

Aspects hold data; Actions (verbs) are separate declarations, so adding a verb
to `Note` never breaks `Board` ([verb-evolution.md](verb-evolution.md)). Upgrade
gates verify exact variance contracts — contravariant action inputs, covariant
immutable outputs (narrowing an immutable union is covariant; widening an
immutable union can break an exhaustive reader and requires an `open enum`),
**invariant** writable handles, narrow view column projections, named versioned
Trait contracts, scoped breaking-change acknowledgments, and blast-radius
reports.

### 3. CFC label evolution under monotonicity (closing integrity laundering)

- **Confidentiality tightening:** Admitted as a metadata upgrade **only with
  synchronous Tier-1/Tier-2 DBSP bucket invalidation/re-bucketing** so live
  viewers cannot keep reading cached buckets under the looser label.
- **Integrity claims vs. `requiredIntegrity` floors (§8.12.4.1):**
  - *Declared integrity claims* are **remove-only** (never added retroactively
    on existing rows).
  - *Raising a `requiredIntegrity` write floor* **MUST NEVER be a zero-copy
    metadata upgrade over statically trusted columns** (which would launder
    low-integrity historical rows into high-integrity sinks!). Raising a floor
    either requires a Class 2 migration verifying/endorsing every existing row,
    or forces dynamic per-row integrity checking when reading rows whose
    `descriptor_id` predates the floor increase (failing closed on
    non-conforming rows).
- **Loosening declared labels:** Refused at upgrade admission (release occurs
  only via CFC §8.12.7 routes).
- **Update-added owner-scoped fields**
  ([piece-creator-owns-update-added-fields.md](piece-creator-owns-update-added-fields.md))
  bind to the entity's runtime-recorded `creator` principal.
- **Write-authority upgrades & `system:` origin releases:** Changing
  `module_ir_cid` never auto-inherits `writeAuthorizedBy` by default. For
  unattended `system:` security patches (`piece-source-lifecycle.md` Invariant
  7), opt-in **Signed Origin-Authority Endorsements** (verified against the
  deployment's attested release key and committed to the MMR log) authorize
  continuity. Safe code revert (R2 → R1) projects forward-compatibly over R2's
  optional fields while enforcing all tightened `declared_label`s fail-closed.

### 4. Migration classes, replay durability, and coexistence

- **Class 1 (additive/defaulted/renamed/indexed):** Zero-copy via descriptors;
  new secondary indexes build asynchronously from a snapshot and catch up from
  the Aspect posting index.
- **Class 2 (structural/type-changing):** Prefer Dual-Aspect + depth-1 Adapter
  View first; when backfilling bytes, run a deterministic migration `action`
  through the normal CFC engine and MMR WAL — propagating confidentiality,
  preserving `shape_label`, **unconditionally dropping `provenance` integrity**
  (§15.1.1), dropping `value-bound` integrity unless transparently endorsed
  (§3.8.5), and obeying `writeAuthorizedBy`.
- **Class 3 (rehearsal):** Run automated upgrade rehearsals on fast
  delta-overlay clones (and attested staging enclaves for encrypted production
  spaces) asserting authored-Aspect byte equality and CFC monotonicity
  ([space-clone-rehearsal.md](../development/space-clone-rehearsal.md)).
- **Two replay guarantees:** **Delta-Log Replay** (verifying state/label roots
  and signatures from genesis forever via pinned Field Descriptors + Governance
  sub-log) vs. **Re-Execution Replay** (guaranteed under pinned `module_ir_cid`,
  `stdlib_ir_cid`, and `execution_profile_cid`). Authored source manifests
  remain stored in per-space CAS with per-space `labelBindings[hash]`
  (`piece-source-lifecycle.md` Invariants 1, 12, 13).

---

## Projected performance budget (honest split: in-memory vs. durable)

Live microbenchmarks on Apple M5 Max (`Deno 2.9.8`) compared against realistic
hardware/subsystem budgets (explicitly separating in-memory compute from single
WAL `fdatasync` + Ed25519 crypto and group-committed throughput):

| Metric / Benchmark | Current (Measured) | Redesigned Target | Primary Enabler & Caveat |
| --- | --- | --- | --- |
| Handler dispatch (`plainWalk`, 1,184 rows) | **294.3 ms** (0.21 ms JS) | **0.1–0.4 ms** (compute) / **1–2 ms** (1× fsync) | Slotted binary scan + bytecode VM + split `u32` CFC. |
| Handler dispatch floor (`scalarKey`) | **14.4 ms** | **<0.05 ms** (compute) / **~0.5–1.5 ms** (durable 1× fsync; **<0.1 ms** amortized in group commit) | Compiled action; single-commit floor is hardware `fdatasync` + Ed25519 (~50 µs). |
| 100 cell writes + commit | **27.8 ms** (in-memory emulate) | **<0.15 ms** (in-memory) / **~0.8–2 ms** (durable WAL) | Single atomic MMR WAL + BLAKE3-LtHash (no 4-table JSON patch write). |
| 2,000-row linked read (`eager-link-read`) | **67.4 ms** | **0.15–0.5 ms** | Slotted binary scan + split `ConfClassId` + index lookup. |
| CFC commit prepare (800 R / 200 W) | **18.0 ms** (Loom: **1,079 ms**) | **0.03–0.15 ms** | IR-instrumented `u32` register tracking + memoized joins. |
| Pattern verify + load (450 KB module) | **78 ms verify + 15–37 ms SES** | **<1 ms IR verify + ~100 ns VM load** | Linear-time IR verifier + zero-`unsafe` bytecode VM (no cold Cranelift compile!). |
| `<TrustedSurface>` server verification | N/A (persisted VDOM) | **~100–250 µs** (incl. Ed25519/WebAuthn sig verify + CAS check) | Single-surface bytecode eval + CAS `reviewed_row_versions` check. |
| UI mount @128 children / update @32 | **82.8 ms** / **5.9 ms** | **<1 ms** / **<0.1 ms** | Hybrid DOM bridge + one shared browser VM `.wasm` + `O(1)` render cache. |
| Seed 100 Topics *(historical list board vs. prototype)* | **274 s / 2.6 GB** *(historical list board; current `main` indexed board is the Phase 0 control)* | **<0.2 s** (batched) / **~2–4 MB** | ECS Aspects + DBSP `O(\|\Delta_{in}\| + \|\Delta_{out}\|)` joins + split `ConfClassId`. |
| 10,000-Topic board | **OOM (~260 GB) on historical list board** *(unmeasured on current `main` indexed board)* | **<2 s** (group-committed seed); **<50 ms** LAN load (excl. WAN RTT); **~60 MB** summary-only RAM (**~150–250 MB** with full bodies/indexes warm) | `@virtualFor` + keyset Top-K cursor + cold CAS/disk bodies. |
| 217-topic CLI survey wire payload | **24.7 MB** (20,039 docs) | **~40 KB** | Named binary view delta stream. |
| Cold space reactivation after park | **21.9–22.8 s** | **~15–50 ms** single-space (cold cross-space fan-out adds network RTT) | Remapped encrypted page cache + narrow-waist DBSP checkpoint + Aspect posting index. |
| CLI `cf` startup | **2.6–4.0 s** (817–1,464 modules) | **<15 ms** | Native Rust CLI binary (explicitly budgeted in Phase 2–3). |

---

## Staged validation, coexistence, and rollout plan

**Scope gate:** Phase 0 tests the core relational + incremental + CFC
hypothesis before committing to a language rewrite, new database engine, browser
renderer, or enclave deployment.

### Phase 0 — Narrow vertical experiment and go/no-go gate (2–3 weeks)

Start with **one board projection (including an independently writable private
backlink)** and **one Lunch Poll vote (including midnight rollover and two
viewer time zones)**, built alongside an initial `cf-store-inspect` dumper and
a small, independent **full-recomputation evaluator as the semantic oracle**.
Only scale up once ordinary counts, common-audience counts, declared visible
subsets, and two-viewer results agree identically with the oracle.

| Phase 0 Run | Preserve or Vary | Evidence Retained |
| --- | --- | --- |
| **1. Semantic reference** | Run full recomputation alongside incremental evaluation across insert, delete, relabel, revoke, expiry, midnight rollover, and restart — covering ordinary (`fail`), common-audience (§8.17.4), and explicit visible (`skip`) counts, optional `leftJoin`, keyset top-k with tied sort keys, nested membership, and coalesced triggers. | Per-viewer values, order, labels, refusals, and release audit records. Any unexplained divergence blocks the operator. |
| **2. Current control** | Compare **three arms** on matched data, demand, output fields, durability, and acknowledgment points: (a) historical list board (provenance), (b) **current `main`'s indexed board** (live control), and (c) the Rust prototype — plus two concurrent topic creates (shared board number allocator) and two concurrent edits to the same topic. Record current-runtime refusals on privately-labeled relationships as capability differences. | Time to first 50 complete cards (first visit vs. returning visit separately), time to committed vote and both viewers' tallies, peak RSS above idle, bytes sent/written, cache state, fixture, and revision. |
| **3. Factor attribution** | Compare materialized indexed reads **without** IVM vs. **with** IVM vs. **with full CFC**, keeping a **materialized SQLite backend as a control** before selecting a custom store. Vary hub degree (high `\|Δ_out\|`), labels per group (including **1 unique label per row**), concurrent viewers, subscriber churn, and parked catch-up. | Median and tail latency, operator state size, actual output fan-out, and attribution per factor (explicitly separating emulated vs. durable/network boundaries). |
| **4. Recovery rehearsal** *(prerequisite for any durable pilot)* | Commit with an outstanding external request, lose the ack, reopen, resume an authorized client, reconcile dependent optimistic predictions (`A` rejected → `B` withdrawn), and test a revoke between subscription and reconnect. | Single committed outcome matching head, receipt, and outbox; matching reopened views/labels; explicit pending/unknown handling for non-idempotent external services. |

**Go/No-Go decision rule:** Agree on user-visible latency and memory budgets
before running the comparison. Advance only where the relational engine clears
those budgets over **current `main`'s indexed control** with exact oracle
conformance and recovery semantics. If the indexed SQLite control accounts for
most of the gain, carry forward only the demonstrated advantages (such as
precisely labeled, independently writable relationships) and evaluate compiler,
store, and renderer investments independently. A passing Phase 0 does not by
itself validate full-system speedups or Layer-3 conformance.

### Later phases (deferred until Phase 0 clears)

2. **Phase 1 — Strict-TS compiler, linear-time IR verifier, and zero-`unsafe`
   SSA bytecode VM.** Use `oxc_parser` + `tsgo`/`tsc` to lower strict-TS
   builders (`aspect`, `view`, `action`, `trigger`, `ui`) to Typed SSA IR,
   implement the ~2k-LOC verifier and ~3k-LOC bytecode VM (with dual
   `(pc_conf, pc_integ)` register tracking, pinned stdlib IR modules,
   `SpaceSpawn`, `viewerCap`, `ActionRef`, and TCB `llmDialog` /
   `schemaSanitizePromptInjection`), measuring parse, verify, lower,
   instantiate, and first action separately. Validate authoring with **blinded
   agent tasks** on both languages (including a third-party annotation/adapter,
   a failed upgrade, and diagnostic recovery) — not just hand-ported patterns.
3. **Phase 2 — Client shared-VM `.wasm`, hybrid Lit bridge, binary sync, and
   `<TrustedSurface>`.** Ship the single cached browser VM `.wasm`, hybrid DOM
   bridge (`SlotBindingHandle` for ~120 Lit `cf-*` components + `CrdtText` ↔
   CodeMirror bridge + `@virtualFor` + `<DynamicRender>`), `<IframeChannel>`,
   tab-durable labeled `session` scope + server-addressed `session_id` mailbox,
   intent-ID-reconciled rebaseable optimistic ring, top-layer `<dialog>`
   trusted consent + CAS server `<TrustedSurface>` verification, and native
   Rust `cf` CLI / ECS FUSE projection. Run `topic-board-navigation` and
   `topic-board-scale` (100 / 1,000 / 10,000) head-to-head.
4. **Phase 3 — Coexistence gateway, verifiable migration, and enclave
   attestation.** Choose either a new-spaces-only pilot or full coexistence via
   `memory-router` ([routed-mode-a.md](../specs/memory-v2/routed-mode-a.md))
   with a **Cross-Space Interop Gateway**, deterministic `of:fid1:...` ↔
   `EntityId` mapping, one authoritative writer at cutover, a tested rollback
   path, and `cf space migrate-to-ecs` (verifiable offline SQLite→ECS importer
   asserting authored-Aspect byte equality and CFC monotonicity). Enable
   replicated MMR failover, AEAD-encrypted hash-chained enclave storage,
   `2f+1` witness anti-rollback countersigning, attested enclave key handoff,
   and WebAuthn presence step-up.

## Adversarial review synthesis (key pivots folded into this revision)

Five internal domain reviews (`CFC & Security`, `Storage/DBSP/Sync`,
`Language/Compiler`, `UI/Trusted Surfaces`, `Verifiable Exec & Evolution`) plus
an independent full-proposal review drove eleven structural revisions over the
initial draft:

1. **Replaced Wasmtime/Cranelift in the enclave with a ~3k-LOC zero-`unsafe`
   safe-Rust SSA bytecode VM** (and one shared browser VM `.wasm`), eliminating
   ~350k–500k+ LOC and recurring JIT sandbox-escape CVEs from the enclave TCB.
2. **Replaced bespoke `Fabric-TS` syntax + full Jif static IFC** with a **strict
   TypeScript subset (`oxc_parser` + `tsgo`) + static capability/firewall checks
   + IR-instrumented dynamic `u32` register tracking with dual
   `(pc_conf, pc_integ)`**, avoiding `DynLabel` viral collapse and a multi-year
   LSP/formatter rebuild while adding missing platform primitives (`<RenderSlot>`,
   `SpaceSpawn`, `viewerCap`, `ActionRef`, TCB `llmDialog` +
   `schemaSanitizePromptInjection`, CFC introspection, `is_rgi_emoji`).
3. **Flipped storage to single-WAL atomic MMR commits + batch-flushed
   materialized store + Aspect posting index + BLAKE3-LtHash**, eliminating
   three-store split-brain, CoW snapshot page-pinning bloat, and non-canonical
   `u32` hashing, and replacing plaintext `mmap` with AEAD hash-chained pages in
   enclaves.
4. **Split `ConfClassId` from epoch-GC'd per-row `IntegRecord`**, separated
   `declared_write_floor` from row components, added `Expires(t)` Expiration
   Cascade, fixed `hereditary` slices (no `u64` bitmask), and enforced §4.6.4.1
   cross-space metadata isolation and Invariant 15 manifest binding.
5. **Made DBSP clearance §8.17-compliant (`fail` default, explicit opt-in
   `clearedAggregate`)**, moved `LeftJoin`-fallback, keyset Top-K, and
   `distinct` to Tier 2, added adaptive bucket spill (>64 classes), and moved
   rolling time windows to Tier 1.
6. **Fixed Lean-proved CFC §8.10.7 outbox causality** (`staged_outbox_intents`
   at `seq`, separate `EgressOutcome` at `seq' > seq`, strictly `send → record →
   clear`, separate cross-space transport outbox).
7. **Pinned a non-forkable, non-restorable Monotone Authority & Linearity
   Plane** across forks, logical `Undo` (stripping `value-bound`/`provenance`
   integrity), and `RestoreCheckpoint`.
8. **Hardened `<TrustedSurface>` and Pillar 4** with explicit `UserInput<T>`
   slots, `seq_vector`, CAS review verification at `head` (closing TOCTOU),
   top-layer `<dialog>` visual isolation, honest WebAuthn scope, full §18.4
   render-cache keys & upward boundary refcounts, hybrid Lit `cf-*` bridge +
   `@virtualFor`, labeled tab-durable `session` scope, public-only edge SSR, and
   monotonic `guest_pc` `<IframeChannel>`.
9. **Replaced direct `-Δ(I)` Z-set client rollback with `Confirmed ⊕
   Rebase(pending_ring)`** over view-local predictors, and fixed trigger PC
   taint (§8.9.2 firing-time resolution + pre-image labels + ceiling-partitioned
   budgets) and fuel-sensitive noninterference.
10. **Closed integrity-floor upgrade laundering, uncoordinated `u16` Field ID
    collisions, mutable-builtin replay drift, non-associative `f64` incremental
    sums, opaque-handle tie-breaking, enclave disk rollback, and legacy-space
    coexistence**, and split the performance budget honestly between in-memory
    compute, durable 1× `fdatasync`, and group-committed throughput.
11. **Corrected baselines and narrowed Phase 0 to a controlled experiment:**
    separated the historical list-board baseline from current `main`'s indexed
    collection (making the indexed board and materialized SQLite explicit
    controls), fixed `trackGraph` `set`-decode and 38 KB metadata attributions,
    added the §8.17 two-viewer truth table and operator commutativity table,
    replaced universal `O(|Δ|)` claims with `O(|Δ_in| + |Δ_out|)`, added
    issuer-scoped membership keys and serializable board-number allocation,
    extended dormant frontiers for midnight rollover/time zones, switched
    optimistic acknowledgment to explicit `intent_id`, defined `history_floor_seq`
    vs. cold archive dependencies, and framed Phase 0 around a four-run oracle,
    control, attribution, and recovery gate before committing to Phases 1–3.

## Open questions for Phase 0–1

- **Formal correspondence path for the CFC kernel:** Decide whether the core
  Layer-1/2 Rust CFC kernel is extracted from or differential-tested against the
  Lean model in `commonfabric/specs` under `cfc/formal/`, and whether a formal
  CFC spec amendment should define domain-separated BLAKE3 for portable CFC
  artifacts alongside JCS/SHA-256.
- **Witness quorum topology for enclave anti-rollback:** Choose the minimal
  deployment topology (e.g., 3-node cross-operator Raft/HotStuff witness vs.
  signed transparency log) that keeps single-use grant and ACL revocation
  latency within interactive budgets.
- **Legacy `SqliteDb`-builtin and detached user-piece migration:** Decide
  whether existing `SqliteDb`-builtin patterns migrate to ECS Aspects + Views or
  remain on legacy `memory-router` workers behind the Cross-Space Interop
  Gateway indefinitely.
