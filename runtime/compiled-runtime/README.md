# `@commonfabric/compiled-runtime`

Compiled, relational execution substrate for Common Fabric patterns, combining:

- **Compiler & Declarative UI Lowering (`src/compiler/`, `src/stdlib/`)**:
  Static analysis and ahead-of-time lowering of legal TypeScript/JSX patterns
  (`pattern(() => { ... })`) into content-addressed `PlanBundle`s (`GraphIr` +
  `TypedSsa` + declarative `UiSurfaceManifest.uiTree` + `confClasses` +
  `wishBindings`) with explicit compile-time cost diagnostics and zero
  pattern-specific heuristics. Callbacks using dynamic JS constructs outside the
  relational/SSA subset emit `LegacyCompartmentNode` descriptors so census and
  migration tooling can report exact coverage.
- **Safe-Rust Verifier, SSA Bytecode VM & Reference Interpreter (`rust/`,
  `src/vm/`)**: `#![forbid(unsafe_code)]` across every inner Rust engine module
  (`core_types`, `verifier`, `vm`, `lthash`)—covering the linear-time
  `PlanVerifier`, deterministic `SsaVm` over 16-byte-slot binary tuples with
  register `(confId, integId)` sidecars, `BLAKE3-LtHash`, RE2-subset NFA regex
  matching, extended Unicode grapheme segmentation, and transactional
  relation-key scanning—wrapped by a thin `#[unsafe(no_mangle)]` C-ABI arena
  export shim (`rust/lib.rs`, `#![deny(unsafe_op_in_unsafe_fn)]`, operating over
  safe `WasmArena` byte buffers with zero raw pointer dereferences), compiled to
  one shared `128,049 B` (`125.05 KiB`, `< 128 KiB`) `.wasm` artifact and paired
  with a canonical TypeScript Reference Interpreter.
- **Split Interned CFC Engine (`src/cfc/`)**: Low-cardinality syntactic CNF
  `ConfClassId` interning, `ExpiryTimerWheel`, sorted-slice `IntegRecord`
  provenance and value-bound witnesses, §8.12.8 four-component row headers, and
  Two-Stage `TrustGate` CNF exchange delegating cache misses to
  `@commonfabric/runner/cfc`.
- **Two-Stage `TupleStore` & Split Security Planes (`src/store/`)**: SQLite WAL
  `WITHOUT ROWID` backend and native Single-WAL BLAKE3 MMR + 4-tier slotted
  binary store with per-user confidential partitions (`userSeq`), Branch-Global
  `space.sec` (_then/now_ intervals, `LinearNullifierSet`, §8.10.7 post-send
  `EgressOutcome`), and Per-Branch `DeclaredPolicyRatchet` /
  `WriteAuthBindings`.
- **Clearance-Sound Compositional Demand IVM, Statements & Rules (`src/ivm/`)**:
  Owned `Relation`s, multi-issuer `Statement`s in named universes (`skipPolicy`,
  §8.17 `fail` vs. audited `cleared`), compositional topological DAG evaluation
  across Tier-1 MVCC join probes / stratified multi-measure integer & decimal
  aggregates (`EffectiveMask` spill) and Tier-2 `left_join` / `map_project` /
  keyset `top_k` / `distinct`, parameterized views, cross-space `wish` bindings,
  all five server demand/pull transitions, and autonomous `Rule`s.
- **Generic `SpaceHost` & `PlanBundleRuntime` (`src/runtime/`)**:
  Pattern-agnostic multi-space runtime mounting arbitrary compiled `.tsx`
  `PlanBundle`s over per-space `SqliteTupleStore`s, resolving cross-space
  `wishBindings`, pulling `DemandIvmEngine` views, evaluating
  `UiSurfaceManifest` descriptors, and dispatching `.wasm` mutations with zero
  use-case-specific hooks. Under its default `strictWasmIsolation: true` policy,
  `PlanBundleRuntime` rejects any bundle containing a `LegacyCompartmentNode` or
  any function rejected by the Safe-Rust `.wasm` `PlanVerifier`.
- **Server Cold-Load Modes, Hybrid UI, Optimism & `<TrustedSurface>`
  (`src/ui/`)**: Cold-load Modes A, B, and C (streaming authenticated HTML +
  Declarative Shadow DOM), `SlotBindingHandle`, `@virtualFor`, zero-commit
  cleared LLM token streaming, sealed `<cf-iframe>`,
  `ConfirmedViewState ⊕ Rebase(pending_ring)`, and `< 50 µs` Live Point-Witness
  Read Cone `<TrustedSurface>` verification at `head`.
