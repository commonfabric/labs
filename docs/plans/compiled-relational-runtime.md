# Compiled relational runtime

**Status:** architecture, latency contract, and reference substrate
(`@commonfabric/compiled-runtime` under `runtime/compiled-runtime/`, validated in
[the December 2026 validation record](../history/development/performance/2026-12-09-compiled-relational-runtime-validation.md)).
Companion visual walkthrough:
[`compiled-relational-runtime-explainer.html`](compiled-relational-runtime-explainer.html).

Common Fabric executes agent-authored reactive multiplayer programs
(**patterns**) whose information flows are governed by Contextual Flow Control
(CFC) and whose state transitions target an attested, verifiable append-only
execution log. Across end-to-end profiles, pattern logic accounts for roughly
`0.07%–2.8%` of wall-clock CPU; the remaining `97%–99.9%` goes to learning what
a pattern is while running it: walking recursive JSON Schemas on every read,
diff, and watch refresh; recording dynamic read journals to reconstruct CFC
envelopes per commit; persisting intermediate `computed` outputs and virtual-DOM
nodes as durable documents; instantiating a sub-piece per list element; and
crossing Secure ECMAScript (SES) membranes.

This plan designs a compiled, relational runtime architecture with **performance
as a primary structural criterion**, holding **CFC soundness**, **multiplayer
reactivity**, and **uncoordinated pattern composition** fixed while keeping a
small, auditable path to **verifiable execution logs and confidential hardware
attestation**.

---

## The short version

1. **Keep legal TypeScript and JSX; compile ahead of time to verified plans and
   safe-Rust SSA bytecode.** Authors write standard TypeScript and JSX using
   `pattern()`, `computed()`, and `handler()`, virtualized zero-allocation
   `Cell` composition boundaries, and typed `Relation`, `Statement`, and `Rule`
   imports. An untrusted ahead-of-time compiler (`oxc_parser` + warm `tsgo`,
   `< 15 ms` incremental) evaluates the pattern body once and emits a
   content-addressed **`PlanBundle`**:
   - **`GraphIR`**: typed relational and incremental dataflow operators, demand
     edges, outbox sinks, static CFC label derivations, `writeAuthorizedBy`
     manifests, and `UiSurfaceManifest` templates.
   - **`TypedSSA`**: deterministic, fuel-bounded SSA bytecode for pure scalar
     kernels and handlers, verified in `< 1 ms` by a `~2k`-LOC linear-time
     **Plan Verifier** and executed by a **`~3k`-LOC zero-`unsafe` safe-Rust SSA
     Bytecode VM** (native on the server, **one shared cached `.wasm`** in the
     browser, keeping `~400k` LOC of Wasmtime/Cranelift JIT out of the enclave
     TCB). Any unmigrated dynamic JavaScript callback wraps in a per-node
     **Legacy Compartment Node** so existing patterns run during transition.
2. **Separate owned records from issuer-owned statements in named universes.**
   Replace contended mutable arrays with single-owner typed **Records**
   (`Relation<T>`) and multi-issuer stand-off **Statements** (`Statement<R>`,
   covering backlinks, memberships, reactions, and stand-off **Aspects**) keyed
   by `(subject, target, issuer, statementId)`. Queries read explicitly bound
   statement-collection capabilities (**named universes**) with reader
   `accepted(by: ...)` predicates and rate-bounded cross-space `notice`s.
   Schemas declare compile-time CFC §8.17 `skipPolicy` (`"forbidden"` vs.
   `"audited"`), routing confidential statements into isolated per-user
   partitions (`userSeq`) so private claims never block `fail`-mode readers or
   advance shared sequence numbers.
3. **Log only irreplaceable inputs; split interned CFC classes from per-row
   provenance.** One sequencer per space orders inputs (events, effect
   completions, coarse clock ticks, event-seeded entropy, and policy/grant
   records). Nothing derivable enters the commit log. Storage sits behind a
   `TupleStore` boundary: SQLite `WITHOUT ROWID` in WAL mode for Phase 0
   factor-attribution controls and legacy `SqliteDb` atomic cutover, evolving to
   a **Single-WAL BLAKE3 MMR** (reapable headers, per-segment Aspect posting
   index, permanent Governance sub-log) plus a batch-flushed **4-tier slotted
   binary tuple store** (`≤ 128 B` inline, `16 KB` slotted arena, memory-first
   timing-normalized CAS, `CrdtText` op-log sidecar; AEAD hash-chained pages in
   enclaves) and `O(|Δ|)` **`BLAKE3-LtHash`** roots. CFC splits low-cardinality
   `ConfClassId: u32` from epoch-reclaimed sorted-slice `IntegRecord`s with
   Two-Stage `TrustGate` CNF and an `ExpiryTimerWheel`, calling pure
   [spec-correspondent Kernel functions](../development/cfc-spec-correspondence.md)
   on cache miss.
4. **Maintain derivations incrementally on demand across clearance-sound tiers
   and federated servers.** Monotone operators, stateless MVCC
   foreign-key/aspect delta probes, and `(groupKey, ConfClassId)`
   integer/decimal aggregates (with contributor-label refcounts and `> 64`-
   bucket `EffectiveMask(u, Op)` spill) run once per space in **Tier 1**
   (`mat`); non-commuting operators (`leftJoin`, keyset `topK`, `distinct`)
   resolve per viewer or audience class in **Tier 2**. Undemanded views park at
   zero per-write cost behind timezone- and expiry-aware freshness frontiers,
   autonomous `Rule`s persist eviction-proof §8.9.2 trigger activation journals
   under ceiling-partitioned budgets, co-hosted spaces shard across independent
   Rust worker actors, and **federated servers** combine lease-backed projection
   mirrors (`0` WAN RTT reads, `0.5` WAN RTT delta push) with `1`-RTT shipped
   sub-plan pulls.
5. **Eliminate cold-load waterfalls with server-driven first-screen delivery,
   hybrid Lit UI bindings, and rebaseable optimism.** On cold open of a parked
   space, the server resolves the transitive multi-space first-screen closure in
   one pass—supporting **1-RTT server first-screen bundles**, **server-bound
   slot frames**, and **streaming authenticated HTML + Declarative Shadow DOM
   with inline watermark adoption** so first paint and composer interactivity do
   not wait on multi-hop discovery or cold client `.wasm` boot. Live views bind
   templates and ~120 Lit `cf-*` components via `SlotBindingHandle<T>`,
   `@virtualFor`, zero-commit 60 fps cleared LLM token streaming, client-local
   `session` storage, and `ConfirmedViewState ⊕ Rebase(pending_ring)` (`intentId`
   acknowledgment + server predecessor buffering).
6. **Verify `<TrustedSurface>` gestures at `head` and split branch-global
   revocations from per-branch policy ratchets.** Verify trusted UI gestures in
   `< 50 µs` via Live Point-Witness Read Cone watermarks (`lastChangeSeq <=
   renderSeq`) at `head`, `VerifyReceiptFresh` across spaces, empty-mount
   `UserInput<T>` slots, canonical `DisclosurePayload` digests, §§6.2–6.5
   single-use gesture keys, and top-layer `<dialog>` host chrome (backed by a
   clean CFC §6.3/§18.4 spec update). Separate **Branch-Global `space.sec`**
   (ACLs, grants, nullifiers, post-send `seq' > seq` egress with *then/now*
   intervals, `2f+1` witness quorum anti-rollback) from **Per-Branch
   `DeclaredPolicyRatchet` & `WriteAuthBindings`** across delta-overlay
   branches, keeping Multiplayer User Undo distinct from §8.12.10 Owner Space
   Recovery.

---

## Performance contract and measured baseline

### End-to-end client journey latency targets

Aim for roughly a **100× improvement on workloads dominated by runtime
overhead**, held first to the following user-visible end-to-end budgets
(**median / p95**):

| Journey | End-to-end target (median / p95) | Required interactive & semantic completeness |
| --- | --- | --- |
| **Cold open of an existing `Home` or chat room** | **250 ms / 500 ms** | Measured from navigation to an interactive first screen, starting from a **parked space** and **no cached client data**. `Home` shows the correct profile and selectable rooms; a room shows the latest messages in order with author badges and a working composer. |
| **First-time `Home` creation** | **500 ms / 1.0 s** | Through durable multi-space/piece creation (`Home`, profile, catalog) and a usable onboarding action. |
| **Ordinary shared CRUD (author → second viewer)** | **100 ms / 250 ms** | From the author's gesture to a second viewer seeing the correct committed result, including tally, ordering, or page-boundary changes. |
| **Local feedback to author** | **1 frame (~16.7 ms) / 50 ms** | Synchronous optimistic feedback on the acting client without waiting on a network round trip. |
| **Durable confirmation to author** | **100 ms / 200 ms** | Author receives committed durable acknowledgment (`fdatasync` completed) and settles pending intent state. |
| **Three-viewer convergence** | **150 ms / 300 ms** | All three concurrent viewers hold and render the same committed post-edit state. |

**Mandatory measurement conditions:**
- **Enforced CFC** (`enforce-strict` posture, full boundary and display checks),
- **Real durability** (file-backed WAL with `fdatasync`, never in-memory
  emulation),
- **50 ms client-to-server RTT** (`25 ms` each way injected on transport links),
- **Cold loads** start with the target space **parked** (zero warm in-memory
  operator state on the server) and **zero cached client data** (fresh browser
  storage/cache context),
- **CRUD runs** start with views open across participating viewers,
- **History & off-window invariance:** Hold the visible viewport window fixed
  (for example, `K = 50` cards or messages) and require every target above to
  hold flat as unrelated space history and off-window rows grow from `100` to
  `10,000+`.

### Physical sub-budget decomposition at 50 ms RTT

At `50 ms` client-to-server RTT, network physics dictates the architecture:

- **Shared CRUD (`100 ms` median author → second viewer):** One-way uplink
  (`25 ms`) + one-way downlink (`25 ms`) + second-viewer frame paint (`~16 ms`)
  consumes `~66 ms` before the server executes a single instruction. The entire
  server critical path—ingress decode, CFC verification, handler execution,
  `1× fdatasync` WAL commit, Tier-1/Tier-2 incremental delta propagation, and
  socket write—must fit inside **`≤ 15 ms` median / `≤ 50 ms` p95**.
- **Durable confirmation (`100 ms` median):** Full RTT (`50 ms`) leaves the same
  `≤ 15 ms` median server commit budget plus client reconciliation slack.
- **Cold open (`250 ms` median from navigation, parked space, empty client
  cache):** `1` transport/HTTP round trip (`50 ms`) already consumes `20%` of
  the budget; `4` sequential discovery round trips (`Home` → `wish("#profile")`
  → `RoomCatalog` → `Room` → `AuthorBadges`) would spend `200+ ms` on wire
  latency alone and miss `250 ms` even if compute were instant. Cold open
  therefore requires **zero multi-RTT discovery waterfalls** (`≤ 1` application
  round trip after connection, **`≤ 40 ms` median / `≤ 120 ms` p95** server
  parked-wake + transitive first-screen assembly, and **`≤ 60 ms` median /
  `≤ 150 ms` p95** client paint-to-interactive path).

### Server-only, demand/pull, cross-space, and federated-server targets (`≥ 100×` over `main`)

Client-to-server RTT (`50 ms`) can mask whether the server itself spent `0.2 ms`
or `15 ms`, and headless workloads—autonomous `Rule`s, agent `read_value` and
verb workflows, CLI/API queries, multi-space `Weaver`/`Loom` aggregations, and
cross-server federation—execute **entirely on servers**. Every server-only
regime below therefore carries its own **two-orders-of-magnitude (`≥ 100×`)**
target (**median / p95**), measured with **`enforce-strict` CFC**, **real WAL
`fdatasync` durability** on committing paths, and **invariance as unrelated
space history grows from `100` to `10,000+` rows**:

#### 1. Intra-space server compute & durable commits (zero client RTT)

| Server operation (`N = 100 → 10,000` rows) | Measured on `main` | Target (median / p95) | Improvement & mechanism |
| --- | --- | --- | --- |
| Single-event handler + CFC + Tier-1/Tier-2 IVM wave (compute only) | `14–67 ms` (`Note` `0→128`); `111–210 ms`/wave; `284–891 ms` (`Topics`) | **`≤ 0.2 ms / 0.8 ms`** | `100×–1,000×`; compiled `TypedSSA` + `O(\|Δ_in\| + \|Δ_out\|)` IVM, `0` derived docs. |
| Single-event handler + CFC + IVM + durable WAL commit (`1× fdatasync`) | `14–210+ ms` (multiple SQLite tables + derived commits) | **`≤ 1.5 ms / 4.0 ms`** | `100×+`; single sequential WAL append (`wal_records_per_event == 1`). |
| `100`-event concurrent server burst (`10×10` votes or ingestion batch, durable) | `11.6–28.7 s` (or serving-loop starvation timeout) | **`≤ 25 ms / 60 ms`** (`≤ 0.25 ms`/event) | `> 400×`; single-sequencer ordering (`0` OCC rollbacks) + group-commit `fdatasync`. |
| `2,000`-row 2-hop relational join / `1,184`-row handler walk (unmaterialized) | `67–107 ms` (`eager-link-read`); `111–294 ms` (`plainWalk`) | **`≤ 0.4 ms / 1.0 ms`** | `150×–300×`; descriptor-indexed binary scan + index probe, `0` JSON Schema walks. |
| Wide CFC commit verification (`800` reads, `200` writes, `1,000` entities) | `16–23 ms` (`cfc-prepare-ladder`); `1,079 ms` (`Loom`) | **`≤ 0.1 ms / 0.3 ms`** | `150×–1,000×`; SSA register `(pc_conf, pc_integ)` sidecars + interned `ConfClassId`. |

#### 2. Server demand & pull regimes (all five demand transitions)

