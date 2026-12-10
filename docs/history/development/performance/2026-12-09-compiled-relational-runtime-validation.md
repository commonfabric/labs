---
status: historical
created: 2026-12-09
archived: 2026-12-09
reason: "Empirical validation, 289-file pattern corpus lowering census, differential oracle results, Slices A-D 50 ms RTT and federated benchmarks, and engineering lessons from building @commonfabric/compiled-runtime"
---

# Compiled relational runtime implementation and validation measurements, December 2026

## Scope and measurement conditions

This record captures the empirical measurements, differential oracle verdicts,
pattern lowering census, and implementation findings from building and running
`@commonfabric/compiled-runtime` against
[the compiled relational runtime plan](../../../plans/compiled-relational-runtime.md)
and [the December 2026 baseline](2026-12-08-in-process-benchmark-baseline.md).

- Hardware and runtime: Apple M5 Max, macOS, `Deno 2.9.8`, `rustc 1.93.0`
  (`edition = 2024`, targets `wasm32-unknown-unknown` and
  `aarch64-apple-darwin`), `@db/sqlite@0.13.0` (`WAL`, `synchronous = FULL`,
  `WITHOUT ROWID`).
- Mandatory realism gates active across all runs (`7` interleaved trials per
  slice via `runtime/compiled-runtime/scripts/run-validation-slices.ts`):
  - Enforced Contextual Flow Control (`enforce-strict` posture via
    `SplitCfcEngine`, differential-tested against `@commonfabric/runner/cfc`);
  - File-backed WAL durability (`fdatasync` / `PRAGMA synchronous = FULL` on
    temporary on-disk SQLite and `CFW1` MMR directories);
  - `50 ms` client-to-server and inter-server WAN round-trip times (`25 ms`
    one-way via `SimulatedRttTransport`, mechanically billing
    `clientRoundTripCount` and `interServerRoundTripCount`);
  - Cold opens starting from `parkCold()` (`0` open file descriptors, `0`
    in-memory operator state) and empty client caches;
  - Deterministic history invariance checked across `N = 100` and `N = 10,000`
    off-window rows with fixed `K = 50` viewports.

## 1. Automated repository pattern lowering census

`runPatternCorpusCensus` analyzed all non-test `.ts` and `.tsx` pattern modules
under `patterns/system`, `patterns/product`, `patterns/apps`,
`patterns/examples`, and `patterns/showcase` (excluding `*.test.ts(x)`, iframe
`guest.*`/`contract.ts`, and `tools/`):

| Metric | Count | Share |
| --- | ---: | ---: |
| Pattern source files scanned | `289` | `100%` |
| Total callbacks / bodies analyzed (`1,367` reactive, `677` handlers, `70` pattern bodies) | `2,114` | `100%` |
| `direct-lowered` (`GraphIr` + declarative JSX/expressions) | `1,951` | `92.29%` |
| `pure-local-loop-ssa` (fuel-metered `TypedSSA`: `56` loops, `12` `let` reassignments, `6` `try..catch`) | `74` | `3.50%` |
| **Combined lowered without `LegacyCompartmentNode`** (Go/No-Go gate `>= 90%`) | **`2,025`** | **`95.79%`** |
| `reactive-write-refactor` (`22` `cell-set-in-reactive`, `1` `cell-push-in-reactive`) | `23` | `1.09%` |
| `legacy-compartment` (`60` `Date.now()`, `6` `Math.random()`, `0` `eval`/`Proxy`/`async`/timers) | `66` | `3.12%` |

Auto-lowering `Date.now()` (`60` sites) to `event.timeSec * 1000` and
`Math.random()` (`6` sites) to `seeded_rand_u64` inside deterministic handlers
eliminates `100%` of observed `LegacyCompartmentNode` fallbacks and raises
direct lowering to **`98.91%` (`2,091 / 2,114`)**.

## 2. Core Rust `.wasm`, CFC, and storage microbenchmarks