- **Co-Hosted Actor Pool, Federated Server Mesh & Validation Benchmarks
  (`src/federation/`, `benchmarks/`)**: Per-space actor sharding, `50 ms` WAN
  lease-backed federated projection mirrors (`0`-RTT read, `0.5`-RTT delta
  push), `1.0`-RTT `SubPlanProjection` query shipping, `1.0`-RTT parallel
  `VerifyReceiptFresh` fences, `BridgeMembrane`, validation Slices A–D, and
  GC-stabilized V8 heap / `.wasm` arena / SQLite disk profiling
  (`runHeapProfileSlice`).
- **Self-Contained Common Fabric Patterns (`patterns/*.tsx`)**: Pure
  TypeScript/JSX pattern modules (`profile-home.tsx`, `lunch-poll.tsx`,
  `topics.tsx`, `topic-detail.tsx`, `fabrichat-room.tsx`,
  `fabrichat-manager.tsx`) declaring their own relations, CFC confidentiality
  classes, `GraphIr` derived views, `.wasm` handlers, and JSX `[UI]` templates
  with zero host-side wrapper code (enforced by `test/purity-gate.test.ts`).
  Includes hardened capability and caller-identity checks, isolated
  confidential-stratum sequence allocators (`TeamCounters` and
  `TeamChatCounters`, keeping public sequence counters untouched by `team-eng`
  activity), explicit incomparable lattice joins (`team-eng ⊔ owner-private`)
  for personal `.uhot` room/note state, and separate stable insertion-order
  voting cards (`optionsListView`) vs. live tally-ranked leaderboards
  (`rankedOptionsView`).
- **Pattern-Agnostic Playground & `@commonfabric/ui` Integration (`demo/`)**:
  Generic `SpaceHost` HTTP + WebSocket server (`demo/server.ts`), in-memory
  `@commonfabric/ui` v2 Lit `cf-*` Web Component bundler
  (`demo/cf-ui-bundle.ts`, served at `GET /assets/cf-ui.js`), live companion
  visual explainer route (`GET /explainer`), and generic declarative `UiNode`
  client renderer (`demo/ui-html.ts`), configured via `demo/seed.ts`
  (`deno task demo` inside `runtime/compiled-runtime/`, listening on
  `http://127.0.0.1:8788` by default) alongside the live TypeScript/JSX ->
  `PlanBundle` + `.wasm` verifier playground and Cold-Load, Federation, and Heap
  benchmarks.

## Measured Pure-`.tsx` & Validation Benchmarks (Apple M5 Max, Deno 2.9.8)

All six application modules (`patterns/*.tsx`, `298.7 KB` / `291.7 KiB` of
TypeScript/JSX source) compile ahead-of-time into `120` `.wasm`-verified
`TypedSsaFunction`s (`52` relations/statements, `177` `GraphOperator`s, `22`
`UiSurfaceManifest`s, `0` `LegacyCompartmentNode`s, `128,049 B` / `125.05 KiB`
`compiled_runtime_core.wasm`), verified across `33` Deno test suites (`345` test
steps) and `16` Rust unit tests, and execute 100% through `SpaceHost` +
`PlanBundleRuntime` + `DemandIvmEngine` with zero use-case-specific host code
(enforced by `test/purity-gate.test.ts`):