| Demand / pull state at read arrival | Measured on `main` | Target (median / p95) | Required resource & scaling invariant |
| --- | --- | --- | --- |
| **`Maintained` pull** (`K = 50` window; `217`-row board summary survey) | `8–31 ms` single `cell:get`; `3.5–5.1 s` (`24.7 MB`) `217`-topic CLI survey | **`≤ 0.1 / 0.4 ms`** (`K=50`); **`≤ 1.5 / 4.0 ms`** (`217` rows, `~40 KB`) | `200×–1,000×`; direct read of maintained Tier-1/Tier-2 slice, `0` schema traversal. |
| **`Parked` pull — freshness frontier hit** (`0` relevant deltas across `10,000` unrelated commits) | Tens to hundreds of ms (staleness / watch validation) | **`≤ 0.02 ms / 0.1 ms`** | `O(1)` comparison of `(boundCapSeqs, remoteFrontiers, policyEpoch, viewerTzBucket, validUntilSec)`. |
| **`Parked` pull — Aspect-posting catch-up** (`50` relevant deltas across `10,000` unrelated commits) | Hundreds of ms to seconds (full dormant subgraph re-run) | **`≤ 1.0 ms / 3.0 ms`** | `> 100×`; replays *only* the `50` Aspect posting-index entries (`O(\|Δ_aspect\|)`), ignoring `10,000` unrelated commits. |
| **`Cold` one-shot unmaterialized pull** (ad-hoc query/aggregate over `1,000` warm rows, `0` prior `mat`) | `300 ms – 5.0 s` (spawns sub-pieces & persists `computed:` rows) | **`≤ 1.5 ms / 4.0 ms`** | `> 200×`; fused streaming binary scan + `ConfClassId` check; **`0` WAL writes, `0` retained heap after return**. |
| **`COLD` parked-space disk wake pull** (`0` server RAM / `0` FDs prior to pull or `Rule` wake) | `5.0 s` (`30`-topic pre-sync) to `21.9–22.8 s` (`Topics` park wake) | **`≤ 15 ms / 40 ms`** | `> 300×`; open store + load pinned `PlanBundle` & `mat` checkpoint + replay tail `seq`s (`0` JS module eval). |

#### 3. Co-hosted cross-space server computations (spaces on the same server / cluster node)

| Cross-space server workload | Measured on `main` | Target (median / p95) | Improvement & mechanism |
| --- | --- | --- | --- |
| `2`-space foreign join or `Statement` + `notice` dereference (both warm) | `30–150+ ms` (JSON serialization + full schema validation per hop) | **`≤ 0.3 ms / 1.0 ms`** | `≥ 100×`; zero-copy in-process MVCC tuple slice + `ConfClassId`/`LabelHash` envelope + lock-free `VerifyReceiptFresh`. |
| Cross-space autonomous `Rule` cascade (Space A write → Space B `Rule` durable commit) | `300 ms – 2.0+ s` (serial multi-wave serving loop + foreign batch) | **`≤ 3.0 ms / 8.0 ms`** (`≤ 0.5 ms` compute-only) | `> 100×`; direct Cross-Space Transport Outbox wake across independent per-space Rust actors + `2×` WAL syncs. |
| Wide multi-space fan-out pull (`M = 100` co-hosted spaces, e.g., `Weaver` / `Loom` root summary + CFC labels) | `4.2–6.3 s` p50 / `36.5 s` p90 / `301 s` max (`93` spaces; [Weaver label reads](../history/development/performance/2026-10-18-weaver-family-root-label-reads.md)) | **`≤ 5 ms / 15 ms`** (warm); **`≤ 40 ms / 100 ms`** (`100` spaces `COLD` on SSD) | `~500×–1,000×`; parallel fan-out across per-space native worker actors (eliminating single-worker head-of-line queueing). |

#### 4. Federated cross-server computations (spaces on different servers, **`50 ms` inter-server WAN RTT**)

| Federated multi-server workload (`50 ms` inter-server WAN RTT) | Naive / current chatty multi-RTT cost | Target (median / p95) | WAN round-trip budget & mechanism (§4.4) |
| --- | --- | --- | --- |
| **`Maintained` federated join read** on Server 1 (within active authority lease) | `150 ms – 3+ s` (remote read/watch refresh + schema walks) | **`≤ 0.5 ms / 1.5 ms`** | **`0` WAN RTTs on read**: evaluates locally against Server 1's grant-leased projection mirror of Space B. |
| **Remote write on Server 2 → federated `Maintained` view or `Rule` durable commit on Server 1** | `2–15+ s` (multi-RTT watch invalidation + full-doc fetch + serving wave) | **`≤ 30 ms / 65 ms`** | **`0.5` WAN RTT (`25 ms`)**: Server 2 pushes binary Z-set + `§4.6.4.1` label delta over persistent mTLS/QUIC stream + `≤ 5 ms` compute/WAL. |
| **One-shot `Cold` or `Parked` delta pull across `1..20` spaces on `K` remote servers** (including multi-hop joins on remote hosts) | `5–30+ s` (`10–50` sequential link/schema WAN RTTs + multi-MB doc dumps) | **`≤ 55 ms / 90 ms`** (warm remote); **`≤ 70 ms / 130 ms`** (`COLD` parked remote) | **`1.0` parallel WAN RTT (`50 ms`)**: Server 1 ships `SubPlanProjection` + `frontierCursor` in parallel to `K` servers; intra-server hops join remotely before reply (`~100×–300×` faster). |
| **Federated `VerifyReceiptFresh` / two-authority fenced commit** (CFC §8.2.5) | Unbounded / multi-second serial handshakes | **`≤ 55 ms / 100 ms`** | **`1.0` parallel WAN RTT (`50 ms`)** lock-free guard/freshness check across all referenced remote authorities + local `fdatasync`. |

### Where time and memory go today

Measurements taken at commit `06aae87ec3` on an idle 18-core Apple M5 Max
(`Deno 2.9.8`, recorded in
[the December 2026 baseline](../history/development/performance/2026-12-08-in-process-benchmark-baseline.md))
alongside production and integration profiles show why current architecture
misses these budgets by `20×–1,000×`:

| Workload | Measured on `main` | Primary structural tax |
| --- | --- | --- |
| Raw `memory/v2` engine read (`256` docs) / `100` raw writes + commit | `1.3 ms` (`~5 µs`/doc) / `10.5 ms` | Baseline SQLite I/O is fast; `90%+` of runtime cost sits *above* raw storage. |
| `100` `Cell.set()` transactions / `100` cell sink deliveries (with schema) | `113.7 ms` / `224.5 ms` | Per-read/write recursive JSON Schema traversal, link envelope probes, `deepFreeze`, and `hashOf`. |
| Handler walking `74` / `296` / `1,184` rows (`plainWalk`) | `15.0 ms` / `40.7 ms` / `111.2 ms` (`294 ms` full dispatch) | User JS takes `0.21 ms`; runtime re-walks the collection `4–5×` against JSON Schema. |
| Note create + remove at `0` / `32` / `128` listed notes | `14.2 ms` / `27.7 ms` / `66.9 ms` | `O(N)` parent array rewrite, schema re-traversal, and sub-piece coordination. |
| CFC `prepare` (`P=8` → `P=200` written paths, `R=800` reads) | `3.5 ms` → `23.0 ms` | Un-interned JSON atom comparisons, per-commit read-journal walks, canonical activity digesting. |
| Pattern module compile + eval / ESM verify (`450 KB`) / SES callback | `117.6 ms` / `71–84 ms` / `230–355 µs` | Re-parsing emitted JS on load and crossing SES realm/proxy wrappers per callback. |
| `FabriChat` setup (`home cold` / `home warm` / `room` / `reopen`, served in-process, `0 ms` RTT) | `16.7 s` / `5.7 s` / `4.3 s` / `2.1 s` | Per-row sub-piece instantiation (`5,504` VDOM sinks and `190` commits on a 30-message load; [room cold-load phases](../history/development/performance/2026-10-16-fabrichat-room-cold-load-phases.md), [sink census](../history/development/performance/2026-10-17-fabrichat-render-sink-census.md)). |
| `LunchPoll` burst (`10×10` votes; `3` voters × `12` recasts served) | `11.6 s` (`1,608` rejected commits, server-exec off; crashes on) / `979 ms` (`2.69 GiB` RSS, `3` voters) | Clients/server persist derived tallies and VDOM documents; `111 ms` per serving cycle ([work census](../history/development/performance/2026-10-21-served-vote-work-census.md)). |
| `Topics` board (`217`-topic CLI survey; historical list-board seed `100` items; cold park wake) | `3.5–5.1 s` (`24.7 MB`, `20,039` docs); `274 s` & `2.6 GB` (list board); `21.9–22.8 s` wake | `57 KB`/topic metadata & persisted `computed:` rows ([CLI board cost](../history/development/performance/2026-09-cf-cli-topics-board-cost.md), [write storm](../history/development/performance/2026-10-07-topics-space-write-storm.md)). Newer `main` (`93e7cf5ed0`) indexes membership in SQL (`LIMIT 50`) and serves as the live Phase 0 control. |
| `Weaver` `93`-space family root (`cell:get` / `cell:getCfcLabel`) | `4.2–6.3 s` p50 / `22.8–36.5 s` p90 / `301 s` max | Handler takes `3–8 ms`, waiting behind `5–76 s` synchronous stalls on one serial worker holding `93` spaces ([Weaver label reads](../history/development/performance/2026-10-18-weaver-family-root-label-reads.md)). |

#### Measured heap, WebAssembly linear memory, and SQLite disk footprint (`runHeapProfileSlice`)

Measured on Apple M5 Max (`Deno 2.9.8 --v8-flags=--expose-gc`, double full
mark-sweep-compact GC around every phase):

| Subsystem / scale (`K = 50` viewport) | Measured (`@commonfabric/compiled-runtime`) | `main` baseline / budget comparison |
| --- | --- | --- |
| Shared `compiled_runtime_core.wasm` binary & steady-state linear memory arena | `126.56 KiB` (`129,597 B`) binary; `1,152 KiB` (`1.125 MiB`) arena; **`0 B` growth** across `10,000` handler calls; `10.08 KiB` V8 wrapper | `< 128 KiB` binary budget; `0` per-call arena leaks |
| Client `RebaseableOptimisticClient` (`K = 50` confirmed rows + `4` pending intents) | `8.35 KiB` (`N=100`) → **`5.88 KiB` (`N=1,000`)** → **`5.89 KiB` (`N=10,000`)** | **`O(K)` invariant** (`1 B` delta across `1,000 → 10,000` rows) |
| Server checkpoint-woken `HOT`/`PARKED` space (`max(4K, 256)` bounded `mat` checkpoint) | **`578.3 KiB` (`N=100`)** → **`475.4 KiB` (`N=1,000`)** → **`506.5 KiB` (`N=10,000`)** (`79.5 KiB` checkpoint) | **`O(K)` invariant** (`~0.49 MiB` server heap at `N = 10,000`) |
| Server full unpruned `HOT` `mat` (all `N` decoded rows cached in `scan` + `top_k` `Map`s) | `440.0 KiB` (`N=100`) → `1.35 MiB` (`N=1,000`) → `13.17 MiB` (`N=10,000`, `~1.35 KiB`/row) | Dropped to `10.10 KiB` on `parkCold()` and `506.5 KiB` on checkpoint wake |
| On-disk SQLite footprint (`.sqlite` + `-wal`, `0` `computed:` / `[UI]` VDOM docs) | `188.0 KiB` (`N=100`) → `1.02 MiB` (`N=1,000`) → **`8.98 MiB` (`N=10,000`, `~941 B`/row)** | vs. `24.7 MB` (`20,039` docs) for `217` topics on `main` |
| `217`-topic CLI summary survey & `1,000`-row `Cold` one-shot pull | **`20.35 KiB` wire** (`151.4 KiB` V8 payload); `Cold` pull writes **`0` WAL records** (`0` retained `mat`) | **`1,213×` smaller wire** than `24.7 MB` on `main` |
| `SplitCfcEngine` across `10,000` labeled rows (`16` CNF classes, `32` integrity chains, boundary ceilings separated) | **`308.3 KiB` (`315,712 B`)** total retained V8 heap (**`31.57 B`/row** incl. `80 KB` `Uint32Array` columns) | Replaces `10,000` per-cell un-interned JSON label trees |
| `LunchPoll` `100`-vote concurrent recast burst (`N = 10,000` votes + `3` active viewers) | `35.55 MiB` pre → `48.57 MiB` peak → **`35.45 MiB` post-GC (`0 B` net leak)**; **`247.4 MiB` process RSS** | vs. **`2.69 GiB` (`2,888 MB`) RSS** on `main` (`11.1×` lower RSS) |
| `100`-space co-hosted `CoHostedActorPool` (`3,200` summary rows across `100` SQLite spaces) | **`1,010.0 KiB` total `COLD` (`10.10 KiB`/space, `0` FDs)**; **`5.48 MiB` total `WARM` (`56.1 KiB`/space)** | Supports thousands of parked spaces per worker GB |

#### Measured self-contained pure-`.tsx` application benchmarks (`runFaithfulPatternsBenchmark`, zero host app code)

Measured on Apple M5 Max (`7` warm samples per operation, SQLite WAL on disk,
`strictWasmIsolation: true`, mechanically enforced by
`runtime/compiled-runtime/test/purity-gate.test.ts` with zero use-case-specific
code in `rust/`, `src/`, `demo/server.ts`, or `demo/ui-html.ts`):

| Pure `.tsx` workload (`SpaceHost` + Safe-Rust `.wasm` + `DemandIvmEngine`) | Measured median | Scaling & isolation invariant |
| --- | --- | --- |
| Ahead-of-time compile + `.wasm` `PlanVerifier` across all `6` `.tsx` modules (`276.1 KB` source) | **`111.9–137.6 ms` compile**; **`15.2–18.2 ms` verify** | `117` `.wasm`-verified `TypedSsaFunction`s (`15` `profile-home`, `23` `topics`, `5` `topic-detail`, `21` `lunch-poll`, `8` `fabrichat-manager`, `45` `fabrichat-room`), **`0` `LegacyCompartmentNode`s** |
| `Topics` `K = 50` active board open (`250 → 1,257` synthetic & `4,222 → 5,229` local board) | **`0.241 ms` (`4,222` topics) → `0.156 ms` (`5,229` topics)** (`0.253 → 0.174 ms` synthetic) | Strictly **`O(K)` history-invariant** across `+1,000` older archived topics (`13,161` comments, `3,861` links, `4,529` crossrefs) |
| `Topics` detail open (`top/45`, `59` comments + `11` links) & `top/42` inbound hub backlinks | **`326–333 µs` detail** (`132–154 µs` cached); **`39.4–46.2 µs` backlinks** | CFC §8.17 `fail` refuses non-`team-eng` viewer on mixed strata; `cleared` filters and emits `SkipAuditRecord` |
| `Topics` live `.wasm` `submitTopic` (`top/251` / `top/4223` + Thompson NFA `@top/N` mentions + WAL) | **`1.08 ms`** (`250`-topic DB) / **`3.15 ms`** (`4,222`-topic `417 MiB` SQLite WAL) | Unforgeable `callerDid` / `spaceDid` / `nowMs` / `nowIso` `systemBindings` + cross-space `WishedProfiles` check |
| `Cozy Lunch Poll` single `.wasm` `castVote`, `10×10 = 100` vote burst, & `10,000`-vote civil-day rollover | **`0.431 ms` vote**; **`45.6–59.4 ms` `100`-vote burst** (`0.436–0.529 ms`/vote); **`0.586 ms` `10k` rollover** | **`195×–254×` faster** than `11.6 s` on `main`; 100% `GraphIr` tallying, ranking, winner derivation, and `.wasm` Hinnant `civil_from_days` (**`0` WAL writes** on midnight rollover) |
| `FabriChat` `K = 50` room open (`N = 100` vs `N = 10,000` msgs) & `ProfileHome` `.uhot` `Inbox` | **`0.325–0.496 ms` @ `10,000` msgs** (vs. `0.455–0.674 ms` @ `100` msgs) | Narrow-waist `topK(50)` + `O(1)` `tupleResolver` before 5-way `leftJoin`; `.wasm` Unicode grapheme + `Extended_Pictographic` single-emoji check |