| Subsystem | Measured | Plan budget / `main` baseline |
| --- | --- | --- |
| Shared `compiled_runtime_core.wasm` artifact (`4,690` LOC safe Rust) | `129,216 B` (`126.19 KiB`) | `< 128 KiB` cold-open budget |
| `WasmCoreEngine.create()` cold `.wasm` instantiation | `0.64 ms` (`0.06 ms` warm module clone) | vs. `117.6 ms` JS compile+eval on `main` (`> 180x`) |
| `WasmCoreEngine.executeFunction()` (4-op kernel across WASM ABI) | `5.58 us` (`2.29 us` Reference Interpreter) | vs. `230-355 us` SES callback crossing on `main` |
| `WasmLtHashAccumulator.addElement()` (`2,048 B` `BLAKE3-LtHash`) | `5.15 us` | `O(\|Delta\|)` order-independent state root |
| `ProjectionLayoutCache` `FieldUid` slot-offset lookup | `10.7 ns` | `0` runtime JSON Schema walks |
| Wide CFC commit check (`800` reads, `200` writes, `1,000` entities) | `0.198 ms` median (`0.133 ms` min) | `<= 0.1-0.3 ms` target vs. `23.0 ms` on `main` (`~116x`) |
| `SqliteTupleStore` `1`-event durable WAL commit / `100`-event group burst | `0.424 ms` / `13.10 ms` | `<= 1.5 ms` / `<= 25 ms` targets |
| `MmrSlottedTupleStore` `1`-event `F_FULLFSYNC` / `100`-event group burst | `4.042 ms` / `11.01 ms` | Faster than SQLite on `100`-event bursts and `50`-delta catch-up (`0.302 ms`) |

## 3. Slice A — `LunchPoll` shared CRUD, burst, attribution, and crash drill

Measured across `7` interleaved rounds on file-backed `SqliteTupleStore` (`WAL`,
`synchronous = FULL`), `enforce-strict` `SplitCfcEngine`, `WasmCoreEngine`
verified handlers, and `50 ms` client-to-server RTT:

| Journey / metric | `N = 100` (median / p95) | `N = 10,000` (median / p95) | Target (median / p95) | Invariants |
| --- | ---: | ---: | ---: | --- |
| Local feedback to author (`0` RTT) | `0.033 / 0.184 ms` | `0.836 / 2.555 ms` | `<= 16.7 / 50 ms` | `clientRoundTripCount = 0` |
| Durable confirmation to author (`1` RTT) | `50.49 / 53.31 ms` | `51.02 / 51.77 ms` | `<= 100 / 200 ms` | `walRecordsPerEvent = 1` |
| Shared CRUD (author -> second viewer, `1` RTT) | `50.47 / 50.91 ms` | `51.03 / 51.47 ms` | `<= 100 / 250 ms` | `rowsVisited(10,000) = rowsVisited(100) = 1` |
| `3`-viewer convergence | `50.44 / 50.74 ms` | `50.72 / 51.01 ms` | `<= 150 / 300 ms` | `oracleParityOk = true` |
| `10`-viewer convergence | `50.44 / 50.62 ms` | `51.06 / 51.79 ms` | `<= 150 / 300 ms` | `oracleParityOk = true` |
| `100`-vote concurrent server burst (`commitGroup`) | `5.62 / 9.23 ms` | `7.47 / 9.27 ms` | `<= 25 / 60 ms` | `> 1,500x` faster than `11.6 s` on `main` |

**4-arm interleaved attribution at `N = 10,000` (`7` rounds, median / p95):**
- Arm A (JSON Schema walk + derived tally + VDOM SQLite writes): `4.32 / 5.24 ms`
- Arm B (raw single-row SQLite WAL write): `0.095 / 0.128 ms`
- Arm C (unfused `Cold` binary tuple scan + `SplitCfcEngine`): `22.06 / 22.66 ms`
- Arm D (compiled `WasmCoreEngine` + `SplitCfcEngine` + WAL + incremental IVM):
  `1.01 / 1.08 ms`

**Timezone rollover & CFC §8.10.7 crash drill:**
- Zero-commit viewer timezone rollover (`America/Los_Angeles` -> `Asia/Tokyo`)
  invalidated the `Parked` frontier with `0` WAL writes and re-hit on subsequent
  pulls.
- Mid-send crash recovery delivered `1` logical message (`status: "sent"`,
  `recordedAtSeq > stagedAtSeq`) on the idempotent sink, fenced the
  non-idempotent sink (`status: "fenced-ambiguous"`, `0` post-fence retries),
  and converged all `3` optimistic client replicas with `0` negative
  multiplicities.

## 4. Slice B — `Topics` `100 -> 10,000`, §8.17 backlinks, and 5 pull regimes