| Workload                                                                             | Measured Median                                                                       | Notes & Scaling Invariant                                                                                                                                        |
| ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| AOT compile + Safe-Rust `.wasm` `PlanVerifier` (all 6 `.tsx` modules)                | `111.9–137.6 ms` compile / `15.2–18.2 ms` verify                                      | `298.7 KB` (`291.7 KiB`) TypeScript/JSX -> `120` verified SSA functions (`52` relations, `177` operators, `22` surfaces, `0` legacy nodes)                       |
| `Topics` `K = 50` active board open (`4,222 -> 5,229` topics) & `top/45` detail      | `0.241 ms -> 0.156 ms` board / `326–333 µs` detail                                    | `O(K)` invariant across `+1,000` archived topics (`13,161` comments, `4,529` crossrefs)                                                                          |
| `Topics` `top/42` inbound hub backlinks & live `.wasm` `submitTopic` + WAL           | `39.4–46.2 µs` backlinks / `1.08–3.15 ms` submit                                      | Thompson NFA `@top/N` extraction inside `.wasm` + CFC §8.17 `SkipAuditRecord`                                                                                    |
| `Cozy Lunch Poll` single `castVote`, `10×10 = 100` burst, & `10k` civil-day rollover | `0.431 ms` vote / `11.69 ms` batched (`45.6–59.4 ms` unbatched) / `0.586 ms` rollover | `commitGroup` vs `100` sequential durable WAL dispatches (`main` `10`-session OCC burst: `11.6 s`, `1,608` retries, server-exec off); `0` WAL writes on rollover |
| `FabriChat` `K = 50` room open (`N = 100` vs `N = 10,000` messages)                  | `0.325–0.496 ms` @ `10k` (vs `0.455–0.674 ms` @ `100`)                                | Narrow-waist `topK(50)` + `O(1)` `tupleResolver` before 5-way `leftJoin`                                                                                         |
| Cold open @ `50 ms` RTT (`Home` Mode C / `FabriChatRoom` Mode A, `N = 10,000`)       | `52.8 ms` (`Home`, `9.6 KB`) / `115.8 ms` (`Room`, `12.2 KB`)                         | `1` HTTP RTT; `rowsVisited(10,000) === rowsVisited(100)`                                                                                                         |
| Co-hosted `100`-space warm fan-out & `4`-server `50 ms` WAN `20`-space pull          | `2.71 ms` (`100` spaces) / `50.46 ms` (`4` WAN servers)                               | `0.033 ms` (`0`-RTT) leased mirror read; `25.75 ms` (`0.5`-RTT) delta push                                                                                       |
| Memory & `.wasm` arena (`--expose-gc`, `N = 10,000`, `K = 50`)                       | `506.5 KiB` woken server / `5.89 KiB` client / `247.4 MiB` burst RSS                  | `0 B` `.wasm` arena growth across `10,000` calls; `0 B` net retained burst leak                                                                                  |

## Companion Visual Explainer & Clean-Slate `compiled-row-runtime` Synthesis

The architecture, latency decomposition, and interactive simulator for this
substrate live in
[`docs/plans/compiled-relational-runtime.md`](../../docs/plans/compiled-relational-runtime.md)
and its companion visual walkthrough
[`docs/plans/compiled-relational-runtime-explainer.html`](../../docs/plans/compiled-relational-runtime-explainer.html)
(served live at `GET /explainer` by `deno task demo`).

Empirical measurements and security audits across this package directly shape
the clean-slate `compiled-row-runtime` specification:

- **Unified native/WASM Rust core entered once per batch**: One
  `#![forbid(unsafe_code)]` Rust core workspace (isolated behind minimal WASM
  export and server SQLite FFI shims) compiles natively for the server and to
  WebAssembly for the browser, entering once per batch, read, gesture, or frame
  over a persistent chunked columnar memory image rather than crossing a
  host↔WASM boundary per row.
- **Plain-JS-executable TypeScript declarations, `.lock` lineage & structural
  binding**: Patterns declare typed row state and queries using standard
  TypeScript types and plain-JavaScript collection methods, backed by
  core-minted identities, first-class `Principal` references, `owner`-keyed
  row-owned sub-pattern state, committed `.lock` `FieldId`/`SiteId` lineage
  within a pattern, and symbol-resolved structural cross-pattern binding.
- **Structured control flow, monotonic branch labels & static CFC diagnostics**:
  Functions lower to a single-pass-verifiable structured control-flow IR with a
  strictly growing per-run branch label, per-stratum confidential sequence
  counters and explicit incomparable lattice joins (such as
  `team-eng ⊔ owner-private`), a Rust CFC kernel written directly from
  specification pseudocode under `check-cfc-correspondence`, and compile-time
  static CFC flow diagnostics reporting forbidden writes alongside their
  tainting read chains.
- **Single SQLite WAL store with visibility-led indexes & integrated search**:
  Each space persists in one SQLite WAL database (`PRAGMA fullfsync = ON` on
  macOS) using visibility-class-led indexes `(vis_class, key, id)`,
  recompute-first view semantics with targeted per-operator incremental
  maintenance, and clearance-partitioned SQLite `FTS5` full-text and
  `sqlite-vec` nearest-neighbor vector search.
- **Decoupled `cf-*` UI handles & row-bound `<TrustedSurface>` attestations**:
  Kept `@commonfabric/ui` `cf-*` components bind through a
  zero-runtime-dependency handle contract under a whole-client JS + `.wasm`
  cold-open byte ceiling, while `<TrustedSurface>` actions verify row-bound
  nonces, disclosure digests, and signatures at `head`.