```mermaid
flowchart TD
  SRC["Legal TypeScript + JSX (pattern / computed / handler + Relation / Statement / Rule)"] --> COMP["Untrusted AOT Compiler (oxc_parser + warm tsgo, <15 ms)"]
  COMP --> BUNDLE["Content-Addressed PlanBundle (GraphIR + TypedSSA + UiSurfaceManifest + Legacy Nodes)"]
  BUNDLE --> VER["Trusted Linear-Time Plan & Flow Verifier (~2k LOC Rust, <1 ms)"]
  VER --> VM["Zero-Unsafe Safe-Rust SSA Bytecode VM (~3k LOC, ~100 ns load) & Per-Space Actor"]
  VM <--> CFC["Split Interned CFC Adapter (ConfClassId + IntegRecord Slices + TrustGate -> Spec Kernel)"]
  VM <--> IVM["Demand-Driven IVM (Tier-1 MVCC Join Probes & EffectiveMask + Tier-2 Keyset/LeftJoin)"]
  VM <--> FED["Cross-Space & Federated Mesh (Zero-Copy Local Actors | QUIC Leased Mirrors & 1-RTT SubPlan Pulls)"]
  VM <--> STORE["TupleStore (Phase 0: SQLite WITHOUT ROWID | Production: Single-WAL MMR + 4-Tier Slotted Store + LtHash)"]
  VM <--> UPART["Per-User Partitions (Confidential Statements + Isolated userSeq + Sponsored Rules)"]
  VM <--> SEC["Branch-Global space.sec (Then/Now ACLs, Nullifiers, Post-Send Egress, 2f+1 Quorum)"]
  IVM --> COLD["Server First-Screen Assembler (1-RTT Closure / Bound Slot Frames / Streaming Auth DSD HTML)"]
  IVM --> DELTA["Binary View-Z-Set Delta Stream + Zero-Commit 60fps Cleared LLM Token Sideband"]
  COLD --> CLI["Client Replica (One Shared VM .wasm + Confirmed State + Rebaseable Pending Ring + Local Session)"]
  DELTA --> CLI
  CLI --> DOM["Hybrid UI Bridge (Template Holes + Lit cf-* SlotBindingHandle + @virtualFor + Sealed cf-iframe)"]
  DOM --> TRUST["Trusted Host Chrome (Top-Layer Dialog + Live Witness-Cone Verification at head)"]
  TRUST --> VM
```

---

## 1. Authoring surface, compiler pipeline, and safe-Rust SSA execution

### 1.1 Legal TypeScript authoring with static plan lowering

Restricting pattern code does not speed up Common Fabric by making pattern
functions run faster—pattern code is already `< 3%` of CPU. It speeds up Common
Fabric by letting the runtime know **every relation schema, dependency edge,
view template, and CFC label derivation without executing JavaScript**.

An automated AST lowering census (`runPatternCorpusCensus`) across `289`
non-test pattern modules (`2,114` callbacks and bodies: `1,367` reactive
`computed`/`lift`/`derive` callbacks, `677` `handler`/`action` callbacks, and
`70` stateful `pattern` bodies) under `patterns/system`, `patterns/product`,
`patterns/apps`, `patterns/examples`, and `patterns/showcase` confirms that
**`95.79%` (`2,025 / 2,114`)** lower directly without a
`LegacyCompartmentNode` (`1,951` declarative `GraphIR` callbacks plus `74`
fuel-metered `TypedSSA` local-loop/let callbacks). Only `23` (`1.09%`) perform
durable `Cell` writes inside reactive callbacks, and **zero** pattern modules
use `eval`, `Proxy`, `async`/promises, or timers—all `66` `legacy-compartment`
sites consist solely of `Date.now()` (`60`) and `Math.random()` (`6`), which
auto-lower inside deterministic handlers to `event.timeSec * 1000` and
`seeded_rand_u64` to reach **`98.91%` (`2,091 / 2,114`)** direct lowering.

The authoring language therefore stays **legal TypeScript and JSX**:
- Authors import `pattern`, `computed`, `handler`, `Relation`, `Statement`,
  `Rule`, and capability phantom types (`ComparableCap`, `ReadCap`, `WriteCap`,
  `StreamCap`) from `"commonfabric"`, keeping full `tsgo`/LSP IDE support,
  `deno fmt`, and LLM pretraining fluency. We depart from legal TypeScript
  syntax only if a measured capability or performance cliff proves a major gap.
- **`Cell` stays the external composition interface** across independently
  authored patterns: a cell provides stable causal identity, a schema contract,
  and an authority boundary, without requiring a backing JSON document,
  scheduler node, or materialized value per intermediate step.
- **Two-stage ahead-of-time compilation (`< 15 ms` incremental):**
  1. *Frontend (`oxc_parser` + persistent warm `tsgo` daemon):* Type-checks
     against a compact `fabric-stdlib.d.ts` (`< 1,500` lines, omitting
     `28,000+` lines of `dom.d.ts`) and per-module `.fabi` interface summaries,
     evaluating the top-level `pattern()` graph construction once at compile
     time.
  2. *Backend:* Emits a signed, content-addressed **`PlanBundle`** containing
     `GraphIR` (relational schemas, set-oriented sub-plan application, reactive
     operators, outboxes, rules, `UiSurfaceManifest` templates, and static label
     equations) and **`TypedSSA`** bytecode for scalar functions and handlers.

### 1.2 Untrusted compiler, `~2k`-LOC verifier, and zero-`unsafe` safe-Rust SSA VM

Rather than compiling every pattern to WebAssembly and pulling Wasmtime +
Cranelift (`~350k–500k` LOC, cold JIT compilation latency, `4 GB` guard-page
virtual memory reservations, and recurring JIT sandbox-escape CVEs) into the
server and enclave trusted computing base (TCB):

- **Untrusted compiler, trusted linear-time Plan Verifier (`~2k` LOC safe Rust,
  `< 1 ms`):** Before installation, the verifier checks SSA register types,
  capability provenance (no string/number/hash-to-reference coercion, no space
  enumeration), fuel bounds, handler read/write set covers, and conservative or
  spec-derived flow-label equations (acting as the trusted flow-precision
  component under CFC §8.9.1).
- **Zero-`unsafe` safe-Rust SSA Bytecode VM (`~3k–4.5k` LOC, `~100 ns` plan
  load):** Executes verified `TypedSSA` directly over descriptor-indexed binary
  tuples, kernel-owned opaque capability slot tables, an in-transaction
  write-back overlay (preserving read-your-own-writes inside loops and rolling
  back both tuple writes and `allocate_seq` counter allocations on turn fault),
  and lightweight SSA register `(conf_id, integ_ref)` sidecars with explicit
  `pc_push` / `pc_pop` instructions. Every core Rust module (`core_types`,
  `verifier`, `vm`, `lthash`) enforces `#![forbid(unsafe_code)]`; under Rust
  Edition 2024, only the outer WASM `cdylib` symbol shim uses
  `#[unsafe(no_mangle)]` over safe arena byte buffers with zero raw pointer
  dereferences.
  - On the **server / enclave**, the VM runs natively inside the Rust space
    worker crate with canonical `f64` NaN normalization and zero GC pauses.
  - In the **browser**, that exact Rust VM compiles once into **one shared,
    immutable, Cache-API-pinned `.wasm` engine (`< 128 KiB` uncompressed,
    `~0.64 ms` cold instantiation)** that loads `2–15 KB` `PlanBundle` bytecode
    blobs in microseconds—avoiding `10–30` separate `.wasm` module
    instantiations on composite screens like `Home` or `Loom`.
  - A **canonical Reference Interpreter** defines the single ground-truth
    semantics for replay verifiers and differential optimizer testing.
- **Per-callback Legacy Compartment Nodes:** Any `lift` or handler body that the
  compiler cannot yet lower becomes an explicit `LegacyCompartmentNode` inside
  `GraphIR`, executing inside SES over declared read/write schemas with
  conservative all-input join labels. Existing patterns run on day one and
  accelerate automatically as legacy nodes are eliminated.

### 1.3 Language boundary and pinned deterministic intrinsics

| Excluded construct | Why excluded | Expressible replacement |
| --- | --- | --- |
| `eval`, `Function`, dynamic `import()`, `Proxy`, prototype mutation | Defeats static `PlanBundle` verification and code identity | `compilePattern` sink returning a verified `PlanCap`, mounted via `DynamicInstantiate` |
| Shared mutable heap aliasing, mutable module globals, class inheritance | Breaks deterministic replay and sidecar provenance | Discriminated unions, plain records, `Relation`/`Statement` tables, and pure local mutation of unescaped `Array`/`Map`/`Set` values |
| `any`, unchecked `as unknown as T`, arbitrary unindexed dynamic keys | Forces runtime JSON Schema walks and hides CFC paths | Static schemas, `KeyedMap<K, V>`, `@openUnion` wildcard arms, and `decodeJson<T>() -> Result<T, DecodeError>` |
| `async`/`await`, Promises, timers, `Date.now()`, `Math.random()` | Opens timing channels and breaks replay | `QueryOutbox`, `CommandOutbox`, quantized `#now/N`, `event.timeSec`, and event-ID-bound seeded entropy |
| Unbounded loops/recursion, backtracking regex lookaround/backrefs | Risks non-termination or `ReDoS` stalls on shared workers | Fuel-metered loops/recursion, `BoundedFixpoint(maxDepth)` reachability, and linear-time RE2 regex intrinsics |
| Reactive computations (`computed`/`lift`) that perform writes | Causes hidden write amplification and race storms | Inverse `Statement` queries, schema migrations, keyed derived views, or declared `Rule`s |

**Pinned deterministic host library (`execution_profile_cid`):**
- *Dual-indexed UTF-8 strings:* Stored tuples hold UTF-8 with a 1-bit `is_ascii`
  flag (`O(1)` UTF-16 offset equivalence for `> 95%` of strings) plus
  `str_*_utf16` intrinsics preserving exact UTF-16 code-unit offsets for
  collaborative text edits (`SharedNote`) without V8 copies.
- *Linear-time regexes, Unicode, URL, and calendar tables:* Rust NFA/DFA regexes
  (`O(|pattern| + |text|)`, supporting dynamic data-authored rules in
  `self-improving-classifier`), `is_rgi_emoji` (`~15 KB` trie), WHATWG URL
  parsing, and `Temporal` calendar/timezone math evaluated against
  content-addressed `UnicodeDataHash` and `TzdbSnapshotHash` snapshots pinned in
  the space manifest.
- *Replay-stable child allocation & broker entropy:* Dynamic child creation keys
  identity on `(parentInstance, commandId, allocationSite, replayOrdinal)` so
  retrying after human `topic_number` contention preserves child identity.
  Commands requiring randomness (`Card Piles` multi-pile shuffles) consume a
  labeled entropy seed reserved once against the admitted `eventId` (retries or
  aborted re-evaluations never draw a second seed).
- *First-class TCB LLM/Agent service & `CommandOutbox`:* `llmDialog`,
  `generateObject`, and `agent()` leases run as TCB outbox state machines with
  `schemaSanitizePromptInjection` (CFC §8.10.5), turn-local `{ "@cap": slotIdx }`
  handle tables attaching `Caveat("prompt-influence")` on tool selection
  (§6.4.2.1), `observationCeiling` bounds (§8.17.3), and **zero-commit 60 fps
  cleared WebSocket token streaming** directly to cleared `<cf-chat>` clients
  (pattern code sees only `{ status: "pending" }` until the single settlement
  commit, leaking zero token-timing clock). Bidirectional OAuth connectors
  enqueue synchronous `CommandOutbox` intents injected post-commit by the host
  credential vault.
- *Per-tuple fault quarantine:* Fuel exhaustion inside a per-row `GraphIR`
  projection quarantines only that row under its `ConfClassId` without killing
  board-wide views. Cross-space reads expose `RemoteState<P>` (`"ready" |
  "pending" | "unavailable"`), normalizing missing, timed-out, and CFC-denied
  targets.

---

## 2. Capabilities, timing contract, and relational statements

### 2.1 Object-capability references and external identifier boundaries

References are unforgeable kernel capability slots (`ComparableCap<T>`,
`ReadCap<P>`, `WriteCap<T>`, `StreamCap<Event, Result>`). Pattern bytecode never
reads raw `128`-bit entity IDs, cannot enumerate a space's entities, and can
only narrow rights:

- **Unguessable causal IDs & session handle tables (CFC §17.1):** Entity IDs
  derive deterministically at commit from a keyed function of a per-space
  secret, `eventId`, and creation ordinal. On the client wire, references travel
  as session-bound handles; the server refuses any event referencing a handle
  not delivered to (or created by) that session before any handler runs. Cross-
  space references store a `grantId` checked on every dereference.
- **Selection-taint and equality propagation (CFC §8.2.4, §8.13.5, §10):**
  Filtering, joining, or ranking with predicate/order confidentiality `S`
  attenuates emitted capability columns (`cap.linkConf := joinConf(cap.linkConf,
  S)`). Comparing two `ComparableCap` handles (`capEq`, `capSameSpace`, or `Map`
  keying) taints the result with `a.linkConf ⊔ b.linkConf`; `Opaque<Ref>`
  forbids equality entirely.
- **Explicit external identifier boundaries:**
  1. *Natural keys (`top/42`, slugs, emails):* Plain data resolved only through
     an explicit `DirectoryCap<Key, Ref<T>>` that enforces hit/miss
     indistinguishability, taints the `Option` discriminant with `keyConf ⊔
     directoryConf`, and confines unique inserts per §2.4.
  2. *Tag discovery (`wish`):* Queries a bounded directory capability supplied
     by the user's Home or space (`idx_wish_catalog`), testing cached structural
     projectability `(writerLayoutId, readerDemandId)` in `O(1)`.
  3. *Outside locators & webhooks:* External IDs (`{ system: "gmail", id }`)
     never convert to fabric references; split-mint connector ingestion
     neutralizes link-shaped JSON keys as inert text and stamps `IngestedFrom`
     provenance. Public `IngestChannel` webhooks authenticate bearer/signature
     proofs and append low-integrity records to one bound ingress relation
     (§5.6.1).
  4. *Space-local string tokens (`keyOf(ref)`):* One-way keyed tokens usable as
     local map keys (`LunchPoll` voter keys) that cannot convert back into
     references.