| Workload (`enforce-strict` CFC) | Measured (median / p95) | Target (median / p95) | Work counters & baseline comparison |
| --- | ---: | ---: | --- |
| Topic create + RE2 `@top/n` + CFC + `K=50` (`N=100` / `N=10,000`, compute-only) | `0.046 / 0.131 ms` (`100`); `0.076 / 0.123 ms` (`10k`) | `<= 0.2 / 0.8 ms` | `rowsVisited(10,000) = rowsVisited(100) = 50` |
| Topic create + RE2 + CFC + `K=50` (`N=10,000`, durable WAL) | `0.543 / 2.244 ms` | `<= 1.5 / 4.0 ms` | `walRecordsPerEvent = 1` |
| `2,000`-row 2-hop relational join (`2,008` joined rows) | `0.560 / 1.616 ms` | `<= 0.4-1.0 ms` | vs. `67-107 ms` on `main` (`> 100x`) |
| `Maintained` pull (`K = 50` at `N = 10,000`) | `0.0015 / 0.0089 ms` | `<= 0.1 / 0.4 ms` | `1.5 us` median (`viewerCache` hit) |
| `Maintained` `217`-topic CLI summary survey | `0.062 / 0.327 ms` | `<= 1.5 / 4.0 ms` | `29,986 B` wire vs. `3.5-5.1 s` & `24.7 MB` on `main` |
| `Parked` freshness frontier hit (`10,000` unrelated commits) | `0.0006 / 0.015 ms` | `<= 0.02 / 0.1 ms` | `rowsVisited = 0` |
| `Parked` `50`-delta Aspect-posting catch-up (`10,000` unrelated commits) | `0.808 / 0.995 ms` | `<= 1.0 / 3.0 ms` | `rowsVisited = 50` |
| `Cold` one-shot unmaterialized pull (`1,000` SQLite rows over FFI) | `3.421 / 3.525 ms` | `<= 4.0 ms` p95 | `0` WAL writes, `0` retained `mat` state |
| `COLD` parked-space disk wake + checkpoint + tail replay | `3.121 / 3.638 ms` | `<= 15 / 40 ms` | `0` open FDs while parked; `~7,000x` over `22 s` on `main` |
| `200` unique `ConfClassId` spill (`> 64` `EffectiveMask`) / `500`-edge hub | `0.287 / 0.537 ms` / `0.356 / 1.015 ms` | `O(1)` / `O(\|Delta_out\|)` | `spilledOracleParityOk = true`; `0` idle parked WAL writes |

CFC §8.17 Alice vs. Bob backlink truth table verified `3` shared edges for both
viewers on the shared universe, `4` for Alice vs. `"refused"` for Bob under
`rowMode: "fail"` over the union universe, and `3` + a §8.17.2 `SkipAuditRecord`
(`skippedStrataCount = 1`) for Bob under `skipPolicy: "audited"` +
`rowMode: "cleared"`, with Alice's private backlink isolated on `aliceUserSeq = 1`.

## 5. Slice C — Cold-open `Home` and `FabriChatRoom` (Modes A, B, and C at `50 ms` RTT)

All trials started with all backing `SqliteTupleStore`s in `COLD` zero-FD state
and empty client caches over a `50 ms` RTT link (`clientRoundTripCount = 1`):

| Surface & history scale | Mode A (median / p95, wire) | Mode B (median / p95, wire) | Mode C (median / p95, wire) | Invariance & notes |
| --- | --- | --- | --- | --- |
| `Home` (`N = 100`) | `51.85 / 52.73 ms` (`4,585 B`) | `51.80 / 52.81 ms` (`8,796 B`) | `51.74 / 52.29 ms` (`9,619 B`) | `rowsVisited = 8` |
| `Home` (`N = 10,000`) | `51.66 / 52.19 ms` (`4,601 B`) | `51.66 / 52.03 ms` (`8,812 B`) | `51.62 / 51.76 ms` (`9,635 B`) | `rowsVisited(10k) = rowsVisited(100) = 8` (`323x` vs. `16.7 s` `main`) |
| `FabriChatRoom` (`N = 100`, `K = 50` + `5` badges) | `52.00 / 53.17 ms` (`12,017 B`) | `52.08 / 52.34 ms` (`18,848 B`) | `52.08 / 52.16 ms` (`30,435 B`) | `rowsVisited = 50`; Mode C `headChunk` at `25 ms`, `0` adoption DOM mutations |
| `FabriChatRoom` (`N = 10,000`, `K = 50` + `5` badges) | `102.13 / 106.97 ms` (`12,220 B`) | `103.70 / 107.29 ms` (`18,951 B`) | `102.62 / 109.07 ms` (`30,738 B`) | `rowsVisited(10k) = rowsVisited(100) = 50`; `< 250 / 500 ms` budget by `2.4x` |
| First-time `Home` creation (`3` SQLite stores) | `56.63 / 58.28 ms` (`1,465 B`) | — | — | `1` RTT; `< 500 / 1,000 ms` budget by `8.8x` |
| `<TrustedSurface>` cross-space disclosure (`10,000` msgs) | `50.22 / 50.67 ms` (`1` RTT) | — | — | Server `verifyGestureAtHead()` = **`29.04 us` median** (`< 50 us`) |

## 6. Slice D — Co-hosted `100`-space `Weaver` fan-out and `50 ms` WAN federation

