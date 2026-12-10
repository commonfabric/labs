# `@commonfabric/compiled-runtime`

Compiled, relational execution substrate for Common Fabric patterns, combining:

- **Compiler & Declarative UI Lowering (`src/compiler/`, `src/stdlib/`)**:
  Static analysis and ahead-of-time lowering of legal TypeScript/JSX patterns
  (`pattern(() => { ... })`) into content-addressed `PlanBundle`s (`GraphIr` +
  `TypedSsa` + declarative `UiSurfaceManifest.uiTree` + `confClasses` +
  `wishBindings`) with explicit compile-time cost diagnostics and zero
  pattern-specific heuristics.
- **Safe-Rust Verifier, SSA Bytecode VM & Reference Interpreter (`rust/`,
  `src/vm/`)**: `#![forbid(unsafe_code)]` linear-time `PlanVerifier`,
  deterministic `SsaVm` over 16-byte-slot binary tuples with register
  `(confId, integId)` sidecars, `BLAKE3-LtHash`, RE2-subset NFA regex matching,
  extended Unicode grapheme segmentation, and transactional relation-key
  scanning, compiled to one shared `< 128 KiB` `.wasm` artifact and paired with
  a canonical TypeScript Reference Interpreter.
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
  use-case-specific hooks.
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
- **Pattern-Agnostic Playground (`demo/`)**: Generic `SpaceHost` HTTP +
  WebSocket server (`demo/server.ts`) and generic declarative `UiNode` client
  renderer (`demo/ui-html.ts`), configured via `demo/seed.ts` (`deno task demo`
  inside `runtime/compiled-runtime/`, listening on `http://127.0.0.1:8788` by
  default) alongside the live TypeScript/JSX -> `PlanBundle` + `.wasm` verifier
  playground and Cold-Load, Federation, and Heap benchmarks.