### 2.2 Convergent reactivity and timing side-channel contract

Extending [`TIMING_SIDE_CHANNELS.md`](../specs/sandboxing/TIMING_SIDE_CHANNELS.md)
across compiled plans, replication, and effect outboxes:

1. **Confluence and wave-atomic release (CFC §9.4 Assumption 6):** Pure
   functions have no clock, entropy, I/O, or shared mutable state, and evaluate
   in deterministic plan order under fixed fuel budgets. Wave outputs release
   only after wave completion, making transient intermediate states
   unobservable.
2. **Coarse causal time & fuel noninterference:** `event.timeSec` freezes to a
   `1 s` grid across an entire causal chain; views consume logged `#now/N`
   ticks (`≥ 1 s`). Remaining fuel is hidden from pattern code; once a handler
   branches on a secret, writes to lower-confidentiality targets are refused so
   fuel exhaustion cannot act as a 1-bit termination oracle.
3. **Root-domain ingress shaping:** Intra-space gestures allow a small human
   burst and then shape sustained delivery (~1 Hz, bounded queue `256` with
   same-field edit coalescing) aggregated per `(spaceDid, rootPieceUid,
   authorityDomain)`—never per child stream (closing multi-stream oscillator
   amplification, W3, and backlog timing oracles, W4).
4. **Quantized outbox release & plan-static fixed delay:** External sink
   requests leave only from committed outbox records on ticks of period `t`,
   bounding timing leakage to `log2(1 + W/t)` bits for wave budget `W`. When the
   static plan shows a wave can mix data that does not flow to a sink, the
   compiler marks that sink for fixed-delay release at `waveStart + W` (`0` bits
   leaked; unmixed plans pay zero delay). Sink `pending` slots carry
   gate-exchanged request confidentiality (§5.2.1) and sanitized errors
   (§5.4.2).
5. **Isolated partition sequence counters:** `space`, each `user` partition, and
   client `session` storage maintain independent sequence numbers, so private
   per-user writes never advance a counter another member can observe.

### 2.3 Records, multi-issuer Statements, and named discovery universes

- **`Relation<T>` (Owned Records):** Single-owner typed tuples written under the
  relation's `writeAuthorizedBy` policy. Ordered collections assign fractional
  or sequencer-monotonic order keys per row so appending or inserting never
  rewrites sibling rows.
- **`Statement<R>` (Stand-Off Claims & Aspects):** Multi-issuer rows stored in
  the **issuer's** authority domain and keyed by
  `(subjectCap, targetCap, issuerPrincipal, statementId)`. Two issuers asserting
  the same edge store independent rows so one issuer retracting leaves the
  other's claim intact. Committing a statement enforces reference-taint
  inclusion (`existenceConf >= pc ⊔ subject.refConf ⊔ target.refConf`, §8.2.4).
- **Named universes, `accepted(by:)`, and cross-space `notice`s:** Possessing a
  `ComparableCap` never grants an ambient global list of everyone referencing
  that entity. Every backlink, membership, or aspect query reads explicitly
  bound statement-collection capabilities (a **named universe**) filtered by a
  reader acceptance rule (`accepted(by: ...)` over issuer integrity). For
  relations declared `announced` across spaces, Space A sends Space B a
  policy-admitted, rate-bounded **`notice(target, shapeHash, grantBackedRef)`**
  whenever the statement's existence label permits disclosure to B's readers;
  existence-confidential statements stay unannounced in the issuer's partition
  and union locally only for authorized readers. Depth-1 acyclic **Trait Adapter
  Views** let patterns project existing records into structural traits
  (`EntityBadge`, `Mentionable`) retroactively without mutating the source
  pattern.
- **Compile-time `skipPolicy` & DoS-safe confidential routing (CFC §8.17):**
  Every `StatementDef` / `AspectDef` declares `skipPolicy: "forbidden" |
  "audited"` and `sharedPartitionMaxExistenceConf` (defaulting to
  `Space(currentSpace)`):
  - Closed authoritative relations (such as approval gates) set
    `skipPolicy: "forbidden"`, restricting reads to `rowMode: "fail"` so no
    secret veto can ever be skipped.
  - Statements whose existence confidentiality does not flow to
    `sharedPartitionMaxExistenceConf` (such as `User(Alice)` personal notes or
    bookmarks) route physically to the issuer's isolated **per-user partition**
    (`userSeq`), preventing an unprivileged member from inserting a private row
    into a shared table to force `fail`-mode refusals or 1-bit existence
    oracles. (`sharedPartitionMaxExistenceConf` acts strictly as the partition
    routing gate and is never stamped onto a row's `declared` label, keeping
    `Public` statements genuinely public inside a space-max partition.)

**CFC §8.17 two-viewer truth table (1 shared `Space(Board)` edge + 1 private
`User(Alice)` edge):**

| Query mode | Alice receives | Bob (`Space(Board)` only) receives | Output label carried | Audited existence release? |
| --- | --- | --- | --- | --- |
| Ordinary `count` (`rowMode: "fail"`, default, over union universe) | `2` | **Refusal** (withheld; never silently returns `1`) | `Space(Board) ⊔ User(Alice)` (CNF join + hereditary meet) | No |
| Shared-universe `count` (querying shared board collection only, §8.17.4) | `1` | `1` | `Space(Board)` | No (private partition outside queried universe) |
| Explicit `clearedCount` (`rowMode: "cleared"`, requires `skipPolicy: "audited"`) | `2` | `1` | Alice: `Space(Board) ⊔ User(Alice)`; Bob: `Space(Board)` | **Yes** — policy permission + §8.17.2 runtime skip audit |

```ts
// Shown at module scope.

declare const COMPARE_RIGHT: unique symbol;

/** Identity-only handle permitting equality joins and stand-off statements. */
export interface ComparableCap<T> {
  readonly [COMPARE_RIGHT]: T;
}

/** Stand-off aspect contract governing cardinality and CFC §8.17 skip mode. */
export interface AspectDef<
  Target,
  Payload,
  Cardinality extends "one" | "many",
  Skip extends "forbidden" | "audited" = "forbidden",
> {
  /** Stable relation identifier within the plan manifest. */
  readonly aspectName: string;
  /** Whether the reader joins one issuer-scoped row or a multi-issuer set. */
  readonly cardinality: Cardinality;
  /** Compile-time CFC §8.17 row-skip permission. */
  readonly skipPolicy: Skip;
  /** Phantom type witness binding target and payload schemas. */
  readonly witness?: { readonly target: Target; readonly payload: Payload };
}

/** Provenance-carrying envelope for a joined stand-off aspect value. */
export interface Provenanced<T> {
  /** Aspect payload fields, each retaining its own column label record. */
  readonly value: T;
  /** Authenticated principal DID of the statement issuer. */
  readonly issuerDid: string;
  /** Content hash of the verified PlanBundle that wrote the statement. */
  readonly planHash: string;
}

/** Set-oriented relational query supporting provenance-exact aspect joins. */
export interface RelationQuery<Row> {
  /** Left-joins at most one stand-off aspect from an accepted issuer scope. */
  withAspect<
    K extends string,
    Target,
    Payload,
    Skip extends "forbidden" | "audited",
  >(
    alias: K,
    aspect: AspectDef<Target, Payload, "one", Skip>,
    options: { readonly accept: "currentUser" | "spaceOwner" },
  ): RelationQuery<
    Row & { readonly [P in K]: Provenanced<Payload> | undefined }
  >;

  /** Left-joins multi-issuer aspects under a type-checked §8.17 row mode. */
  withAspects<
    K extends string,
    Target,
    Payload,
    Skip extends "forbidden" | "audited",
  >(
    alias: K,
    aspect: AspectDef<Target, Payload, "many", Skip>,
    options: {
      readonly accept: "anySpaceMember" | "spaceOwner";
      readonly rowMode: Skip extends "audited" ? "fail" | "cleared" : "fail";
    },
  ): RelationQuery<
    Row & { readonly [P in K]: ReadonlyArray<Provenanced<Payload>> }
  >;
}

interface DonutRecipe {
  readonly id: ComparableCap<DonutRecipe>;
  readonly glazeName: string;
  readonly fryTempCelsius: number;
}

declare const BakerTastingNote: AspectDef<
  DonutRecipe,
  { readonly privateNote: string; readonly stars: number },
  "one",
  "audited"
>;

declare const KitchenAllergenCheck: AspectDef<
  DonutRecipe,
  { readonly cleared: boolean; readonly inspectorNote: string },
  "many",
  "forbidden"
>;

/**
 * Joins base donut recipes with personal tasting notes and mandatory allergen
 * checks without mutating `DonutRecipe` or contaminating its integrity.
 */
export function buildRecipeSheet(
  recipes: RelationQuery<DonutRecipe>,
): RelationQuery<
  DonutRecipe & {
    readonly myNote:
      | Provenanced<{ readonly privateNote: string; readonly stars: number }>
      | undefined;
    readonly allergenChecks: ReadonlyArray<
      Provenanced<{
        readonly cleared: boolean;
        readonly inspectorNote: string;
      }>
    >;
  }
> {
  return recipes
    .withAspect("myNote", BakerTastingNote, { accept: "currentUser" })
    .withAspects("allergenChecks", KitchenAllergenCheck, {
      accept: "spaceOwner",
      rowMode: "fail",
    });
}
```

Base columns (`glazeName`) preserve `DonutRecipe`'s untouched confidentiality
and `AuthoredBy` integrity; passing `{ rowMode: "cleared" }` on
`KitchenAllergenCheck` is rejected at compile time; and joined aspect presence
carries `left.rowConf ⊔ left.id.refConf ⊔ statement.existenceConf`.

---

## 3. Storage engine, split interned CFC, and verifiable log

### 3.1 Two-stage `TupleStore` architecture

All execution, IVM, and CFC machinery sits above a narrow `TupleStore` trait:

1. **Stage A — SQLite WAL `WITHOUT ROWID` backend (Phase 0 control & legacy
   cutover):** Clusters `cur` (head binary tuples), `hist` (retained superseded
   base rows), `idx` (declared covering indexes carrying existence/key labels),
   `refin` (automatic inverse-reference index on every capability column),
   `notice`, `log`, `ckpt`, `label`/`integ`, `mat` (disposable caches), and
   monotone authority tables (`grant`, `claim`, `egress`, `outbox`). Preserves
   existing backup operational tooling, `cf inspect`, and atomic cutover for
   legacy patterns using the `SqliteDb` (`db.exec` + cell) sidecar contract.
2. **Stage B — Native Single-WAL BLAKE3 MMR + 4-Tier Slotted Store (production &
   confidential enclaves):**
   - **Single atomic BLAKE3 MMR WAL (`1× fdatasync` per group-commit batch):**
     Commits `{ canonicalDeltas, newDictEntries, newCasBindings,
     stagedOutboxIntents, secOps, metadata }` in one sequential append,
     eliminating multi-store torn-write windows. Segments separate fixed `128 B`
     hash-chained headers from reapable op payloads, embed a **per-segment
     Aspect posting index** (`aspectId -> [(seq, offset, len)]`) for `O(|Δ|)`
     dormant view catch-up, define `history_floor_seq` for cold object-store
     archival, and maintain a never-truncated **Governance & Descriptor
     sub-log** so genesis ACLs and field layouts verify locally forever.
   - **Batch-flushed 4-tier materialized store (zero CoW snapshot pinning):**
     Flushes dirty pages every `50–100 ms` with an `applied_seq` header
     (replaying `applied_seq..mmr_head_seq` in `< 20 ms` on crash recovery).
     Each tuple uses a cache-aligned `16 B`-per-slot directory (`slotLabelRef`,
     `u48 lastSlotWriteSeq`, `capSliceDesc`, `valueOrRef`) across four tiers:
     1. `≤ 128 B`: inline in the primary tuple leaf;
     2. `128 B .. 16 KB`: out-of-line `16 KB` **slotted variable-length page
        arena** so editing `status` never copies a `4 KB` body;
     3. `> 16 KB` & immutable artifacts: **memory-first timing-normalized CAS**
        (checking `cas_label_bindings` purely in RAM/index before touching OS
        VFS `stat`/`open`, and always staging + syncing uploads before link-or-
        discard per CFC §17.4–17.6);
     4. Collaborative text: append-only **`CrdtText` op-log sidecar** with
        in-memory materialized UTF-8, stable range/point anchors across edits,
        uniform column confidentiality, and per-span integrity runs (§14.4.8).
   - **Enclave storage security:** Plaintext `mmap` exposes pages to untrusted
     host kernels. In enclave mode, pages are **AEAD-encrypted bound to
     `(spaceDid, pageId, generation)` with hash-chained pointers** verified into
     an enclave-RAM LRU cache. `COLD` parked spaces hold **zero file
     descriptors and zero RAM**, waking on demand.
   - **Per-commit `BLAKE3-LtHash` + amortized radix checkpoints:** Updates a
     `~2 KB` homomorphic **`BLAKE3-LtHash`** accumulator over canonical
     `(key, canonicalRowHash, canonicalLabelHash)` in `O(|Δ|)` (`~1 µs`/commit,
     never hashing node-local `u32` IDs), paired with checkpoint-amortized
     160-bit Arity-16 `(entityUid || slotId)` PATRICIA radix roots for compact
     Merkle inclusion proofs and salted/padded checkpoints where public audit
     cadence must hide private write volume.

### 3.2 Split interned CFC engine backed by `check-cfc-correspondence` Kernel

Packing confidentiality, `Expires(t)`, and per-row provenance (`fetchedAt`,
`valueDigest`, `TransformedBy`) into one integer ID explodes label tables to
`O(N)`, while `u64` integrity bitmasks overflow on parameterized atoms. The CFC
adapter therefore splits low-cardinality policy classes from per-row integrity
records while preserving strict 1:1 correspondence with `commonfabric/specs`:

- **`ConfClassId: u32` (low-cardinality structural CNF class):** Interns
  syntactically deduplicated CNF clauses (performing **no** pre-exchange
  `Expires` subset absorption so selective drop rules match §4.4.5) alongside a
  coarse fail-closed expiry bucket for Tier-1 IVM bucketing. Exact
  `Expires(epochSec)` deadlines live in a compact `(entityUid, slotId) ->
  minExpirySec` map driven by a per-space **`ExpiryTimerWheel`** min-heap
  (emitting `-1` retraction deltas on ≥1 s ticks, §8.12.6).
- **`IntegRecord` (epoch-reclaimed sorted-slice provenance & witnesses):**
  Stores sorted `u32` atom slices `(hereditary, valueBound, provenance)`
  (evaluating `IntegritySummary.basis` per §15.1.1 with zero bitmask width
  limit) and binds value-specific witnesses (`GPSMeasurement(valueDigest)`,
  `CaveatScreened(valueRef)`) to `(entityUid, slotId, lastSlotWriteSeq)` so
  overwrites invalidate witnesses in `O(1)` without minting per-value atom IDs.
  Enforces all four integrity transitions: `exactCopy` (keeps all three),
  verified `GraphIR` `project` (keeps `hereditary` + `scopeProject(valueBound)`,
  drops `provenance`, §8.3), value-changing `transform` (intersects
  `hereditary` only), and `pcIntegrity` branch meet (intersects all three,
  §3.4).