| Multi-space / federated workload | Measured (median / p95) | Target (median / p95) | Round trips & verification |
| --- | ---: | ---: | --- |
| Co-hosted `2`-space zero-copy foreign join | `0.059 / 0.075 ms` | `<= 0.3 / 1.0 ms` | `0` JSON serializations, `0` schema walks |
| Co-hosted cross-space `Rule` cascade (durable SQLite) | `0.697 / 0.899 ms` | `<= 3.0 / 8.0 ms` | `2` WAL records, §4.6.4.1 `CrossSpaceReference` redaction |
| `100`-space `Weaver` root summary + CFC labels (warm) | `2.476 / 3.105 ms` | `<= 5.0 / 15.0 ms` | `> 1,700x` faster than `4.2-6.3 s` p50 on `main` |
| `100`-space `Weaver` root summary (`100` `COLD` SQLite wakes) | `40.17 / 42.43 ms` | `<= 40 / 100 ms` | Single-process Deno run; multi-core Rust actors divide by core count |
| Federated `0`-WAN-RTT leased mirror join read | `0.027 / 0.104 ms` | `<= 0.5 / 1.5 ms` | `interServerRoundTripCount = 0`; pinned `(spaceDid, seq, mmrRoot)` witness |
| Federated `0.5`-WAN-RTT remote write -> local `Rule` commit | `25.71 / 25.99 ms` | `<= 30 / 65 ms` | `interServerRoundTripCount = 0.5` (`25 ms` WAN + `0.71 ms` compute/WAL) |
| Federated `1.0`-WAN-RTT `20`-space / `4`-server `SubPlanProjection` (warm) | `50.41 / 50.81 ms` | `<= 55 / 90 ms` | `interServerRoundTripCount = 1.0`; 3-hop remote join; `16 B` `FrontierUnchanged` |
| Federated `1.0`-WAN-RTT `20`-space / `4`-server `SubPlanProjection` (`COLD`) | `57.47 / 58.08 ms` | `<= 70 / 130 ms` | `interServerRoundTripCount = 1.0`; wakes `20` `COLD` remote SQLite stores |
| Federated `1.0`-WAN-RTT `VerifyReceiptFresh` fenced commit | `50.24 / 50.33 ms` | `<= 55 / 100 ms` | `interServerRoundTripCount = 1.0`; mid-lease revocation push verified (`25.05 ms`) |
| `v2 -> v3` offline clone migration (`migrateV2SnapshotOnClone`) | `86.96%` row reduction | `> 80%` reduction | Drops `computed:` / `[UI]` docs; `100%` exported entity equivalence |

---

## Measurement Scope Qualifications & Post-Review Audit (`#10472`)

Independent probing and review of the December 2026 prototype (`@commonfabric/compiled-runtime` at `c42dbdfdc6`) identified important boundaries on what the figures above did and did not exercise, recorded here so future comparisons do not misread in-process prototype numbers as end-to-end browser-harness validation:

1. **In-process vs. socket-injected transport & browser rendering:** Slices A, C, and D (`run-validation-slices.ts`) ran client and server actors inside one Deno process, computing `totalEndToEndMs` by adding `simulatedNetworkMs` (`50 ms`) to measured in-process compute/SQLite times rather than injecting latency across a real OS socket with headless Chrome rendering.
2. **macOS `PRAGMA synchronous = FULL` vs. `PRAGMA fullfsync = ON`:** SQLite WAL benchmarks above ran with `PRAGMA synchronous = FULL` and `fullfsync` off (`~0.42 ms` per unbatched commit on macOS/APFS, vs. `~3.9–4.0 ms` when `PRAGMA fullfsync = ON` flushes stable media caches).
3. **Cache-hit medians vs. first-read / post-write / second-viewer reads:** The initial 7-sample `runFaithfulPatternsBenchmark` loop timed 7 back-to-back reads without intervening writes (`1` cold scan + `6` `viewerCache` frontier hits, where `p95` at `N = 7` equals the sample maximum), and `SpaceHost` originally released view demand leases at mount (`0` views kept in `Maintained` state). Separating **first cold read**, **read immediately after a write**, **a second viewer's first read**, and **repeated cached reads**—with active `Maintained` view leases and `>= 200` samples for `p95`—is mandatory for all subsequent rounds.
4. **Correctness & noninterference gates fixed/recorded during review:** Probing also surfaced (and added regression gates for) implicit-flow leaks through early `return`, single-arm variable mutation, `assert()` fault codes, and caller-visible `fuelUsed`/audit counters; indirect `.wasm` `declaredReadRelations` view invalidation (`RoomMembers` inside `Rooms` filter); durable `event_nonce` and dynamic `ConfClassId`/`IntegRecordId` catalog persistence across SQLite close/reopen; cutoff-backed refill on truncated `max(4K, 256)` `top_k` checkpoints; and zero-silent-drop compiler diagnostics on unsupported TypeScript constructs.
