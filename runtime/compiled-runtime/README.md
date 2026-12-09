# `@commonfabric/compiled-runtime`

Compiled, relational execution substrate for Common Fabric patterns, combining:

- **Compiler & Pattern Lowering Census (`src/compiler/`)**: Static analysis and
  ahead-of-time lowering of legal TypeScript/JSX patterns into content-addressed
  `PlanBundle`s (`GraphIr` + `TypedSsa` + `UiSurfaceManifest` +
  `LegacyCompartmentNode` fallbacks) with explicit compile-time cost
  diagnostics.
- **Safe-Rust Verifier, SSA Bytecode VM & Reference Interpreter (`rust/`,
  `src/vm/`)**: `#![forbid(unsafe_code)]` linear-time `PlanVerifier`,
  deterministic `SsaVm` over 16-byte-slot binary tuples with register
  `(confId, integId)` sidecars and `BLAKE3-LtHash`, compiled to one shared
  `.wasm` artifact and paired with a canonical TypeScript Reference Interpreter.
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
- **Clearance-Sound Demand IVM, Statements & Rules (`src/ivm/`)**: Owned
  `Relation`s, multi-issuer `Statement`s in named universes (`skipPolicy`, §8.17
  `fail` vs. audited `cleared`), Tier-1 MVCC join probes and stratified
  integer/decimal aggregates (`EffectiveMask` spill), Tier-2 `leftJoin` / keyset
  `topK` / `distinct`, all five server demand/pull transitions, and autonomous
  `Rule`s.
- **Server Cold-Load Modes, Hybrid UI, Optimism & `<TrustedSurface>`
  (`src/ui/`)**: Cold-load Modes A, B, and C (streaming authenticated HTML +
  Declarative Shadow DOM), `SlotBindingHandle`, `@virtualFor`, zero-commit
  cleared LLM token streaming, sealed `<cf-iframe>`,
  `ConfirmedViewState ⊕ Rebase(pending_ring)`, and `< 50 µs` Live Point-Witness
  Read Cone `<TrustedSurface>` verification at `head`.
- **Co-Hosted Actor Pool, Federated Server Mesh & Coexistence
  (`src/federation/`, `src/slices/`)**: Per-space actor sharding, `50 ms` WAN
  lease-backed federated projection mirrors (`0`-RTT read, `0.5`-RTT delta
  push), `1.0`-RTT `SubPlanProjection` query shipping, `1.0`-RTT parallel
  `VerifyReceiptFresh` fences, `BridgeMembrane`, and validation Slices A–D.