- **§8.12.8 component separation & Two-Stage `TrustGate` exchange:**
  - Row headers keep `declared` claims (separate from schema
    `declaredWriteFloor`), `derived`, freeze-at-creation `shape` (joined with
    container `iterate` on read), and `linkCarried` components separate—never
    unioning integrity across components (§8.12.8).
  - *Stage 1 (`observeSlot` at source read):* Evaluates location-scoped
    value-intrinsic exchange rules against *only* that slot's `derived`
    integrity *before* joining across inputs (§4.6.3, §5.3). When a rule matches
    a concrete atom `I` against a viewer-relative `Concept(C)` (§4.8.9), it
    emits a synthetic disjunctive CNF alternative
    `TrustGate(I, C, homePolicyId)`—preserving location-exact evidence across
    shared Tier-1 joins without duplicating IVM per viewer.
  - *Stage 2 (`checkBoundary` at display, write, or sink):* Memoizes
    `(exchangedConfId, boundaryProfileId, viewerEpoch, policyEpoch, grantEpoch)
    -> validUntilSec` (resolving `TrustGate` against `viewerTrustClosure` and
    distinguishing §8.10.5 routing vs. content roles), while **never caching**
    single-use grants or `valueRef` discharges (and re-enabling value-intrinsic
    exchange rules whenever Stage-2 `valueRefDischarges` such as
    `CaveatScreened(valueRef)` inject fresh value-bound evidence).
- **Direct `check-cfc-correspondence` Kernel delegation:** Every interner cache
  miss evaluates the pure, spec-pinned critical functions from
  [`cfc-spec-correspondence.md`](../development/cfc-spec-correspondence.md)
  (`spec-snapshot.json`, differential-tested and Lean-checked against
  `commonfabric/specs/cfc/formal/`), recording pre-diff **attempted writes**
  (including no-op writes and zero-delta effects, §8.10.2.1) and falling back
  conservatively under §8.9.1.2 whenever an acting user's trust closure excludes
  the flow-precision verifier.

### 3.3 Single-sequencer concurrency, causal outboxes, and anti-rollback quorum

- **Zero read-set validation races on handlers:** Clients submit typed event
  intents; the space's sequencer orders each input and executes its deterministic
  handler against live state in `< 50 µs`. Disjoint row/column writes compose;
  user-facing overwrites carry explicit `expectedRowSeq` CAS guards; monotonic
  `allocateSeq("top/")` allocates concrete numbers synchronously in RAM (`0`
  OCC retry storms); and `CounterDelta` maintains `SmallMap<ConfClassId, u32>`
  contributor refcounts so compensating undo decrements its exact taint class.
- **Causal post-commit outboxes (Lean-proved CFC §8.10.7):** Commit `seq` logs
  only `staged_outbox_intents[]` (spending any single-use release grant
  atomically, never claiming external delivery occurred). Dispatch re-verifies
  live authority, `valueDigest`, concrete `destination`, and `Expires(t)`. Upon
  network send, the worker appends a subsequent `EgressOutcome` commit at
  `seq' > seq` writing the create-only permanent egress record *before* retiring
  the outbox row (`send → record → clear`, preserving `X-Idempotency-Key` on
  retryable sinks and fencing ambiguous non-idempotent crashes for
  reconciliation). Internal cross-space writes use a separate **Cross-Space
  Transport Outbox** applying §4.6.4.1 label metadata redaction.
- **Enclave anti-rollback & backup suffix fencing:** Because enclaves do not
  prevent a host from replaying an older disk snapshot, production enclave mode
  countersigns `(spaceDid, seq, mmrRoot)` across a **`2f+1` attested witness
  quorum** before finalizing single-use grant consumption, ACL revocations, or
  irreversible external egress. On backup restore or restart, the space stays
  **read-only with external effects disabled** until the witness quorum
  establishes the latest committed suffix, preventing reuse of revoked authority
  or in-flight outbox reservations omitted from a lagging backup.

---

## 4. Tiered persistence, clearance-sound IVM, and demand

### 4.1 Four-tier persistence rule

| Tier | Criterion | Storage & lifecycle |
| --- | --- | --- |
| **1. Authoritative inputs & explicit snapshots** | **Logged iff it cannot be recomputed from earlier log entries** (events, external `fetch`/`llm`/`agent` responses, consumed clock ticks, entropy seeds, policy/grant records, base/statement writes, and explicit point-in-time contract snapshots such as signed approvals or `LunchPoll` visit receipts). | WAL + `cur` / `hist`. Retained by history policy. |
| **2. Disposable materializations (`mat`)** | Stateful incremental operators over collections (`≥ 256` rows or `≥ 1 ms` rebuild fuel), narrow-waist fan-in checkpoints, and `RoleOnlyPrincipal` first-screen slices. | Server RAM + discardable `mat` disk cache tagged `(planHash, seqVector, policyEpoch)`. **Never in WAL or state root**; deleting `mat` affects only next-read latency. |
| **3. Fused & memoized operators** | Single-consumer `filter` / `map` / `project` / `Trait` adapters and bounded per-row pure function memos. | Fused into one SSA bytecode loop or transient executor memory; `0` bytes stored. |
| **4. Parked space eviction** | Spaces with zero active demand leases after LRU grace expiry. | Flush narrow-waist `mat` checkpoints to encrypted disk and release all RAM/FDs (`0` idle RAM). |

### 4.2 Operator commutativity and Tier-1 / Tier-2 IVM split

Clearance filtering does **not** commute with non-monotone operators (`leftJoin`,
`topK`, `distinct`), and floating-point addition (`f64`) is disallowed in
unordered incremental `SUM`/`AVG` because non-associativity causes retraction
drift (`i64`, `i128`, or exact `Decimal` only). Incremental step complexity is
`O(|Δ_in| + |Δ_out|)`:

| Operator | Commutes with clearance? | Tier-1 shared state (run once per space) | Tier-2 viewer / equivalence-class work |
| --- | --- | --- | --- |
| `filter` / `map` / `project` | Yes | Stateless fused stream | Per-row `checkBoundary` (`fail` or `skip`) |
| Foreign-key / `withAspect` inner & left joins | Inner: Yes; **Left: No** (private right row would hide `(left, None)`) | **Stateless MVCC delta probes** against pre/post-commit primary & `refin` indexes (avoiding `4×–6×` DBSP arrangement RAM duplication!) | Left join matches cleared right rows per viewer, emitting `(left, None)` when cleared set is empty |
| `aggregate` (`fail` default) & `clearedAggregate` (`skip` opt-in, audited) | **No** | `(groupKey, ConfClassId)` partial accumulators + **contributor-label multiplicity refcounts** (spilling `> 64` classes to active `EffectiveMask(u, Op)` viewer masks) | `fail`: refuse if any non-empty stratum is uncleared; `skip`: sum cleared strata, carry `⊔_{cleared} L_b`, emit §8.17.2 skip audit |
| `orderBy + keyset limit` (`topK`) | **No** (private rows would evict public top-`K`) | Sorted index with deterministic internal tie-breaker `(createdSeq, opIdx)`; `OFFSET` forbidden | Stateful `O(K)` keyset cursor per `EffectiveMask(u, Op)` class + sparse `O(K + m_u log N)` personal `.uhot` merge |
| `distinct` / `countDistinct` | **No** | Indexed `(value, ConfClassId)` multiset | Deduplicate within active `EffectiveMask(u, Op)` class |
| Rolling time windows (`ts >= now - 30d`) | Yes | Tier-1 time-ordered expiration wheel | Per-row clearance check |

Retaining a projected member handle across a private reselection resolves to an
immutable snapshot minted in a query-evaluator-only namespace carrying
selection, membership, and payload restrictions (CFC §8.17.6), while live entity
handles continue to follow live target state.

### 4.3 Demand leases, dormant frontiers, and autonomous `Rule`s

- **Demand states & Magic-Sets push-down:** Operators sit in `Maintained`,
  `Parked`, or `Cold`. Dropping to `refcount == 0` parks the operator in a
  bounded LRU grace cache (preventing Back/Forward navigation thrash;
  [demand grace decision](../history/development/performance/2026-09-10-demand-grace-decision.md)).
  Parameterized detail views push active keys upstream and promote automatically
  to shared Tier-1 maintenance when `|activeKeys| > 0.2 × |Table|`.
- **Timezone- and expiry-complete dormant frontiers:** Writes perform **zero**
  work on `Parked` views. On next pull, a parked view checks
  `(boundCapSeqs, remoteFrontiers, policyEpoch, viewerTzBucket, validUntilSec)`
  (capturing `LunchPoll` midnight rollovers across viewer time zones and
  `Expires(t)` deadlines even when zero commits occurred). If stale and within
  `history_floor_seq`, it catches up in `O(|Δ_aspect|)` via the per-segment
  Aspect posting index.
- **Gap-free atomic `pin-snapshot + log-cursor` handoff:** New subscriptions,
  retargeted links, rules, and live migrations atomically pin `(snapshotCut,
  logCursor)`, apply log entries strictly after `logCursor` with generation
  deduplication, and publish the new frontier before retiring old ranges.
- **Autonomous `Rule`s:** Background duties declare an explicit `sponsor` /
  `installedBy` principal (re-verified on every firing; auto-halting on ACL
  revocation), explicit `on_event` (every transition owed) vs. `coalesce`
  (opposing `+x`/`-x` cancel) wake semantics, and `(ruleId, ceilingClass)`
  partitioned fuel/LLM budgets with cross-space hop circuit breakers
  (`maxHops = 8`). Coalesced firings persist an **eviction-proof §8.9.2
  activation record** holding every touched trigger address and pre-image label
  snapshot so `initial_pc_conf` and `initial_pc_integ` match cold and warm runs
  even when the woken branch never re-reads the trigger. Confidential rules run
  on the sponsor's per-user partition (`userSeq`) without touching `space.hot`.

### 4.4 Co-hosted cross-space and federated cross-server execution

Achieving `≥ 100×` speedups across multiple spaces—both co-hosted on one server
(`Weaver`'s `93` spaces) and federated across distinct operator servers separated
by `50 ms` WAN RTT—relies on four mechanisms:

1. **Per-space actor sharding & zero-copy co-hosted projection slices:**
   Spaces run as independent lightweight actors scheduled across a multi-core
   Rust worker pool rather than sharing a single JS isolate and event loop. Co-
   hosted cross-space reads exchange immutable binary tuple slices, canonical
   `LabelHash`/`ConfClassId` mappings, and lock-free `VerifyReceiptFresh`
   watermarks directly in shared process memory (`< 50 µs`/hop), allowing a
   `100`-space `Weaver` or `Loom` fan-out pull to execute in parallel across CPU
   cores in `≤ 5 ms` warm (`≤ 40 ms` when waking `100` parked spaces from local
   SSD).
2. **Lease-backed federated projection mirrors (`0` WAN RTT reads, `0.5` WAN RTT
   delta push):**
   When Space A on Server 1 holds an active demand lease (for a `Rule`, a
   standing view, or an open room) on an authorized projection of Space B on
   Server 2, Server 1 does not query across the WAN on every local read. Server
   2 maintains the grant-checked projected Z-set for Space A's principal—
   applying CFC §4.6.4.1 cross-space metadata isolation (`public` /
   `commitment` / opaque `reference`)—and pushes binary Z-set deltas (`0.5` WAN
   RTT) carrying a compact per-frame `(wireLabelIdx -> redacted
   InternedConfClause[])` dictionary (re-stamped into the consumer's local
   `ConfClassInterner` on arrival) over a persistent multiplexed mTLS/QUIC
   federation connection alongside a short cryptographic **Authority &
   Revocation Lease** (`validUntilSec`, paired with immediate push revocation on
   ACL/grant withdrawal). While the
   lease is valid, Server 1 evaluates joins against the local mirror in
   `≤ 0.5 ms` (`0` WAN RTTs) and records pinned `(spaceBDid, seqB, mmrRootB)`
   witnesses in commits, failing closed (`RemoteState::Unavailable`) if a lease
   lapses while partitioned. (Outbound subscription wakes and cross-server pulls
   obey the same timing/release bounds as §2.2 so secret local demand never leaks
   to an unauthorized remote server.)
3. **Plan-compiled sub-plan query shipping & `frontierCursor` delta pulls (`1.0`
   parallel WAN RTT, zero pointer-chasing):**
   Because `PlanBundle` statically exposes every cross-space projection, filter,
   and multi-hop reference chain (`A → B.messages → B.reactions`, or `A` reading
   profiles across `K` remote servers `S_1 .. S_K`), cold one-shot pulls and
   `Parked` view wake-ups never pointer-chase one reference per WAN round trip.
   Server 1 ships the verified read-projection subgraph (`SubPlanProjection` +
   column demand + optional `Parked` `frontierCursor`) in **one parallel RPC per
   distinct remote server**:
   - Any multi-hop join whose targets colocate on Server 2 resolves *locally on
     Server 2* inside that single RPC;
   - If Space A holds a `Parked` mirror at `frontierCursor`, Server 2 returns a
     `< 100 B` `FrontierUnchanged` lease renewal on a hit or streams only the
     `O(|Δ_aspect|)` binary delta since `frontierCursor`.
4. **`1.0`-RTT parallel `VerifyReceiptFresh` fences & pipelined Cross-Space
   Transport Outbox:**
   High-consequence commits requiring live simultaneous validity across servers
   (CFC §8.2.5 `<TrustedSurface>` cross-space disclosures, single-use foreign
   grants, or two-space reservations) pipeline lock-free `VerifyReceiptFresh` /
   versioned guard RPCs across all referenced remote servers in **one parallel
   WAN RTT** before local `fdatasync`. Asynchronous cross-server `Statement`
   `notice`s, invitations, and `Rule` cascades stream over persistent QUIC
   Cross-Space Transport Outboxes with idempotent keys and `(causalRootId,
   hopCount, visitedSpaceBloom)` cycle bounds.

---

## 5. Server-driven initial loads, hybrid UI, optimism, and `<TrustedSurface>`

### 5.1 Server-driven initial load architecture (hitting `250 / 500 ms` cold open at `50 ms` RTT)

When a browser opens an existing `Home` or `FabriChatRoom` cold—with a **parked
space**, **empty client caches**, and **`50 ms` RTT**—relying on client-side
dependency discovery and cold `.wasm` + 120-component Lit bundle startup before
painting risks spending the entire `250 ms` median budget on round-trip
waterfalls and script boot. Because `PlanBundle` makes every route's sub-plan
graph, `wish` queries, foreign-space links, and `UiSurfaceManifest` templates
statically visible to the server, the runtime supports **three progressively
more server-driven cold-load modes**:

1. **Mode A — 1-RTT Server Transitive First-Screen Closure (mandatory baseline):**
   On the initial authenticated request, the server wakes the target parked
   space (`< 15–30 ms`), reads `RoleOnlyPrincipal` first-screen `mat` slices
   plus the viewer's personal `.uhot` overlay, and follows declared first-screen
   sub-plan edges across local and routed companion spaces in parallel (for
   `Home`: profile + selectable room catalog; for `FabriChatRoom`: latest `K`
   ordered messages + author profile badges + composer state). It returns one
   multiplexed **First-Screen Bootstrap Frame** (`PlanBundle` templates +
   viewer-cleared initial view rows + session handle table + watermarks) in
   **one round trip**, eliminating client discovery waterfalls.
2. **Mode B — Server-Evaluated Bound Slot Frames + `< 15 KB` Stamping Shim:**
   In addition to Mode A's transitive data assembly, the server executes Tier-2
   clearance, `leftJoin`/`topK`, locale/timezone formatting (from request
   headers), and template-hole bindings on the server, emitting pre-bound slot
   values, pre-checked §18.4 render verdicts, and pre-minted action tokens for
   room links and the message composer. A `< 15 KB` inline client bootstrap
   stamps `<template>` DOM and wires interactive clicks and composer submission
   **before** the shared client VM `.wasm` and full `@commonfabric/ui` component
   bundle finish loading in the background.
3. **Mode C — Streaming Authenticated HTML + Declarative Shadow DOM (DSD) with
   Inline State Adoption:**
   On initial HTTP document navigation (`GET`), the serving node:
   - *Immediate header flush (`t ≈ 25 ms`):* Streams `<head>`, theme CSS tokens,
     and `<link rel="modulepreload">` hints immediately while waking the parked
     space in parallel, overlapping browser asset fetch with server DB wake.
   - *Authenticated DSD body flush:* Renders the viewer-cleared first screen
     directly to HTML + `<template shadowrootmode="open">` for `cf-*` elements
     on the server—enforcing `CfcTrustedRenderProfile` (§18.4 display ceiling,
     `remoteLoadPolicy`, and `textIntegrity` upward boundary blocking) *before*
     any HTML byte leaves the server—followed by a trailing binary bootstrap
     chunk `(renderSeqVector, wireLabelIds, sessionHandles, viewRows)`.
   - *Pre-hydration interactivity & zero-flash adoption:* Standard `<a href>`
     room selection works instantly on first paint, a `< 5 KB` inline event
     capture shim submits or queues typed composer intents immediately, and the
     client replica + Lit runtime **adopts** the existing Shadow DOM and row
     watermarks on load (`0` second fetch, `0` re-render flash), switching
     seamlessly to binary WebSocket/WebTransport Z-set deltas.

| Cold-load mode | Server CPU / wake work | First paint & interactive composer on empty client cache (`50 ms` RTT) | Trade-off to measure in Phase 0 / Phase 2 |
| --- | --- | --- | --- |
| **Mode A (1-RTT Tuple Closure)** | Lowest (`mat` read + clearance filter) | Waits on client `.wasm` + Lit custom-element boot | Baseline once waterfalls are gone; sensitive to cold JS/WASM parse time. |
| **Mode B (Server-Bound Slot Frames)** | Medium (+ Tier-2 & hole evaluation) | Fast (`< 15 KB` shim stamps templates & composer before `.wasm` loads) | Avoids server Lit DSD maintenance while decoupling first screen from `.wasm` boot. |
| **Mode C (Streaming Auth HTML + DSD)** | Highest (+ HTML/DSD serialization) | Fastest (`1` HTTP stream overlaps CSS/modulepreload with parked DB wake; instant first paint) | Requires strict server/client DSD template parity across `cf-*` Lit components. |

Mode A is non-negotiable for every cold load; head-to-head measurements across
`Home` and `FabriChatRoom` under `50 ms` RTT show that **Mode C and Mode A pair
as a hybrid default**: initial HTTP `GET` document navigations use **Mode C**
(flushing `<head>` and `modulepreload` hints at `t = 25 ms` prior to parked DB
wake and delivering instant server-checked DSD first paint + pre-hydration
composer capture in `~51.6–102.6 ms`), while subsequent in-session route
transitions (where `.wasm` and `cf-*` custom elements are already warm) use
**Mode A** (`4.6–12.2 KB` binary tuple closure, `2.1×–2.5×` smaller wire
payload than HTML+DSD).

### 5.2 Live client DOM bridge, Lit `cf-*` bindings, and sealed `<cf-iframe>`

- **Zero VDOM cells in storage; hybrid two-path client renderer:**
  - *Native HTML fast path:* `importNode(template.content, true)` patched by
    flat typed-array slot commands (`set-hole`, `list-insert`/`move`/`remove`,
    `region`).
  - *Stateful Lit `cf-*` path (~120 components):* Components (`cf-input`,
    `cf-code-editor` with CodeMirror 6, `cf-markdown`, `cf-custody-seal`) bind
    synchronously in-process to **`SlotBindingHandle<T>`** handles backed by the
    shared client `.wasm` VM (preserving IME/debounce wipe protection and a
    direct `CrdtText` ↔ CodeMirror `ChangeSet` bridge with zero worker-IPC hop).
  - *Mandatory `@virtualFor` & two-lane flush:* Large boards bind `@virtualFor`
    directly to keyset DBSP windows (`~30–50` mounted DOM rows at `10,000`
    topics). Local user gestures and `session` edits flush synchronously on the
    microtask lane (`1 frame / 50 ms` local feedback, preserving transient user
    activation for `focus()`, `showModal()`, and IME carets), while remote
    deltas coalesce onto `requestAnimationFrame`.
  - *Client `CfcTrustedRenderProfile` (§18.4):* `O(1)` render gate cache keyed
    by `(policyId, sinkClass /* display | remote_load | text_integrity */,
    viewerEpoch, labelId) -> { admitted, validUntilSec }` with per-boundary
    blocked-slot refcounts propagating upward to enclosing `<cf-cfc-authorship>`
    boundaries and immediate OPFS/session purge on `"redacted"` retractions.
- **Network-sealed `<cf-iframe>` escape hatches:** Every `cf-iframe` loads under
  a mandatory network-sealing CSP (`default-src 'none'; script-src
  'unsafe-inline' blob:; style-src 'unsafe-inline'; img-src data: blob:;
  font-src data: blob:; media-src data: blob:; connect-src 'none'`) with
  `RTCPeerConnection` and DNS-prefetch neutered before guest code runs. The host
  tracks a monotone `iframePcLabel` across every row, SQLite projection, and
  message delivered to the guest, gating every outbound `MessagePort` event,
  bridged SQLite write, **and `ephemeralRoom` presence broadcast** against
  `canFlow(iframePcLabel, targetCeiling)`, shaping guest→pattern events at ~1 Hz,
  reloading on ACL tightening, and barring `cf-iframe` inside `<TrustedSurface>`.

### 5.3 Rebaseable client optimism (`1 frame / 50 ms` local feedback)

Feeding optimistic deltas directly into client Z-sets and subtracting `-Δ(I)` on
rejection creates negative multiplicities when concurrent foreign edits arrive
first, while dropping a local overlay alone cannot cancel a dependent command
already in flight on the network:

- Clients keep `ConfirmedViewState` strictly from authoritative server `seq`
  deltas and compute `VisibleView = ConfirmedViewState ⊕ Rebase(pending_ring)`
  over compiler-verified view-local predictors, keyed and acknowledged by
  explicit **`intentId`** (since filtered or no-op server commits advance `seq`
  with empty view deltas).
- Any command submitted while observing an unconfirmed local prediction names
  its confirmed base versions **and** predecessor `intentId`s. The server
  buffers out-of-order arrivals until predecessors settle, canceling the
  dependent submission if a predecessor refuses or alters observed values or
  labels.

### 5.4 Plan-bound `<TrustedSurface>` verification (`< 50 µs` at `head`)

Rather than storing full VDOM snapshots or re-running historical queries from a
small undo buffer that wraps during slow human review on a busy social space, we
pair a clean CFC §6.3/§18.4 spec update with **Live Point-Witness Read Cone
verification at `head`**:

1. **Static `UiSurfaceManifest` & confirmed-only rendering:** `<TrustedSurface>`
   renders strictly from `ConfirmedViewState` (never optimistic `pending_ring`,
   never `session`-gated security guards) with empty-mounted **`UserInput<T>`**
   slots for user-typed prompt text and `<UiPicker>` server-verified row keys.
2. **Host-owned Trusted Chrome:** High-consequence actions (declassification,
   external egress, grant/ACL changes) and any review requested from a
   `cf-iframe` open a **host-owned top-layer `<dialog>.showModal()`** outside
   every pattern's DOM subtree with closed Shadow DOM, `all: initial` CSS reset,
   Unicode BiDi stripping, and `isTrusted` checking; inline `<UiAction>` buttons
   additionally enforce zero ancestor `transform`/`filter`/`opacity < 1`,
   `getBoundingClientRect()` stationarity, and `≥ 300 ms` post-paint dwell.
3. **Server verification at `head` (`< 50 µs`):** On `SignedGestureAttestation`
   submission (`planHash`, `surfaceId`, `renderSeqVector`, `reviewedRowVersions`,
   `userInputSlots`, `disclosureDigest`, `gestureNonce`, signature), the server:
   - Checks `planHash` endorsement, live ACLs/grants/policy epochs at `head`,
     `commitTimeSec - gestureTimeSec <= 5` for short intents (§6.4.4), and
     lock-free foreign-space `VerifyReceiptFresh` watermarks (§8.2.5);
   - Checks `lastChangeSeq <= renderSeq` across every disclosed, bound-argument,
     authorship-text, and `<UiPicker>` option-label slot at `head` (aborting
     with `StaleDisclosureConflict` on any drift, and using a `15 min` undo ring
     only for non-disclosed reachability guards—so 500,000 unrelated chat
     messages during a 10-minute human review never invalidate the gesture!);
   - Recomputes the canonical `DisclosurePayload` (binding source provenance and
     labels alongside text) + bound action arguments directly on the server
     (ignoring client-supplied bound arguments), and atomically claims the
     §§6.2–6.5 single-use gesture event key so rewrapping one gesture under a
     new command ID cannot mint a second intent.
   - Hardware WebAuthn step-up attests **human presence** over
     `disclosureDigest` (stopping silent automated click synthesis in a
     compromised tab; true compromised-OS WYSIWYG requires an out-of-band or
     OS-trusted display).

---

## 6. Timeline operations, live schema evolution, and coexistence

### 6.1 Branch-global `space.sec` vs. per-branch policy ratchets

Putting `DeclaredPolicyRatchet` or `WriteAuthBindings` inside a branch-global
table would cause a `setsrc` upgrade rehearsal on a branch to permanently mutate
live `main`. Monotone security state therefore splits cleanly into two planes:

1. **Branch-Global Security Plane (`space.sec`, journaled in WAL with
   `(effectiveFromSecSeq, revokedAtSecSeq)` intervals so live serving enforces
   *now* while historical audit replay verifies *then*):** Space ACLs,
   `CfcGrant`s and revocations, `LongIntent` cancellations, `IngestChannel`
   revocations, domain-gated `LinearNullifierSet` (`canFlow(pc, nullifierLabel)`
   preventing cross-confidentiality probing of `IntentAttempt` /
   `IntentConsumed`), and post-send `PermanentEgressJournal`.
2. **Per-Branch Timeline-Monotone Policy Trees (forked `O(1)` on delta-overlay
   branches, irreversible across Undo and PITR within a timeline, retained
   across field drops, and ratcheted onto `main` only on merge):**
   `DeclaredPolicyRatchet` (`declared` confidentiality/integrity claims +
   `requiredIntegrity` floors) and `WriteAuthBindings` (§8.15.8 cross-pattern
   union). (`shape` confidentiality lives on the row version itself—frozen while
   alive and minted fresh on delete + re-create per §8.12.8.)

| Operation | Mechanism | Security & CFC invariant |
| --- | --- | --- |
| **1. Transaction abort** | Discards SSA write-back overlay before `seq` commit. | Zero egress staged; pre-send `IntentAttempt` commits only when dispatch reaches a policy-defined attempt boundary. |
| **2. Client optimistic rollback** | Drops rejected `intentId` from `pending_ring`, rebases remaining view-local predictors, cancels in-transit dependents on server. | Speculation never stages egress, claims nullifiers, or enters `<TrustedSurface>`. |
| **3. Multiplayer user undo / redo** | **Actor-attributed forward compensating command.** Server checks expected current values (CAS) or refcounted `CounterDelta(-d)` against server-only pre-images (preventing blind-overwrite secret leaks and normalized conflict oracles). | **Strips foreign `value-bound` and `provenance` integrity** (retaining hereditary meet + `TransformedBy(Undo, actor)` so Bob cannot forge Alice's retracted signature), joins `undoGesturePc`, mints fresh `shape` on re-created rows, and leaves `space.sec` and `DeclaredPolicyRatchet` untouched. |
| **4. Rehearsal branch & merge** | Delta-overlay branch (`branchDeltas + forkSeq`, `0` CoW page pinning) cloning per-branch `DeclaredPolicyRatchet` + `WriteAuthBindings` while consulting live `space.sec` (`sinkPolicy: "quarantine"`). | `setsrc` rehearsals test tightened policies and migrations without touching `main`. Merging replays/validates deterministic intents and 3-way row/CRDT merges against `main`'s live `space.sec` and ratchets `main`'s policy trees. |
| **5. Owner space recovery (PITR, CFC §8.12.10)** | Owner-quorum-authenticated `RecoveryCommit(targetSeq)` at `headSeq + 1` under a fenced generation. | **Obeys §8.12.10 verbatim:** leaves every standing record in `space.sec` untouched, filters elapsed `Expires(t)` rows, restores recorded bytes **with their original writer's evidence intact** (minting no new authorship), and clamps every slot to `join(recordedDeclared, currentBranchDeclared)`—refusing the whole restore if any historical row fails a tightened `requiredIntegrity` floor. |

### 6.2 Schema evolution, `pieceCodeEpoch` cutover, and `BridgeMembrane` coexistence

- **Lineage-owned `fieldUid` descriptors:** Within an Aspect/Relation lineage,
  every column receives a permanent baseline-checked `fieldUid` (never reused
  after retirement) with specialized `(writerDescriptorId, readerProjectionId)`
  `~2 ns` offset tables:
  - *Additive / defaulted / renamed changes:* Zero tuple rewrites; schema
    defaults stamp `(declaredConf, EMPTY_INTEG)` (never forging writer
    `AuthoredBy` stamps, §8.15.4), and update-added owner fields bind to the
    piece's runtime-recorded `creator` principal.
  - *CFC policy upgrades:* Tightening confidentiality synchronously invalidates
    and re-buckets Tier-1/Tier-2 IVM state. Raising a `requiredIntegrity` write
    floor **never** trusts historical rows silently (preventing integrity-floor
    laundering): it either runs a `Class 2` verifying migration or enforces
    dynamic per-row integrity checks on pre-upgrade `descriptorId`s.
  - *Transforming (`Class 2`) migrations & `pieceCodeEpoch` fencing:* Piece
    headers carry `pieceCodeEpoch: u64` in every handler/rule `readBasis` so
    superseded waves abort cleanly at cutover. Tables `> 4,096` rows migrate in
    sequenced `MigrateBatchCommit` micro-batches (`≤ 1 ms` each, keeping
    `BLAKE3-LtHash` and secondary indexes deterministic while preventing head-of-
    line stalls), checking verb input contravariance / output covariance and
    requiring **Scoped Break Certificates** for intentional contract breaks.
- **Coexistence & live space migration:**
  - *Cross-engine `BridgeMembrane`:* Legacy `v2` compartments receive `v3`
    capabilities only as frozen `BridgeCell` proxies tracked in a kernel
    `WeakMap` (forged `{ "$link": "/of:..." }` JSON strings carry zero `v3`
    authority), with `v2` link JSON Schemas compiled once at bind time into
    demand-leased binary-to-JSON boundary emitters.
  - *`SqliteDb` sidecar atomic groups:* Existing `v2` patterns committing
    `db.exec` alongside cell writes cut over as one complete fenced atomic
    group, recording the import sequence as the group's first replayable table
    state (`v2` keeps no historical SQLite table revisions).
  - *Offline clone-rehearsed space migration (`cf space migrate`):* Converts a
    `memory/v2` snapshot on a writable space clone—dropping `computed:` and
    `[UI]` documents (`> 80%` row reduction), interning `cfc` envelopes into
    `ConfClassId`/`IntegRecord` + `DeclaredPolicyRatchet` + `space.sec`,
    preserving `of:` entity identities and `op_*` collaborative text state,
    anchoring the `v2` SHA-256 fingerprint in the log, and asserting exported
    value and first-screen equivalence before atomic cutover.

---

## 7. Engineering process principles that keep latency low

Fast architectures regress into slow systems when everyday feature work adds
hidden round trips, unindexed scans, main-thread stalls, or ratcheted thresholds.
Eight mechanically enforced engineering rules govern all work on this runtime:

1. **Test and gate against realistic physics (`50 ms` client and federated WAN
   RTT, `enforce-strict` CFC, real `fdatasync`, parked cold opens):**
   No latency claim or sign-off is accepted from loopback (`0 ms` RTT),
   in-memory emulated storage, `CFC=off`, or warm-cache-only harnesses. The
   standard latency gate injects **`50 ms` simulated client↔server and
   inter-server WAN RTTs**, runs `enforce-strict` CFC and real WAL `fdatasync`,
   exercises all five server demand/pull transitions (`Maintained`, `Parked`
   skip, `Parked` `O(|Δ_aspect|)` catch-up, `Cold` one-shot, and `COLD` disk
   wake), and decomposes every trace into explicit stage sub-budgets.
2. **Enforce Zero-Waterfall Client and Federated Round-Trip Budgets
   mechanically:**
   At `50 ms` RTT, one extra sequential round trip burns `50 ms`. Integration
   gates assert **hard round-trip ceilings** on both client and inter-server
   links (`clientRoundTripCount` and `interServerRoundTripCount`):
   - Client cold open (`Home` or room): **`≤ 1` application RTT** after
     connection (or `1` streaming HTTP navigation in Mode C);
   - First-time `Home` creation: **`1` pipelined server-orchestrated RTT** across
     companion space provisioning;
   - Client local feedback / two-viewer CRUD: **`0` RTTs** local echo, **`0.5 +
     0.5 = 1` RTT** (`author → server → viewer B`);
   - Federated cross-server execution: **`0` WAN RTTs** for leased `Maintained`
     mirror reads, **`0.5` WAN RTT** for remote write → local view/`Rule` push,
     and **`≤ 1` parallel WAN RTT** across `K` remote servers for cold/`Parked`
     multi-hop sub-plan pulls or `VerifyReceiptFresh` commit fences.
   Any PR whose trace increments either round-trip counter fails CI.
3. **Assert history and off-window invariance via deterministic work counters
   (`N = 100` vs. `N = 10,000`):**
   Wall-clock timings fluctuate on shared CI runners; work counts do not. Every
   journey runs at two separated off-window/history scales (`N = 100` and
   `N = 10,000` rows/commits with a fixed `K = 50` viewport) and asserts hard
   bounds on deterministic counters: `rows_visited`, `index_seeks`,
   `cfc_checks`, `wal_bytes_written`, and `dom_slot_mutations`. For bounded CRUD
   and windowed cold opens, `rows_visited(10,000)` must equal `rows_visited(100)`
   (and `index_seeks` may grow at most logarithmically). An accidental `O(N)`
   scan fails deterministically on the PR that introduces it.
4. **One `fdatasync` per input wave; zero derived or session writes on the
   commit path:**
   An ordinary CRUD action writes **one** WAL batch (`input + base/statement
   deltas`, `1× fdatasync` amortized via group commit). Writing `mat`
   checkpoints, `PerSession` UI state, or synchronous diagnostics on the commit
   or fan-out critical path is prohibited by architecture and asserted via
   `wal_records_per_event == 1`.
5. **Make cost visible at compile time; forbid silent `O(N)` runtime
   fallbacks:**
   Whenever a query lacks a covering index or `LIMIT`, requires non-incremental
   `O(|State|)` recomputation, or falls back to a `LegacyCompartmentNode`, the
   compiler emits an explicit cost diagnostic in `PlanBundle` (requiring an
   explicit opt-in annotation rather than silently degrading). Every new runtime
   feature or CFC check must declare in review whether its cost runs at
   **verify time (`0 ns`)**, **per-`ConfClassId` memo (`< 50 ns`)**, or **per
   touched delta row**; recursive runtime schema or AST walks on hot paths are
   disallowed.
6. **Protect `p95` tail latency by isolating per-space actors, fuel (`≤ 1–2 ms`
   /turn), and UI flush lanes:**
   Tail latency dies from head-of-line blocking—whether `93` spaces sharing one
   worker loop or a migration stalling a live vote. Spaces run as independent
   actors across multi-core workers; sequencer handler turns enforce strict fuel
   caps (`≤ 1–2 ms`); background migrations (`MigrateBatchCommit`), index
   builds, `mat` flushes, Merkle checkpoints, and network/federation outbox I/O
   run off the sequencer thread or in `≤ 1 ms` yielded micro-slices. On the
   client, local user-gesture updates flush on the synchronous microtask lane
   while remote bursts and `@virtualFor` scroll updates coalesce onto
   `requestAnimationFrame`.
7. **Guard cold-open byte and module-graph budgets in CI:**
   Cold open (`250 / 500 ms`) degrades whenever convenience imports pull heavy
   code onto startup ([`cf` start cost](../history/development/performance/2026-11-02-cf-start-cost.md)).
   CI enforces hard byte ceilings on the cold-open critical path: initial
   bootstrap HTML/CSS/JS payload, shared client VM `.wasm` binary size, and
   first-screen compressed wire payload (`≤ 64 KB` for `Home` or a `50`-message
   room). Rich optional subsystems (CodeMirror 6, `cf-iframe` bundles,
   inspectors) load strictly after first interactive paint.
8. **Paired alternating A/B attribution and non-ratcheting budgets (fix forward
   or revert):**
   Following `skills/perf-investigation/SKILL.md`, performance changes require
   `≥ 5` interleaved A/B pairs on matched fixtures. When a feature or security
   PR breaches a latency sub-budget or work-counter invariant, **ceilings are
   never raised to make CI green**—the change either pushes its work to compile
   or intern time in the same PR, or reverts for redesign.

---

## 8. CFC specification updates and staged validation plan

### 8.1 Principled CFC specification updates (`commonfabric/specs`)

Following
[`cfc-spec-correspondence.md`](../development/cfc-spec-correspondence.md), we
keep `commonfabric/specs` (prose, pseudocode, and Lean 4 proofs) as the single
authority—and make clean, principled spec updates where compiled plans allow a
simpler, stronger mechanism rather than contorting the runtime around legacy
document assumptions:

| Mechanism | Classification | Target `commonfabric/specs` action |
| --- | --- | --- |
| Split `ConfClassId` + `IntegRecord` slices + Two-Stage `TrustGate` CNF + `ExpiryTimerWheel` (§3.2) | **Conforming implementation** | Memoizing adapter delegating cache misses to `spec-snapshot.json` critical functions (§§3.1–3.4, §4.4.5, §4.6.3, §4.8.9, §5.3, §8.10.5, §8.12.6, §8.12.8). |
| Plan Verifier as §8.9.1 flow-precision authority & row/column headers for §4.6.4 envelopes (§1.2, §3.2) | **Spec extension + proof** | Formalize `PlanBundle` flow derivations under §8.9.1.2 / §14.1.3.5 and prove bijection between row/column headers and schema-valid §4.6.4 path envelopes. |
| Multi-issuer `Statement`s in named universes, `notice`s, and per-user partition union under `skipPolicy: "audited"` (§2.3) | **Spec extension + proof** | Extend §8.5 / §8.17 to cover multi-issuer statement universes, `accepted(by:)` integrity predicates, and multi-partition union without existence leakage. |
| Plan-bound `<TrustedSurface>` Live Point-Witness Read Cone verification at `head` (§5.4) | **Spec update + proof** | Update §6.3 and §18.4 so server verification of `UiSurfaceManifest` + `lastChangeSeq <= renderSeq` watermarks + canonical `DisclosurePayload` is a first-class attested gesture binding alongside stored render snapshots. |
| Server-side authenticated DSD / bound-slot first-screen rendering (§5.1) | **Host arrangement / §18.4 profile** | Document server execution of `CfcTrustedRenderProfile` (§18.4 display, `remoteLoadPolicy`, `textIntegrity`) prior to streaming HTML/slot bytes to an authenticated viewer session. |
| Federated projection leases & `1`-RTT `SubPlanProjection` query shipping (§4.4) | **Conforming implementation / host arrangement** | Enforces §4.6.4.1 cross-space metadata redaction, demand-leak gating, and §8.2.5 `VerifyReceiptFresh` commit fences across distinct server authorities. |
| Per-branch `DeclaredPolicyRatchet` merge & §8.12.10 PITR floor clamping (§6.1) | **Spec ruling + proof** | Confirm per-branch monotone policy trees across rehearsal merges and whole-restore refusal on unmeetable tightened `requiredIntegrity` floors (§8.12.1, §8.12.10). |

### 8.2 Phase 0 — Real-substrate vertical experiment & compiler census (2–3 weeks)

Phase 0 validates the architecture with **real measurements** (building the
reusable safe-Rust core crate—`PlanVerifier`, `SsaVm`, split interned CFC
adapter, and Tier-1/Tier-2 IVM—over the SQLite `WITHOUT ROWID` WAL `TupleStore`
and driving real browser views over a **`50 ms` RTT** link) before committing to
full compiler migration or custom MMR disk storage:

1. **Three Phase 0 deliverables (isolated from production paths):**
   - **Safe-Rust core engine crate + single shared browser `.wasm`** wired over
     SQLite WAL (`WITHOUT ROWID`) with durable `fdatasync` and `enforce-strict`
     CFC differential-tested against `runtime/runner/src/cfc/kernel/`;
   - **Four end-to-end and server-only slices (`50 ms` client and federated WAN
     RTT):**
     - *Slice A (`LunchPoll` shared CRUD & burst):* Keyed vote cast/recast,
       5-minute clock / midnight rollover across two viewer time zones,
       stratified tallies with contributor-label refcounts, and `3`- and `10`-
       viewer DOM convergence (`100` → `10,000` historical votes);
     - *Slice B (`Topics` scale, pull regimes & confidential backlinks):* Atomic
       `topic_number` allocation, `InBoard` membership, RE2 mention extraction,
       `Mentions` backlinks mixing `Public`, `TeamEng`, and `User(Alice)`
       per-user statements (`fail` vs. `audited skip`), and `K = 50` windowed
       board at `N = 100`, `1,000`, and `10,000` topics—exercising all five
       server pull states (`Maintained`, `Parked` skip, `Parked` `50`-delta
       catch-up across `10,000` unrelated commits, `Cold` one-shot query, and
       `COLD` disk wake);
     - *Slice C (Cold-open `Home` / `Room` under Mode A vs. Mode B vs. Mode C):*
       Parked space + empty browser cache over `50 ms` RTT, comparing 1-RTT
       tuple closure, server-bound slot frames, and streaming authenticated HTML
       + Declarative Shadow DOM through interactive composer readiness;
     - *Slice D (Co-hosted multi-space & `2`-server `50 ms` WAN federated
       execution):* Co-hosted `100`-space parallel summary + CFC label fan-out
       (`Weaver` control) plus a `2`-server federated join/rule harness over a
       `50 ms` WAN link testing `0`-RTT leased mirror reads, `0.5`-RTT delta
       push (`≤ 30 / 65 ms`), `1.0`-RTT shipped `SubPlanProjection` pulls
       (`≤ 55 / 90 ms` warm, `≤ 70 / 130 ms` cold remote), and mid-lease grant
       revocation.
   - **Automated 221-Pattern Lowering Census:** Static checker pass over every
     `deno task cfcheck` pattern reporting the exact percentage of callbacks and
     handlers that lower directly vs. requiring a `LegacyCompartmentNode` or
     reactive-write refactor.
2. **Four Phase 0 validation runs:**
   - *Run 1 — Differential semantic & privacy oracle:* Compare against both an
     independent full-recomputation evaluator and `main` (`enforce-strict`,
     pinned `spec-snapshot.json`) across inserts, retractions, relabels,
     mid-review revocations, midnight rollovers, cache evictions, and
     out-of-order dependent speculative intents.
   - *Run 2 — Four-arm factor attribution (`≥ 5` interleaved A/B pairs, ACL-on,
     `50 ms` RTT, real `fdatasync`):* Compare (a) current `main` (including
     **`main`'s indexed Topics board** as live control), (b) direct `memory/v2`
     writes, (c) unfused Rust candidate on SQLite, and (d) fused incremental
     candidate—recording every stage sub-budget, `roundTripCount`, deterministic
     work counters at `N = 100` vs. `10,000`, and process-tree RSS.
   - *Run 3 — Label-cardinality & hub stress:* Test `1` unique label per row
     (`> 64`-bucket `EffectiveMask` spill), high-degree backlink hubs (large
     `|Δ_out|`), and `0`-viewer parked lease expiry (`0` background writes, `1×`
     logical rule execution).
   - *Run 4 — Crash & outbox recovery drill:* Crash mid-outbox send and
     mid-speculative burst; verify single committed outcome, `send → record →
     clear` §8.10.7 causality, and clean `Confirmed ⊕ Rebase(pending_ring)`
     client convergence.
3. **Phase 0 Go / No-Go gates:**
   - `100%` oracle equivalence on outputs, CFC verdicts, labels, and privacy
     traces;
   - `wal_records_per_event == 1` (`0` persisted UI or intermediate rows) and
     `rows_visited(10,000) == rows_visited(100)` on windowed/keyed operations;
   - Under **`enforce-strict` CFC and real `fdatasync`**:
     - *Server-only & pull regimes:* single-event compute **`≤ 0.2 / 0.8 ms`**
       (`≤ 1.5 / 4.0 ms` durable, `≤ 25 / 60 ms` for a `100`-event burst),
       `Parked` frontier hit **`≤ 0.02 / 0.1 ms`**, `Parked` `50`-delta catch-up
       across `10,000` unrelated commits **`≤ 1.0 / 3.0 ms`**, `Cold` one-shot
       `1,000`-row pull **`≤ 1.5 / 4.0 ms`** (`0` retained heap), `COLD` parked
       space wake **`≤ 15 / 40 ms`**, and `100`-space co-hosted fan-out
       **`≤ 5 / 15 ms`** warm;
     - *Federated `50 ms` WAN link:* `0`-RTT leased mirror read **`≤ 0.5 /
       1.5 ms`**, `0.5`-RTT remote write → local durable view/`Rule`
       **`≤ 30 / 65 ms`**, and `1.0`-RTT shipped sub-plan pull **`≤ 55 /
       90 ms`** warm (`≤ 70 / 130 ms` cold remote, `interServerRoundTripCount <=
       1`);
     - *Client `50 ms` RTT journeys:* local echo **`≤ 1 frame / 50 ms`**,
       durable confirmation **`≤ 100 / 200 ms`**, author-to-second-viewer CRUD
       **`≤ 100 / 250 ms`**, three-viewer convergence **`≤ 150 / 300 ms`**, and
       cold open of the parked `Home`/`Room` slice **`≤ 250 / 500 ms`**
       (selecting the winning cold-load mode among A/B/C);
   - Automated census confirms **`≥ 90%`** of existing pattern callbacks and
     handlers lower without `LegacyCompartmentNode` fallback.

### 8.3 Subsequent phases (gated on Phase 0)

1. **Phase 1 — CFC spec rulings, `oxc` + `tsgo` compiler frontend, and
   `LegacyCompartmentNode` bridge:** Land the §8.1 `commonfabric/specs` updates;
   compile existing `patterns/` TSX + `Relation`/`Statement`/`Rule` imports into
   `PlanBundle`s; validate with blinded agent authoring tasks and pass pattern
   test suites.
2. **Phase 2 — Full relational runtime, server-driven cold open (`Home` &
   `FabriChat`), and hybrid Lit UI:** Ship production `Statement` universes,
   `notice`s, durable `Rule`s, the winning server cold-load pipeline (`250 /
   500 ms` cold open and `500 ms / 1 s` first-time `Home` creation in CI under
   `50 ms` RTT), `SlotBindingHandle<T>` across `@commonfabric/ui`, zero-commit
   LLM streaming, `<TrustedSurface>` top-layer `<dialog>` verification, sealed
   `<cf-iframe>`, and rewrite the handful of reactive-writer system patterns
   (`backlinks-index`, `fabrichat/manager`, `topics` migrating lift).
3. **Phase 3 — Coexistence, branch rehearsals, schema evolution, and clone
   migration:** Ship `BridgeMembrane`, `SqliteDb` atomic-group cutover,
   delta-overlay rehearsal branches (per-branch `DeclaredPolicyRatchet` vs.
   branch-global `space.sec`), `fieldUid` migrations + verb variance gates, and
   offline clone-verified `cf space migrate`.
4. **Phase 4 — Native Single-WAL BLAKE3 MMR 4-tier slotted store & confidential
   enclave attestation:** Swap `TupleStore` from SQLite to the Single-WAL MMR +
   `BLAKE3-LtHash` + 4-tier slotted binary engine with AEAD hash-chained pages,
   `2f+1` witness quorum anti-rollback countersigning, and attested enclave key
   handoff—held bit-exact against the Reference Interpreter.

---

## 9. Implementation feedback and lessons for a clean-slate build

Building and validating the reference implementation
(`@commonfabric/compiled-runtime`, recorded in
[the December 2026 validation report](../history/development/performance/2026-12-09-compiled-relational-runtime-validation.md))
surfaced nine consolidated engineering lessons that a clean-slate production
build should apply from day one:

1. **Compiler AST boundary rules eliminate false reactive-write errors and lift
   direct lowering to `98.91%`:**
   - Patterns routinely embed imperative JSX event callbacks (`onClick={() =>
     stream.send(...)}`, `oncf-*`) inside JSX trees returned by `computed()` or
     `pattern()`, and allocate unescaped local JS `Array` / `Map` scratch
     collections (`const out = []; out.push(...)`). Stopping reactive-write AST
     traversal at `JsxAttribute` event props and tracking lexical local
     collections eliminated `37+` false positives across the `289`-file corpus,
     isolating the exact `23` genuine reactive-write sites.
   - Across all `2,114` analyzed callbacks, `60` of `66` `legacy-compartment`
     sites are `Date.now()` and the remaining `6` are `Math.random()`. Lowering
     handler `Date.now()` to `event.timeSec * 1000` (with an info diagnostic
     noting `1 s` causal quantization) and handler `Math.random()` to
     `seeded_rand_u64` raises direct lowering from **`95.79%` to `98.91%`**.
   - Compile-time CFC §8.17 `skipPolicy` checks on `rowMode: "cleared"` must
     inspect the joined `tableKind === "statement"` (`Statement` / `AspectDef`)
     rather than the left-hand owned base `Relation` (which defaults to
     `skipPolicy: "forbidden"`).
2. **Rust Edition 2024 `#![forbid(unsafe_code)]` split & `< 128 KiB` `.wasm`
   discipline:**
   - Under `rustc 1.93+` (Edition 2024), `#[no_mangle]` is an unsafe attribute
     (`#[unsafe(no_mangle)]`). Enforce `#![forbid(unsafe_code)]` on every
     internal module (`core_types`, `verifier`, `vm`, `lthash`) and keep only a
     `~200`-LOC outer `cdylib` arena shim under `#![deny(unsafe_op_in_unsafe_fn)]`
     with zero raw pointer dereferences.
   - Standard Rust `HashMap` / `BTreeMap`, `format!()` panic formatting, and
     unconditional `#[derive(Debug)]` push the shared browser `.wasm` past
     `190 KiB`. Using compact `SortedMap<K, V>` over `Vec`, static `&'static str`
     fault codes, and `#[cfg_attr(test, derive(Debug))]` keeps the full codec +
     verifier + Thompson NFA regex + `SsaVm` + BLAKE3-LtHash `.wasm` at
     **`126.2 KiB`** (`0.64 ms` cold instantiation).
   - Differential testing between `WasmCoreEngine` and `ReferenceInterpreter`
     caught that `allocate_seq` sequence allocations inside a handler turn must
     roll back alongside `TxOverlay` tuple writes whenever a later instruction
     faults (`FuelExhausted` or `ConfidentialControlFlowLeak`).
3. **Two-Stage `TrustGate` interaction with Stage-2 `valueRefDischarges`:**
   - Stage 2 (`checkBoundary`) normally passes
     `admitsRulesOfKind("not-value-intrinsic")` because Stage 1 (`observeSlot`)
     already evaluated location-scoped value-intrinsic exchange rules before
     input joins. When a `<TrustedSurface>` review supplies Stage-2
     `valueRefDischarges` (`CaveatScreened(valueRef)`), Stage 2 must re-enable
     value-intrinsic exchange rules (and bypass the boundary memo cache) so the
     freshly discharged value-bound witness can fire its matching rule.
4. **Partition admission ceiling vs. row `declared` confidentiality:**
   - `sharedPartitionMaxExistenceConf` on a `Statement` schema is strictly a
     partition-routing predicate (`canFlow(existenceConf,
     sharedPartitionMaxExistenceConf)`). Never copy it onto `header.declaredConf`:
     doing so taints `Public` statements written into a space-ceiling board with
     `Space(Board)`.
5. **Narrow-waist `top_k(K)` `mat` checkpoints and wake ownership:**
   - Serializing all `N = 10,000` Tier-1 scan rows into a `top_k(50)` `mat`
     checkpoint added `~77 ms` of cold-wake deserialization even though
     `rowsVisited` on `cur` was `50`. Capping `top_k(K)` `mat` checkpoints to
     the sorted top `max(4 * K, 256)` binary tuples keeps `COLD` wake `O(K)`
     regardless of history size.
   - `ServerFirstScreenAssembler` must let `DemandIvmEngine.pull()` drive
     `TupleStore.wakeFromCold()` rather than waking the store beforehand, so the
     engine deterministically enters Regime 5 (`loadMatCheckpoint` + tail delta
     replay).
6. **Lazy single-slot projection on `Cold` `1,000`-row scans & `Maintained`
   `viewerCache` reuse:**
   - Reusing the frontier-guarded `viewerCache` on `Maintained` pulls (cleared
     automatically on every touching delta or policy epoch bump, and bypassed
     for single-use grants / `valueRef` discharges) drops `Maintained` `K = 50`
     reads from `0.29 ms` to **`1.5 µs`**.
   - On `Cold` `1,000`-row one-shot scans over Stage A `@db/sqlite` FFI, eager
     full-row JS object decoding creates a `~3.0–3.4 ms` FFI/allocation floor
     (`<= 4.0 ms` p95). Hitting `< 0.5–1.0 ms` median on `1,000`-row `Cold`
     scans requires evaluating predicates directly against lazy `16 B`-directory
     `readBinaryTupleSlot` slices inside Rust before materializing surviving JS
     objects.
   - Like `aggregate`, `distinct` must normalize `(createdSeq: 0, opIdx: 0)` on
     emitted deduplicated tuples so duplicate insert/retract orderings never
     drift from a full-recomputation oracle.
7. **macOS `fsync` vs. `F_FULLFSYNC` benchmark parity, WAL tail seek, and
   fail-closed enclave wake:**
   - On macOS/APFS, Rust/Deno `syncDataSync()` invokes `fcntl(fd, F_FULLFSYNC)`
     (`~3.8–4.0 ms` NVMe cache flush per unbatched commit), whereas SQLite's
     default `PRAGMA synchronous = FULL` uses `fsync()` (`~0.42 ms`) unless
     `PRAGMA fullfsync = ON` is set. Storage A/B attribution runs must match
     `fullfsync` settings (or compare group-commit bursts, where
     `MmrSlottedTupleStore` completes `100` waves in `11.0 ms` vs. `13.1 ms` on
     SQLite).
   - Storing `appliedCheckpointWalOffset` alongside `appliedSeq` lets `COLD`
     MMR recovery `seek()` directly to uncheckpointed tail frames, and any
     `EnclavePageAuthenticationError` during `wakeFromCold()` must leave
     `isParkedCold() === true` so retries cannot observe partial state.
8. **Cross-actor / cross-server `ConfClassId` wire dictionary re-stamping:**
   - Because `ConfClassId: u32` integers are local to each `SpaceActor`'s
     `ConfClassInterner`, `CFT1` binary tuple `16 B` slot directories carry
     sender-local IDs. Every cross-space and federated `ZSetDelta` frame must
     ship a compact per-frame `(wireLabelIdx -> §4.6.4.1 redacted
     InternedConfClause[])` table and re-stamp the `16 B` slot directory into
     the receiver's interner on arrival.
9. **`SpaceActor.parkCold()` must evict `DemandIvmEngine` `mat` maps after
   checkpointing so `COLD` parking and checkpoint wakes stay `O(K)` in RAM:**
   - Double-GC heap profiling (`runHeapProfileSlice` under
     `--v8-flags=--expose-gc`) caught that closing only the backing
     `SqliteTupleStore` file descriptor on `parkCold()` leaves any previously
     materialized `scan` + `top_k` `Map`s alive in V8 heap (`13.17 MiB` at
     `N = 10,000`). Flushing the `max(4K, 256)`-capped `mat` checkpoint and
     calling `DemandIvmEngine.evictToCold()` + `SplitCfcEngine.clearCaches()`
     inside `SpaceActor.parkCold()` drops `COLD` space retention to
     **`10.10 KiB`/space** (`1,010.0 KiB` across `100` co-hosted spaces, `0`
     open FDs) and ensures subsequent wakes restore only the bounded `256`-row
     checkpoint (**`506.5 KiB`** total server retained heap at `N = 10,000`,
     matching `578.3 KiB` at `N = 100`).
10. **Sink boundary ceilings must be separated from data confidentiality classes
    in `ConfClassInterner` to prevent $2^V$ viewer power-set blowup:**
    - `TrustGate.createDisplayBoundaryProfile(viewerPrincipal)` interns one
      display sink ceiling per distinct viewer/voter. Joining sink boundary
      ceilings into the same pairwise closure table as data confidentiality
      classes materializes $2^V$ subsets across $V$ viewers (`50` Lunch Poll
      voters) and runs $2^V$ CNF solver calls per handler dispatch. Marking sink
      ceilings `boundaryCeilingOnly: true` and closing only over
      `confInterner.dataClassIds` keeps the exported `.wasm` lattice $O(1)$
      (`<= 4` classes) even with thousands of viewers.
11. **Lazy `O(1)` `tupleResolver` in `.wasm` view kernels, `WasmArena`
    pre-verified SSA caching, and mechanical host-purity enforcement:**
    - View `filter` / `map_project` `.wasm` kernels declaring
      `declaredReadRelations` (such as point lookups into `Messages`, `Rooms`,
      or `RoomMembers`) must resolve tuples on demand through
      `StepError::NeedsTuple` + `tupleResolver` rather than eagerly scanning
      base tables per row (which turns $10{,}000$-row pulls into $10^8$ tuple
      serializations), while caching encoded wire bytes on the host and keeping
      a 16-entry verified `TypedSsaFunction` cache in `WasmArena`.
    - `runtime/compiled-runtime/test/purity-gate.test.ts` mechanically enforces
      that `rust/`, `src/`, `demo/server.ts`, and `demo/ui-html.ts` contain zero
      use-case-specific identifiers so evaluation benchmarks always measure
      self-contained compiled `.tsx` patterns rather than handwritten host
      TypeScript.
