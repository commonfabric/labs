---
status: historical
created: 2026-12-09
archived: 2026-12-09
reason: "Ledger of what the compiled relational runtime prototype's own documents state (pull request #10472 at c42dbdfdc6); evidence for the lessons record beside it."
---

# Ledger A: what PR #10472's own documents say

Source: the branch of pull request commonfabric/labs#10472 at commit `c42dbdfdc6`. Part of
[the lessons record](lessons.md).

Documents read, and the short names used below:

| Short name | Path | Read |
| --- | --- | --- |
| PLAN | `docs/plans/compiled-relational-runtime.md` (1,521 lines) | in full |
| VAL | `docs/history/development/performance/2026-12-09-compiled-relational-runtime-validation.md` (151 lines) | in full |
| README | `runtime/compiled-runtime/README.md` (85 lines; the only `*.md` under `runtime/compiled-runtime/`, which has no `docs/` folder) | in full |
| PRBODY | PR description, `gh pr view 10472 --repo commonfabric/labs --json body` | in full |
| EXPL | `docs/plans/compiled-relational-runtime-explainer.html` | **partly**: only chapter 10 "Deliberate Tradeoffs & Residual Risks", the "Phase 0 Gate" paragraph, chapter 11 (attribution table and lesson list), and the first part of the simulator script. It was not in the requested reading list. Entries that rest on it alone are marked "EXPL only". |

Line numbers are for the files at commit `c42dbdfdc6`. "§" numbers without a file name are PLAN section numbers. Quotes are verbatim, with backticks dropped.

Entry ids run A-001 onward through all sections.

---

## Lessons the authors recorded

### From PLAN §9 "Implementation feedback and lessons for a clean-slate build" (lines 1383–1521)

PLAN line 1388 calls these "nine consolidated engineering lessons"; the list has 11 numbered items, several with more than one bullet. Each bullet is one entry here.

- **A-001** Reactive-write detection over-reported. Quote: "Stopping reactive-write AST traversal at JsxAttribute event props and tracking lexical local collections eliminated 37+ false positives across the 289-file corpus, isolating the exact 23 genuine reactive-write sites." Where: PLAN §9 item 1, bullet 1 (1393–1399); EXPL ch. 11 lesson 1. Rule: a static check for writes inside reactive code must exclude JSX event-handler callbacks and writes to function-local collections.
- **A-002** Clock and randomness were the only unlowerable calls. Quote: "60 of 66 legacy-compartment sites are Date.now() and the remaining 6 are Math.random()." Lowering them in handlers to `event.timeSec * 1000` (with an info diagnostic about 1 s quantization) and `seeded_rand_u64` raised direct lowering from 95.79% to 98.91%. Where: PLAN §9 item 1, bullet 2 (1400–1404); VAL §1 (53–56). Rule: give handlers a deterministic clock and seeded entropy from the start, and lower the standard calls to them.
- **A-003** Skip-policy check looked at the wrong table. Quote: "Compile-time CFC §8.17 skipPolicy checks on rowMode: 'cleared' must inspect the joined tableKind === 'statement' (Statement / AspectDef) rather than the left-hand owned base Relation (which defaults to skipPolicy: 'forbidden')." Where: PLAN §9 item 1, bullet 3 (1405–1408). Rule: a policy check on a join must read the policy of the joined (right-hand) relation, not the base relation.
- **A-004** Rust 2024 export attribute is unsafe. Quote: "Enforce #![forbid(unsafe_code)] on every internal module (core_types, verifier, vm, lthash) and keep only a ~200-LOC outer cdylib arena shim under #![deny(unsafe_op_in_unsafe_fn)] with zero raw pointer dereferences." Where: PLAN §9 item 2, bullet 1 (1411–1415). Rule: a "no unsafe" claim for a Wasm core has to be scoped per module, with the export shim kept separate and small.
- **A-005** Standard library features exceed the Wasm size budget. Quote: "Standard Rust HashMap / BTreeMap, format!() panic formatting, and unconditional #[derive(Debug)] push the shared browser .wasm past 190 KiB." The fix was `SortedMap<K, V>` over `Vec`, static `&'static str` fault codes, and `#[cfg_attr(test, derive(Debug))]`, giving 126.2 KiB. Where: PLAN §9 item 2, bullet 2 (1416–1421). Rule: a binary size budget needs a list of forbidden library features and a size check from the first commit.
- **A-006** Sequence allocations must roll back with tuple writes. Quote: "allocate_seq sequence allocations inside a handler turn must roll back alongside TxOverlay tuple writes whenever a later instruction faults (FuelExhausted or ConfidentialControlFlowLeak)." Found by differential testing between `WasmCoreEngine` and `ReferenceInterpreter`. Where: PLAN §9 item 2, bullet 3 (1422–1425). Rule: every side effect of a handler turn, counters included, belongs to the transaction overlay; keep a second implementation to test against.
- **A-007** Stage-2 boundary check must re-enable value-intrinsic rules after a discharge. Quote: "Stage 2 must re-enable value-intrinsic exchange rules (and bypass the boundary memo cache) so the freshly discharged value-bound witness can fire its matching rule." Where: PLAN §9 item 3 (1426–1433); also §3.2 (760–763). Rule: a memoized label check must name the inputs that invalidate the memo; evidence supplied at check time is one of them.
- **A-008** Partition routing ceiling is not a row label. Quote: "Never copy it onto header.declaredConf: doing so taints Public statements written into a space-ceiling board with Space(Board)." Where: PLAN §9 item 4 (1434–1439); also §2.3 (527–529). Rule: keep "where a row may be stored" separate from "what label the row carries".
- **A-009** Checkpoint size governs cold-wake time, not rows visited. Quote: "Serializing all N = 10,000 Tier-1 scan rows into a top_k(50) mat checkpoint added ~77 ms of cold-wake deserialization even though rowsVisited on cur was 50." Fix: cap `top_k(K)` checkpoints at the top `max(4 * K, 256)` tuples. Where: PLAN §9 item 5, bullet 1 (1441–1445). Rule: bound checkpoint size by the window, and count deserialized rows as well as rows read from the base table.
- **A-010** The view engine must own the wake. Quote: "ServerFirstScreenAssembler must let DemandIvmEngine.pull() drive TupleStore.wakeFromCold() rather than waking the store beforehand, so the engine deterministically enters Regime 5 (loadMatCheckpoint + tail delta replay)." Where: PLAN §9 item 5, bullet 2 (1446–1449). Rule: one component decides the wake path; callers must not open the store first.
- **A-011** A per-viewer result cache gives the microsecond read. Quote: "Reusing the frontier-guarded viewerCache on Maintained pulls ... drops Maintained K = 50 reads from 0.29 ms to 1.5 µs." The cache is cleared on every touching delta or policy epoch bump and bypassed for single-use grants and `valueRef` discharges. Where: PLAN §9 item 6, bullet 1 (1452–1455). Rule: report cached-read and uncached-read times separately; the uncached maintained read was 0.29 ms.
- **A-012** Cold scan is limited by the FFI and JS object decoding. Quote: "eager full-row JS object decoding creates a ~3.0–3.4 ms FFI/allocation floor (<= 4.0 ms p95). Hitting < 0.5–1.0 ms median on 1,000-row Cold scans requires evaluating predicates directly against lazy 16 B-directory readBinaryTupleSlot slices inside Rust". Where: PLAN §9 item 6, bullet 2 (1456–1461). Rule: filter rows in the storage-side language before creating host-language objects. (The plan's own median target for this pull, ≤ 1.5 ms, was not met; see A-247 and A-347.)
- **A-013** `distinct` must normalize ordering fields. Quote: "distinct must normalize (createdSeq: 0, opIdx: 0) on emitted deduplicated tuples so duplicate insert/retract orderings never drift from a full-recomputation oracle." Where: PLAN §9 item 6, bullet 3 (1462–1464). Rule: any operator that collapses rows must emit a canonical row that does not depend on arrival order.
- **A-014** macOS sync calls differ between stores. Quote: "On macOS/APFS, Rust/Deno syncDataSync() invokes fcntl(fd, F_FULLFSYNC) (~3.8–4.0 ms NVMe cache flush per unbatched commit), whereas SQLite's default PRAGMA synchronous = FULL uses fsync() (~0.42 ms) unless PRAGMA fullfsync = ON is set." Where: PLAN §9 item 7, bullet 1 (1467–1473). Rule: storage comparisons must use the same flush call on both sides, or compare group-commit bursts.
- **A-015** Store the WAL offset with the applied sequence. Quote: "Storing appliedCheckpointWalOffset alongside appliedSeq lets COLD MMR recovery seek() directly to uncheckpointed tail frames". Where: PLAN §9 item 7, bullet 2 (1474–1475). Rule: a checkpoint records where replay starts in the log file, not only the sequence number.
- **A-016** A failed wake must leave the space parked. Quote: "any EnclavePageAuthenticationError during wakeFromCold() must leave isParkedCold() === true so retries cannot observe partial state." Where: PLAN §9 item 7, bullet 2 (1476–1477). Rule: wake is all-or-nothing.
- **A-017** Interned label ids are local to one interner. Quote: "Every cross-space and federated ZSetDelta frame must ship a compact per-frame (wireLabelIdx -> §4.6.4.1 redacted InternedConfClause[]) table and re-stamp the 16 B slot directory into the receiver's interner on arrival." Where: PLAN §9 item 8 (1478–1484); also §4.4 item 2 (888–891). Rule: an interned id never crosses a space or server boundary; the wire carries a dictionary.
- **A-018** Parking must drop materialized maps. Quote: "closing only the backing SqliteTupleStore file descriptor on parkCold() leaves any previously materialized scan + top_k Maps alive in V8 heap (13.17 MiB at N = 10,000)." Fix: flush the capped checkpoint, then `DemandIvmEngine.evictToCold()` and `SplitCfcEngine.clearCaches()`. Found by double-GC heap profiling. Where: PLAN §9 item 9 (1485–1497). Rule: measure retained heap after parking; closing file handles does not free operator state.
- **A-019** Per-viewer sink ceilings must stay out of the data-class closure. Quote: "Joining sink boundary ceilings into the same pairwise closure table as data confidentiality classes materializes 2^V subsets across V viewers (50 Lunch Poll voters) and runs 2^V CNF solver calls per handler dispatch." Fix: mark sink ceilings `boundaryCeilingOnly: true` and close only over `confInterner.dataClassIds`. Where: PLAN §9 item 10 (1498–1507). Rule: test label interning with many distinct viewers; anything interned per viewer must not enter a pairwise join table.
- **A-020** Point lookups inside view kernels must be lazy. Quote: "must resolve tuples on demand through StepError::NeedsTuple + tupleResolver rather than eagerly scanning base tables per row (which turns 10,000-row pulls into 10^8 tuple serializations)". Where: PLAN §9 item 11, bullet 1 (1508–1515). Rule: a kernel that declares read relations gets a lookup callback, never a pre-loaded copy of the relation.
- **A-021** Host-side caches for the Wasm boundary. Quote: "caching encoded wire bytes on the host and keeping a 16-entry verified TypedSsaFunction cache in WasmArena." Where: PLAN §9 item 11, bullet 1 (1515–1516). Rule: encoding a tuple and verifying a function are per-item costs at the Wasm boundary and need a cache.
- **A-022** Benchmarks need a mechanical check that the host contains no application code. Quote: "purity-gate.test.ts mechanically enforces that rust/, src/, demo/server.ts, and demo/ui-html.ts contain zero use-case-specific identifiers so evaluation benchmarks always measure self-contained compiled .tsx patterns rather than handwritten host TypeScript." Where: PLAN §9 item 11, bullet 2 (1517–1521); README (55–60, 70–74). Rule: a benchmark of "the runtime running a pattern" must be guarded against application logic written into the runtime.

### Lessons that appear only in the explainer (EXPL only)

EXPL chapter 11 is headed "16 Clean-Slate Implementation Lessons" (the table of contents says 14, an HTML comment says 12, PRBODY says 14). Lessons 1–5, 7–13, 15, 16 restate A-001 to A-022. Two have no counterpart in PLAN §9:

- **A-023** Human-readable numbers are application data, not runtime identity. Quote: "top/N is user-facing shorthand, not a runtime primitive: topics and messages key on opaque mint_cap of:fid1:... handles while userland Counters + TopicNames allocate top/N inside TxOverlay (rolling back atomically on any turn fault)." Where: EXPL ch. 11 lesson 6; PRBODY "Six Pure Untrusted .tsx Apps" bullet. Rule: entity identity is an opaque minted handle; sequential names are a pattern-level relation.
- **A-024** Patterns must import a DSL that cannot run in the host, and key pushdown must reach the last join. Quote: "Untrusted .tsx patterns must import a zero-host-execution DSL (pattern-dsl.ts) and run 100% through a pattern-agnostic SpaceHost + PlanBundleRuntime (strictWasmIsolation: true), using StepError::NeedsTuple for O(1) .wasm point reads and Magic-Sets key pushdown across terminal left_aspect_join views". Where: EXPL ch. 11 lesson 14; PRBODY (the DSL "throws unconditionally if invoked in host JS"). Rule: make it impossible for pattern source to execute outside the compiled path.

EXPL chapter 11's four-arm attribution table has a "What It Isolates" column with three stated conclusions:

- **A-025** Quote: "Proves raw SQLite durability is not the bottleneck—structural overhead above storage is." Where: EXPL ch. 11, Arm B row. Rule: do not start by replacing the storage engine.
- **A-026** Quote: "Even a minimal single-table JSON Schema + derived-doc write pays 45× raw storage cost." Where: EXPL ch. 11, Arm A row. Rule: schema walks and derived-document writes on the commit path are the cost to remove.
- **A-027** Quote: "Binary tuples + fast CFC alone cannot beat O(N) scans; incremental IVM is mandatory." Where: EXPL ch. 11, Arm C row (22.06 ms, 21.8× slower than Arm D at 10,000 rows). Rule: a faster encoding without incremental maintenance does not meet the targets.

### Diagnosis statements about the current runtime (PLAN)

- **A-028** Quote: "pattern logic accounts for roughly 0.07%–2.8% of wall-clock CPU; the remaining 97%–99.9% goes to learning what a pattern is while running it". The list of causes: JSON Schema walks on every read, diff and watch refresh; dynamic read journals for CFC envelopes per commit; persisting `computed` outputs and virtual-DOM nodes as documents; a sub-piece per list element; SES membrane crossings. Where: PLAN intro (12–18). Rule: the rewrite's gains come from static knowledge of structure, not from faster pattern code.
- **A-029** Quote: "Restricting pattern code does not speed up Common Fabric by making pattern functions run faster—pattern code is already < 3% of CPU." It speeds it up "by letting the runtime know every relation schema, dependency edge, view template, and CFC label derivation without executing JavaScript". Where: PLAN §1.1 (294–297). Rule: judge each language restriction by what it lets the runtime know statically.
- **A-030** Quote: "Baseline SQLite I/O is fast; 90%+ of runtime cost sits above raw storage." Where: PLAN "Where time and memory go today", row 1 (223). Rule: same as A-025.
- **A-031** Quote: "User JS takes 0.21 ms; runtime re-walks the collection 4–5× against JSON Schema." Where: PLAN same table, handler-walk row (225). Rule: one traversal per read, driven by a compiled layout.
- **A-032** Quote: "O(N) parent array rewrite, schema re-traversal, and sub-piece coordination." (cause given for note create/remove growing from 14.2 ms to 66.9 ms). Where: PLAN same table (226). Rule: appending to a collection must not rewrite the parent.
- **A-033** Quote: "Per-row sub-piece instantiation (5,504 VDOM sinks and 190 commits on a 30-message load". Where: PLAN same table, FabriChat row (229). Rule: no per-row instance, sink, or commit on load.
- **A-034** Quote: "Clients/server persist derived tallies and VDOM documents; 111 ms per serving cycle". Where: PLAN same table, LunchPoll row (230); Topics row (231) adds "57 KB/topic metadata & persisted computed: rows". Rule: derived values and UI nodes are not stored.
- **A-035** Quote: "Handler takes 3–8 ms, waiting behind 5–76 s synchronous stalls on one serial worker holding 93 spaces". Where: PLAN same table, Weaver row (232). Rule: one space's work must not queue behind another's.
- **A-036** Quote: "Un-interned JSON atom comparisons, per-commit read-journal walks, canonical activity digesting." (cause given for CFC prepare 3.5 → 23.0 ms). Where: PLAN same table (227). Rule: label comparison on interned ids; read sets known statically.
- **A-037** Quote: "Re-parsing emitted JS on load and crossing SES realm/proxy wrappers per callback." Where: PLAN same table (228). Rule: load a verified plan, not source.

### Statements about physics and measurement (PLAN)

- **A-038** Quote: "One-way uplink (25 ms) + one-way downlink (25 ms) + second-viewer frame paint (~16 ms) consumes ~66 ms before the server executes a single instruction." Where: PLAN "Physical sub-budget decomposition" (147–152). Rule: derive the server budget from the journey budget minus network and paint.
- **A-039** Quote: "4 sequential discovery round trips ... would spend 200+ ms on wire latency alone and miss 250 ms even if compute were instant." Where: PLAN same section (155–163). Rule: cold open is at most one application round trip.
- **A-040** Quote: "Client-to-server RTT (50 ms) can mask whether the server itself spent 0.2 ms or 15 ms". Where: PLAN "Server-only ... targets" (167–174). Rule: every regime also needs a server-only number.

### Design-rationale statements phrased as pitfalls (PLAN)

- **A-041** Quote: "Packing confidentiality, Expires(t), and per-row provenance (fetchedAt, valueDigest, TransformedBy) into one integer ID explodes label tables to O(N), while u64 integrity bitmasks overflow on parameterized atoms." Where: PLAN §3.2 (721–723). Rule: intern only the low-cardinality part of a label.
- **A-042** Quote: "Clearance filtering does not commute with non-monotone operators (leftJoin, topK, distinct)". Where: PLAN §4.2 (816–817). Rule: operators that do not commute with clearance are evaluated per viewer class.
- **A-043** Quote: "floating-point addition (f64) is disallowed in unordered incremental SUM/AVG because non-associativity causes retraction drift (i64, i128, or exact Decimal only)." Where: PLAN §4.2 (817–819). Rule: incremental aggregates use exact arithmetic.
- **A-044** Quote: "Stateless MVCC delta probes against pre/post-commit primary & refin indexes (avoiding 4×–6× DBSP arrangement RAM duplication!)". Where: PLAN §4.2 table, join row (825). Rule: joins probe existing indexes instead of keeping their own arrangements.
- **A-045** Quote: "Feeding optimistic deltas directly into client Z-sets and subtracting -Δ(I) on rejection creates negative multiplicities when concurrent foreign edits arrive first, while dropping a local overlay alone cannot cancel a dependent command already in flight". Where: PLAN §5.3 (1030–1033). Rule: confirmed state and pending predictions are kept apart; dependents name their predecessors.
- **A-046** Quote: "filtered or no-op server commits advance seq with empty view deltas" (given as the reason acknowledgment is by `intentId`). Where: PLAN §5.3 (1038–1039). Rule: acknowledge intents by id, not by observing a view delta.
- **A-047** Quote: "Putting DeclaredPolicyRatchet or WriteAuthBindings inside a branch-global table would cause a setsrc upgrade rehearsal on a branch to permanently mutate live main." Where: PLAN §6.1 (1091–1093). Rule: monotone policy state is per branch; revocations and grants are global.
- **A-048** Quote: "enclaves do not prevent a host from replaying an older disk snapshot". Where: PLAN §3.3 (792–793). Rule: irreversible effects need an external freshness witness.
- **A-049** Quote: "Plaintext mmap exposes pages to untrusted host kernels." Where: PLAN §3.1 (706). Rule: enclave mode encrypts and authenticates pages.
- **A-050** Quote: "re-running historical queries from a small undo buffer that wraps during slow human review on a busy social space" (the approach rejected for trusted gestures). Where: PLAN §5.4 (1048–1051, 1072–1074). Rule: verify a reviewed gesture against per-slot change sequences at head, not against a replay of history.
- **A-051** Admitted limitation. Quote: "true compromised-OS WYSIWYG requires an out-of-band or OS-trusted display". Where: PLAN §5.4 (1080–1083). Rule: state the trust boundary of trusted UI as the browser tab, not the OS.
- **A-052** Quote: "preventing an unprivileged member from inserting a private row into a shared table to force fail-mode refusals or 1-bit existence oracles." Where: PLAN §2.3 (522–527). Rule: private rows are stored in the issuer's partition, outside shared sequence numbers.
- **A-053** Quote: "once a handler branches on a secret, writes to lower-confidentiality targets are refused so fuel exhaustion cannot act as a 1-bit termination oracle." Where: PLAN §2.2 item 2 (470–472). Rule: fuel is hidden from pattern code and termination is treated as a flow.
- **A-054** Quote: "Raising a requiredIntegrity write floor never trusts historical rows silently (preventing integrity-floor laundering)". Where: PLAN §6.2 (1129–1132). Rule: a tightened floor needs a verifying migration or per-row checks on old descriptors.
- **A-055** Quote: "Wasmtime + Cranelift (~350k–500k LOC, cold JIT compilation latency, 4 GB guard-page virtual memory reservations, and recurring JIT sandbox-escape CVEs)" (given as the reason patterns are not each compiled to WebAssembly). Where: PLAN §1.2 (336–339). Rule: the trusted base is a small interpreter, not a JIT.
- **A-056** Quote: "avoiding 10–30 separate .wasm module instantiations on composite screens like Home or Loom." Where: PLAN §1.2 (362–364). Rule: one shared engine binary; patterns are data loaded into it.
- **A-057** Quote: "v2 keeps no historical SQLite table revisions" (so the import sequence becomes the first replayable table state). Where: PLAN §6.2 (1146–1149). Rule: migration of `SqliteDb` sidecars has no history to carry.

### The eight process rules (PLAN §7, lines 1160–1243)

Preamble (1162–1163): "Fast architectures regress into slow systems when everyday feature work adds hidden round trips, unindexed scans, main-thread stalls, or ratcheted thresholds."

- **A-058** Rule 1. Quote: "No latency claim or sign-off is accepted from loopback (0 ms RTT), in-memory emulated storage, CFC=off, or warm-cache-only harnesses." Where: PLAN §7 item 1 (1166–1174). Rule: the latency gate injects 50 ms RTT, runs strict CFC and real sync, covers all five pull regimes, and splits each trace into stage sub-budgets.
- **A-059** Rule 2. Quote: "At 50 ms RTT, one extra sequential round trip burns 50 ms." Gates assert hard ceilings on `clientRoundTripCount` and `interServerRoundTripCount`; "Any PR whose trace increments either round-trip counter fails CI." Where: PLAN §7 item 2 (1175–1190). Rule: count round trips and fail on an increase.
- **A-060** Rule 3. Quote: "Wall-clock timings fluctuate on shared CI runners; work counts do not." Counters: `rows_visited`, `index_seeks`, `cfc_checks`, `wal_bytes_written`, `dom_slot_mutations`, each asserted at N = 100 and N = 10,000 with K = 50. Where: PLAN §7 item 3 (1191–1200). Rule: scaling is gated on deterministic work counters.
- **A-061** Rule 4. Quote: "Writing mat checkpoints, PerSession UI state, or synchronous diagnostics on the commit or fan-out critical path is prohibited by architecture and asserted via wal_records_per_event == 1." Where: PLAN §7 item 4 (1201–1207). Rule: one WAL batch and one sync per input wave.
- **A-062** Rule 5. Quote: "the compiler emits an explicit cost diagnostic in PlanBundle (requiring an explicit opt-in annotation rather than silently degrading)." Each new runtime feature or CFC check declares whether its cost is at verify time, per `ConfClassId` memo, or per touched delta row; "recursive runtime schema or AST walks on hot paths are disallowed." Where: PLAN §7 item 5 (1208–1217). Rule: no silent O(N) fallback.
- **A-063** Rule 6. Quote: "Tail latency dies from head-of-line blocking—whether 93 spaces sharing one worker loop or a migration stalling a live vote." Where: PLAN §7 item 6 (1218–1228). Rule: per-space actors, fuel cap per turn, background work off the sequencer thread or in ≤ 1 ms slices, two UI flush lanes.
- **A-064** Rule 7. Quote: "Cold open (250 / 500 ms) degrades whenever convenience imports pull heavy code onto startup". Where: PLAN §7 item 7 (1229–1236). Rule: CI byte ceilings on bootstrap payload, `.wasm` size, and first-screen wire payload; optional subsystems load after first interactive paint.
- **A-065** Rule 8. Quote: "ceilings are never raised to make CI green—the change either pushes its work to compile or intern time in the same PR, or reverts for redesign." Requires ≥ 5 interleaved A/B pairs on matched fixtures. Where: PLAN §7 item 8 (1237–1243). Rule: budgets do not ratchet upward.

### Caveats stated inside measurement tables

- **A-066** Quote: "Single-process Deno run; multi-core Rust actors divide by core count". Attached to the 100-space cold-wake row, whose median (40.17 ms) is above its ≤ 40 ms target. Where: VAL §6, row 4 (145). Rule: a target that depends on parallel per-space workers has to be measured on parallel per-space workers; this run was one Deno process.
- **A-067** Quote: "Faster than SQLite on 100-event bursts and 50-delta catch-up (0.302 ms)". Attached to the MMR store, whose single-event commit is 4.042 ms with `F_FULLFSYNC`. Where: VAL §2, last row (69). Rule: see A-014; the single-event numbers for the two stores use different flush calls.
- **A-068** Quote: "Newer main (93e7cf5ed0) indexes membership in SQL (LIMIT 50) and serves as the live Phase 0 control." Attached to the Topics baseline row, whose 274 s and 2.6 GB figures are labeled "historical list-board seed". Where: PLAN "Where time and memory go today" (231). Rule: some `main` baselines predate fixes already on `main`.
- **A-069** Quote: "Mode C and Mode A pair as a hybrid default". Mode C for initial HTTP navigations; Mode A for in-session route transitions, with "2.1×–2.5× smaller wire payload than HTML+DSD". Where: PLAN §5.1 (985–993). Rule: first navigation and in-session navigation have different best delivery modes.
- **A-070** Quote: "We depart from legal TypeScript syntax only if a measured capability or performance cliff proves a major gap." Where: PLAN §1.1 (317–318). Rule: the authoring language stays legal TypeScript and JSX.

---

## Mechanisms and design decisions

### Compilation and execution

- **A-071 PlanBundle.** Signed, content-addressed output of the ahead-of-time compiler. Contains `GraphIR`, `TypedSSA`, `UiSurfaceManifest`, and legacy nodes; README lists `GraphIr + TypedSsa + UiSurfaceManifest.uiTree + confClasses + wishBindings`; PRBODY adds `HandlerManifest` and `ViewManifest`. Stated size 2–15 KB per bundle. Where: PLAN short version item 1 (30–46), §1.1 (329–332), §1.2 (362); README (5–10); PRBODY.
- **A-072 GraphIR.** Typed relational and incremental dataflow operators, demand edges, outbox sinks, static CFC label derivations, `writeAuthorizedBy` manifests, `UiSurfaceManifest` templates, rules. Where: PLAN short version (37–39), §1.1 (329–332).
- **A-073 TypedSSA.** Deterministic, fuel-bounded SSA bytecode for pure scalar kernels and handlers. Where: PLAN short version (40–46).
- **A-074 Untrusted ahead-of-time compiler.** Planned frontend: `oxc_parser` plus a persistent warm `tsgo` daemon, type-checking against `fabric-stdlib.d.ts` (< 1,500 lines) and per-module `.fabi` interface summaries, evaluating the top-level `pattern()` graph construction once at compile time. In the prototype the entry point is `compilePatternSource()` in `src/compiler/`. Where: PLAN §1.1 (323–332); PRBODY.
- **A-075 Pattern DSL that cannot run in the host.** `src/stdlib/pattern-dsl.ts`: "deno check-clean, throws unconditionally if invoked in host JS". Where: PRBODY "AOT TSX Compiler" bullet.
- **A-076 Compile-time diagnostics.** `UNSAFE_SKIP_POLICY` and `REACTIVE_WRITE_FORBIDDEN`; plus cost diagnostics for missing covering index or `LIMIT`, non-incremental recomputation, or legacy fallback, each needing an explicit opt-in annotation. Where: PRBODY; PLAN §7 item 5 (1208–1213); README (9–10).
- **A-077 Plan Verifier.** Safe Rust, linear time. Checks SSA register types, capability provenance (no string/number/hash-to-reference coercion, no space enumeration), fuel bounds, handler read/write set covers, and flow-label equations; acts as the trusted flow-precision component under CFC §8.9.1. Where: PLAN §1.2 (341–346).
- **A-078 Safe-Rust SSA bytecode VM.** Executes `TypedSSA` over descriptor-indexed binary tuples (README: 16-byte slots), kernel-owned capability slot tables, and a transaction write-back overlay; `#![forbid(unsafe_code)]` in `core_types`, `verifier`, `vm`, `lthash`. Native on server with canonical `f64` NaN normalization; one shared `.wasm` in the browser. Where: PLAN §1.2 (347–364); README (11–17).
- **A-079 Register label sidecars.** Each SSA register carries `(conf_id, integ_ref)` (README: `(confId, integId)`), with explicit `pc_push` / `pc_pop` instructions for control-flow labels; a fault code `ConfidentialControlFlowLeak` exists. Where: PLAN §1.2 (351–353), §9 (1425); PRBODY.
- **A-080 TxOverlay.** In-transaction write-back overlay giving read-your-own-writes inside loops and rolling back tuple writes and `allocate_seq` allocations on a turn fault. Where: PLAN §1.2 (349–351); PRBODY.
- **A-081 Fuel accounting.** Bytecode is fuel-bounded; the verifier checks fuel bounds; handler turns are capped at ≤ 1–2 ms; remaining fuel is hidden from pattern code; fuel exhaustion in a per-row projection quarantines only that row under its `ConfClassId`; fault code `FuelExhausted`. Where: PLAN §1.2 (344), §1.3 (411–413), §2.2 (468–472), §7 item 6 (1222–1223).
- **A-082 Host suspension for point reads.** The VM returns `StepError::NeedsTuple`; the host supplies the tuple through `tupleResolver` and resumes. Where: PLAN §9 item 11 (1510–1514); PRBODY.
- **A-083 WasmArena function cache.** 16-entry cache of pre-verified `TypedSsaFunction`s; host caches encoded wire bytes. Where: PLAN §9 item 11 (1515–1516).
- **A-084 One shared browser `.wasm`.** The Rust VM compiled once, "immutable, Cache-API-pinned", loading `PlanBundle` blobs. Where: PLAN §1.2 (360–364).
- **A-085 Reference Interpreter.** "defines the single ground-truth semantics for replay verifiers and differential optimizer testing"; README: written in TypeScript. Where: PLAN §1.2 (365–366); README (16–17).
- **A-086 LegacyCompartmentNode.** A `lift` or handler body the compiler cannot lower becomes an explicit node in `GraphIR` executing in SES over declared read/write schemas with conservative all-input join labels. Where: PLAN §1.2 (367–371).
- **A-087 strictWasmIsolation.** `PlanBundleRuntime` option that rejects any `LegacyCompartmentNode` or unverified function and imports nothing from `patterns/`. Where: PRBODY "Pattern-Agnostic PlanBundleRuntime"; PLAN (253–256).
- **A-088 SpaceHost and PlanBundleRuntime.** Pattern-agnostic multi-space runtime that mounts compiled bundles over per-space `SqliteTupleStore`s, resolves cross-space `wishBindings`, pulls `DemandIvmEngine` views, evaluates `UiSurfaceManifest` descriptors, and dispatches `.wasm` mutations. Where: README (36–41).
- **A-089 Declarative CFC floors in the runtime.** `ownerKeyParam`, `representsCallerCheck`, `spaceAccessCheck`, `adminMetaCheck` `IsAdmin`, `requiredIntegFloor`, `authoredByTupleChecks`, per-slot `profileFace` owner-integrity redaction. Where: PRBODY "Pattern-Agnostic PlanBundleRuntime".
- **A-090 systemBindings.** Handler inputs `callerDid`, `spaceDid`, `nowMs`, `nowIso` supplied by the runtime and described as unforgeable. Where: PLAN pure-`.tsx` table, `submitTopic` row (263).
- **A-091 Authoring surface.** `pattern`, `computed`, `handler`, `Relation`, `Statement`, `Rule`, and capability phantom types imported from `"commonfabric"`. Where: PLAN §1.1 (313–318).
- **A-092 Cell as the composition interface.** A cell gives "stable causal identity, a schema contract, and an authority boundary, without requiring a backing JSON document, scheduler node, or materialized value per intermediate step." Where: PLAN §1.1 (319–322).
- **A-093 Pattern corpus census.** `runPatternCorpusCensus` classifies each callback as `direct-lowered`, `pure-local-loop-ssa`, `reactive-write-refactor`, or `legacy-compartment`. Where: VAL §1 (38–56); PLAN §1.1 (299–311).
- **A-094 Language boundary.** Six excluded groups with replacements: (1) `eval`, `Function`, dynamic `import()`, `Proxy`, prototype mutation → `compilePattern` sink returning a `PlanCap`, mounted via `DynamicInstantiate`; (2) shared mutable heap aliasing, mutable module globals, class inheritance → unions, records, relations, local mutation of unescaped collections; (3) `any`, unchecked casts, unindexed dynamic keys → static schemas, `KeyedMap<K, V>`, `@openUnion`, `decodeJson<T>()`; (4) `async`, promises, timers, `Date.now()`, `Math.random()` → `QueryOutbox`, `CommandOutbox`, quantized `#now/N`, `event.timeSec`, event-bound seeded entropy; (5) unbounded loops/recursion, backtracking regex → fuel-metered loops, `BoundedFixpoint(maxDepth)`, linear-time RE2 intrinsics; (6) reactive computations that write → inverse `Statement` queries, schema migrations, keyed derived views, declared `Rule`s. Where: PLAN §1.3 table (375–382).
- **A-095 Pinned host library (`execution_profile_cid`).** Deterministic intrinsics pinned by content id. Where: PLAN §1.3 (384).
- **A-096 Dual-indexed UTF-8 strings.** Stored as UTF-8 with a 1-bit `is_ascii` flag, plus `str_*_utf16` intrinsics preserving UTF-16 code-unit offsets. Where: PLAN §1.3 (385–388).
- **A-097 Pinned regex, Unicode, URL, and calendar tables.** Rust NFA/DFA regexes (prototype: Thompson NFA `regex_extract_all`, RE2 subset), `is_rgi_emoji` (~15 KB trie; prototype `is_single_emoji`), WHATWG URL parsing, `Temporal` math against `UnicodeDataHash` and `TzdbSnapshotHash` snapshots in the space manifest; Hinnant `civil_from_days` in `.wasm`. Where: PLAN §1.3 (389–394), (264); PRBODY.
- **A-098 Replay-stable child identity.** Dynamic child creation keys identity on `(parentInstance, commandId, allocationSite, replayOrdinal)`. Where: PLAN §1.3 (395–397).
- **A-099 Event-bound entropy.** A labeled seed reserved once against the admitted `eventId`; retries never draw a second seed. Where: PLAN §1.3 (398–400).
- **A-100 TCB LLM/agent service.** `llmDialog`, `generateObject`, `agent()` leases run as outbox state machines with `schemaSanitizePromptInjection`, turn-local `{ "@cap": slotIdx }` handle tables with `Caveat("prompt-influence")`, and `observationCeiling` bounds. Where: PLAN §1.3 (401–406).
- **A-101 Zero-commit token streaming.** LLM tokens stream over WebSocket to cleared `<cf-chat>` clients; pattern code sees `{ status: "pending" }` until one settlement commit. Where: PLAN §1.3 (405–408), short version item 5 (94).
- **A-102 OAuth connectors.** Enqueue `CommandOutbox` intents "injected post-commit by the host credential vault". Where: PLAN §1.3 (408–410).
- **A-103 Per-tuple fault quarantine and RemoteState.** A faulting row is quarantined alone; cross-space reads return `RemoteState<P>` (`"ready" | "pending" | "unavailable"`), which normalizes missing, timed-out, and CFC-denied targets. Where: PLAN §1.3 (411–415).

### Capabilities, identity, and timing

- **A-104 Capability reference types.** `ComparableCap<T>`, `ReadCap<P>`, `WriteCap<T>`, `StreamCap<Event, Result>`; pattern bytecode never reads raw 128-bit entity ids, cannot enumerate a space, can only narrow rights; `Opaque<Ref>` forbids equality. Where: PLAN §2.1 (423–439).
- **A-105 Entity id minting.** Ids "derive deterministically at commit from a keyed function of a per-space secret, eventId, and creation ordinal." Prototype handles are `of:fid1:...` from `mint_cap`. Where: PLAN §2.1 (428–430); PRBODY.
- **A-106 Session handle tables.** References travel to clients as session-bound handles; the server refuses any event naming a handle not delivered to or created by that session, before any handler runs. Cross-space references store a `grantId` checked on every dereference. Where: PLAN §2.1 (430–433).
- **A-107 Selection taint and equality taint.** Filtering, joining, or ranking under confidentiality `S` attenuates emitted capability columns (`cap.linkConf := joinConf(cap.linkConf, S)`); comparing two handles taints the result with `a.linkConf ⊔ b.linkConf`. Where: PLAN §2.1 (434–439).
- **A-108 DirectoryCap for natural keys.** Keys such as `top/42`, slugs, emails resolve only through `DirectoryCap<Key, Ref<T>>`, which enforces hit/miss indistinguishability and taints the `Option` discriminant with `keyConf ⊔ directoryConf`. Where: PLAN §2.1 item 1 (441–444).
- **A-109 Tag discovery (`wish`).** Queries a bounded directory capability from the user's Home or space (`idx_wish_catalog`), testing cached projectability `(writerLayoutId, readerDemandId)`. Where: PLAN §2.1 item 2 (445–447).
- **A-110 External locators and ingestion.** External ids never convert to references; split-mint connector ingestion neutralizes link-shaped JSON keys and stamps `IngestedFrom`; `IngestChannel` webhooks authenticate proofs and append low-integrity records to one bound ingress relation. Where: PLAN §2.1 item 3 (448–453).
- **A-111 `keyOf(ref)` tokens.** One-way keyed tokens usable as local map keys, not convertible back to references. Where: PLAN §2.1 item 4 (454–456).
- **A-112 Wave-atomic release.** Pure functions evaluate in deterministic plan order under fixed fuel; wave outputs release only after wave completion. Where: PLAN §2.2 item 1 (463–467).
- **A-113 Coarse causal time.** `event.timeSec` freezes to a 1 s grid across a causal chain; views consume logged `#now/N` ticks (≥ 1 s). Where: PLAN §2.2 item 2 (468–470).
- **A-114 Root-domain ingress shaping.** After a small burst, delivery is shaped to ~1 Hz with a bounded queue of 256 and same-field edit coalescing, aggregated per `(spaceDid, rootPieceUid, authorityDomain)`. Where: PLAN §2.2 item 3 (473–477).
- **A-115 Quantized outbox release and fixed delay.** Sink requests leave only from committed outbox records on ticks of period `t`, bounding leakage to `log2(1 + W/t)` bits; where a wave can mix data that does not flow to a sink, the sink releases at `waveStart + W`. Where: PLAN §2.2 item 4 (478–485).
- **A-116 Isolated sequence counters.** `space`, each `user` partition, and client `session` storage have independent sequence numbers. Where: PLAN §2.2 item 5 (486–488).

### Data model

- **A-117 `Relation<T>` owned records.** Single-owner typed tuples under the relation's `writeAuthorizedBy` policy; ordered collections use fractional or sequencer-monotonic order keys per row. Where: PLAN §2.3 (492–495).
- **A-118 `Statement<R>`.** Multi-issuer rows stored in the issuer's authority domain, keyed `(subjectCap, targetCap, issuerPrincipal, statementId)`; commit enforces `existenceConf >= pc ⊔ subject.refConf ⊔ target.refConf`. Covers backlinks, memberships, reactions, and aspects. Where: PLAN §2.3 (496–501), short version item 2 (47–51).
- **A-119 Named universes and `accepted(by:)`.** Every backlink, membership, or aspect query reads explicitly bound statement-collection capabilities, filtered by a reader acceptance rule over issuer integrity. Prototype class: `StatementUniverseManager`. Where: PLAN §2.3 (502–506); PRBODY.
- **A-120 Cross-space `notice`.** For relations declared `announced`, Space A sends Space B a rate-bounded `notice(target, shapeHash, grantBackedRef)` when the statement's existence label permits. Where: PLAN §2.3 (507–511).
- **A-121 Trait Adapter Views.** Depth-1 acyclic views that project existing records into structural traits (`EntityBadge`, `Mentionable`) without changing the source pattern. Where: PLAN §2.3 (511–514).
- **A-122 Skip policy.** Each `StatementDef` / `AspectDef` declares `skipPolicy: "forbidden" | "audited"`; `"forbidden"` restricts reads to `rowMode: "fail"`; `rowMode: "cleared"` requires `"audited"` and emits a §8.17.2 `SkipAuditRecord`. Where: PLAN §2.3 (515–521, 531–538).
- **A-123 Per-user partitions.** Statements whose existence confidentiality does not flow to `sharedPartitionMaxExistenceConf` (default `Space(currentSpace)`) are stored in the issuer's per-user partition with its own `userSeq`; called `.uhot` in several places. Where: PLAN §2.3 (516–529), §4.3 (863–864).
- **A-124 Three query modes over mixed strata.** Ordinary `count` (`fail`): Alice 2, Bob refused. Shared-universe `count`: both 1. `clearedCount`: Alice 2, Bob 1 with audit. Where: PLAN §2.3 truth table (531–538); VAL §4 (118–122).
- **A-125 Aspect join API.** `AspectDef<Target, Payload, Cardinality, Skip>`, `Provenanced<T>` (`value`, `issuerDid`, `planHash`), `RelationQuery.withAspect` (`accept: "currentUser" | "spaceOwner"`) and `withAspects` (`accept: "anySpaceMember" | "spaceOwner"`, `rowMode` typed from `Skip`). Joined aspect presence carries `left.rowConf ⊔ left.id.refConf ⊔ statement.existenceConf`. Where: PLAN §2.3 code block and following paragraph (540–662).

### Storage

- **A-126 TupleStore boundary.** "All execution, IVM, and CFC machinery sits above a narrow TupleStore trait". Where: PLAN §3.1 (670).
- **A-127 Stage A SQLite store.** SQLite WAL, `WITHOUT ROWID`. Tables: `cur` (head binary tuples), `hist` (retained superseded base rows), `idx` (declared covering indexes carrying existence/key labels), `refin` (automatic inverse-reference index on every capability column), `notice`, `log`, `ckpt`, `label` / `integ`, `mat` (disposable caches), and monotone authority tables `grant`, `claim`, `egress`, `outbox`. Prototype class `SqliteTupleStore`. Where: PLAN §3.1 item 1 (672–679).
- **A-128 Stage B log.** Single BLAKE3 MMR WAL, one `fdatasync` per group-commit batch, committing `{ canonicalDeltas, newDictEntries, newCasBindings, stagedOutboxIntents, secOps, metadata }` in one append. Fixed 128 B hash-chained headers separate from reapable payloads; `history_floor_seq`; a never-truncated Governance & Descriptor sub-log. Prototype class `MmrSlottedTupleStore` with formats named `CFW1`, `CFT1`, `CFEP`. Where: PLAN §3.1 item 2 (680–690); PRBODY.
- **A-129 Per-segment Aspect posting index.** `aspectId -> [(seq, offset, len)]` in each WAL segment, used for O(|Δ|) catch-up of dormant views. Where: PLAN §3.1 (686–688), §4.3 (848–850).
- **A-130 Four-tier slotted store.** Dirty pages flushed every 50–100 ms with an `applied_seq` header. 16 B per-slot directory (`slotLabelRef`, `u48 lastSlotWriteSeq`, `capSliceDesc`, `valueOrRef`). Tier 1: ≤ 128 B inline. Tier 2: 128 B–16 KB in a slotted page arena. Tier 3: > 16 KB and immutable artifacts in CAS. Tier 4: collaborative text. Where: PLAN §3.1 (691–705).
- **A-131 Memory-first timing-normalized CAS.** Checks `cas_label_bindings` in RAM/index before touching the file system, and always stages and syncs uploads before link-or-discard. Where: PLAN §3.1 (699–702).
- **A-132 CrdtText sidecar.** Append-only op log with in-memory materialized UTF-8, stable range/point anchors, uniform column confidentiality, per-span integrity runs. Where: PLAN §3.1 (703–705).
- **A-133 Enclave page encryption.** Pages AEAD-encrypted bound to `(spaceDid, pageId, generation)` with hash-chained pointers verified into an enclave-RAM LRU cache. Where: PLAN §3.1 (706–709).
- **A-134 BLAKE3-LtHash state root.** ~2 KB (prototype: 2,048 B) homomorphic accumulator over `(key, canonicalRowHash, canonicalLabelHash)`, updated in O(|Δ|), never hashing node-local `u32` ids; paired with checkpoint-amortized 160-bit arity-16 `(entityUid || slotId)` PATRICIA radix roots and salted/padded checkpoints. Where: PLAN §3.1 (711–717); PRBODY.
- **A-135 Four-tier persistence rule.** Tier 1: logged if and only if it cannot be recomputed from earlier log entries. Tier 2: disposable `mat` for stateful operators over collections (≥ 256 rows or ≥ 1 ms rebuild fuel), tagged `(planHash, seqVector, policyEpoch)`, never in WAL or state root. Tier 3: fused or memoized operators, 0 bytes stored. Tier 4: parked spaces flush checkpoints and release all RAM and file descriptors. Where: PLAN §4.1 (805–812).
- **A-136 Checkpoint cap.** `top_k(K)` `mat` checkpoints hold at most the sorted top `max(4 * K, 256)` tuples. Where: PLAN §9 item 5 (1443–1445); heap table (243).

### CFC label engine

- **A-137 ConfClassId interning.** `u32` id for syntactically deduplicated CNF clauses, with no pre-exchange `Expires` subset absorption, plus a coarse fail-closed expiry bucket for Tier-1 bucketing. Prototype: `ConfClassInterner` inside `SplitCfcEngine`. Where: PLAN §3.2 (727–730); PRBODY.
- **A-138 ExpiryTimerWheel.** Exact `Expires(epochSec)` deadlines in a `(entityUid, slotId) -> minExpirySec` map driven by a per-space min-heap that emits `-1` retraction deltas on ≥ 1 s ticks. Where: PLAN §3.2 (730–733).
- **A-139 IntegRecord.** Sorted `u32` atom slices `(hereditary, valueBound, provenance)`, epoch-reclaimed; value-specific witnesses bound to `(entityUid, slotId, lastSlotWriteSeq)` so overwrites invalidate them. Prototype: `IntegRecordTable`. Where: PLAN §3.2 (734–739).
- **A-140 Four integrity transitions.** `exactCopy` keeps all three components; verified `project` keeps `hereditary` + `scopeProject(valueBound)` and drops `provenance`; `transform` intersects `hereditary` only; `pcIntegrity` branch meet intersects all three. Where: PLAN §3.2 (740–744).
- **A-141 Four-component row headers.** `declared`, `derived`, `shape` (frozen at creation, joined with container `iterate` on read), `linkCarried`; integrity is never unioned across components. Where: PLAN §3.2 (746–749); README (20).
- **A-142 TrustGate Stage 1 (`observeSlot`).** At source read, evaluates location-scoped value-intrinsic exchange rules against that slot's `derived` integrity before joining inputs; on a match against a viewer-relative `Concept(C)` emits a disjunctive alternative `TrustGate(I, C, homePolicyId)`. Where: PLAN §3.2 (750–756).
- **A-143 TrustGate Stage 2 (`checkBoundary`).** At display, write, or sink, memoizes `(exchangedConfId, boundaryProfileId, viewerEpoch, policyEpoch, grantEpoch) -> validUntilSec`; never caches single-use grants or `valueRef` discharges. Where: PLAN §3.2 (757–763).
- **A-144 Kernel delegation on cache miss.** Every interner miss evaluates the spec-pinned functions (prototype: `@commonfabric/runner/cfc`), records pre-diff attempted writes including no-op writes, and falls back conservatively when the acting user's trust closure excludes the flow-precision verifier. Where: PLAN §3.2 (764–771); README (21–22).
- **A-145 Boundary-only sink ceilings.** Display sink ceilings carry `boundaryCeilingOnly: true` and are excluded from the pairwise closure, which runs over `confInterner.dataClassIds`. Where: PLAN §9 item 10 (1498–1507).
- **A-146 Client render gate.** `CfcTrustedRenderProfile`: cache keyed `(policyId, sinkClass, viewerEpoch, labelId) -> { admitted, validUntilSec }`, with per-boundary blocked-slot refcounts propagating to enclosing `<cf-cfc-authorship>` boundaries and OPFS/session purge on `"redacted"` retractions. Where: PLAN §5.2 (1012–1016).

### Concurrency, outboxes, and rollback protection

- **A-147 Single sequencer per space.** Clients submit typed event intents; the sequencer orders inputs (events, effect completions, coarse clock ticks, event-seeded entropy, policy/grant records) and runs each handler against live state. No read-set validation on handlers. Where: PLAN short version item 3 (58–61), §3.3 (775–778).
- **A-148 Write guards and counters.** Disjoint row/column writes compose; user-facing overwrites carry `expectedRowSeq` CAS guards; `allocateSeq("top/")` allocates numbers synchronously in RAM; `CounterDelta` keeps `SmallMap<ConfClassId, u32>` contributor refcounts. Where: PLAN §3.3 (777–781).
- **A-149 Causal post-commit outbox.** Commit `seq` logs only `staged_outbox_intents[]`; dispatch re-verifies live authority, `valueDigest`, `destination`, `Expires(t)`; after send, an `EgressOutcome` commit at `seq' > seq` writes the permanent egress record before retiring the outbox row (`send → record → clear`); ambiguous non-idempotent crashes are fenced (`fenced-ambiguous`). Where: PLAN §3.3 (782–790); VAL §3 (97–101).
- **A-150 Cross-Space Transport Outbox.** Separate outbox for internal cross-space writes, applying §4.6.4.1 label metadata redaction; over QUIC with idempotent keys and `(causalRootId, hopCount, visitedSpaceBloom)` cycle bounds. Where: PLAN §3.3 (790–791), §4.4 item 4 (921–924).
- **A-151 Witness quorum.** Enclave mode countersigns `(spaceDid, seq, mmrRoot)` across a `2f+1` attested witness quorum before finalizing single-use grant consumption, ACL revocations, or irreversible egress; after restore the space stays read-only with effects disabled until the quorum establishes the latest suffix. Where: PLAN §3.3 (792–799).

### Incremental views and demand

- **A-152 Tier-1 / Tier-2 split.** Tier 1 runs once per space for operators that commute with clearance; Tier 2 runs per viewer or audience class for `leftJoin`, keyset `topK`, `distinct`. Step cost stated as O(|Δ_in| + |Δ_out|). Prototype: `DemandIvmEngine`. Where: PLAN short version item 4 (73–79), §4.2 (814–829).
- **A-153 Operator table.** `filter`/`map`/`project`: fused, per-row boundary check. Inner join: Tier 1 delta probes; left join: per-viewer match emitting `(left, None)`. Aggregates: `(groupKey, ConfClassId)` partial accumulators with contributor-label refcounts; `fail` refuses if any non-empty stratum is uncleared, `skip` sums cleared strata and audits. `topK`: sorted index with tie-breaker `(createdSeq, opIdx)`, `OFFSET` forbidden, O(K) keyset cursor per class plus `.uhot` merge. `distinct`: `(value, ConfClassId)` multiset. Rolling time windows: Tier-1 expiration wheel. Where: PLAN §4.2 table (822–829).
- **A-154 EffectiveMask spill.** Aggregates with more than 64 confidentiality classes spill to active `EffectiveMask(u, Op)` viewer masks. Where: PLAN §4.2 (826); short version (76–77).
- **A-155 Snapshot handles for reselection.** A projected member handle kept across a private reselection resolves to an immutable snapshot minted in a query-evaluator-only namespace. Where: PLAN §4.2 (831–834).
- **A-156 View states.** Operators are `Maintained`, `Parked`, or `Cold`. At `refcount == 0` an operator parks in a bounded LRU grace cache. Spaces with no demand leases after grace are evicted (`COLD`: zero RAM, zero file descriptors). Where: PLAN §4.3 (838–841), §4.1 tier 4 (812).
- **A-157 Five pull regimes.** `Maintained` pull; `Parked` frontier hit; `Parked` Aspect-posting catch-up; `Cold` one-shot unmaterialized pull (0 WAL writes, 0 retained heap); `COLD` parked-space disk wake (open store, load pinned bundle and `mat` checkpoint, replay tail). Where: PLAN target table 2 (186–194).
- **A-158 Magic-Sets pushdown and promotion.** Parameterized detail views push active keys upstream and promote to shared Tier-1 maintenance when `|activeKeys| > 0.2 × |Table|`. Where: PLAN §4.3 (842–843).
- **A-159 Dormant frontier.** Writes do zero work on `Parked` views. On pull a parked view compares `(boundCapSeqs, remoteFrontiers, policyEpoch, viewerTzBucket, validUntilSec)`; if stale and within `history_floor_seq`, it catches up through the Aspect posting index. Where: PLAN §4.3 (844–850).
- **A-160 Snapshot-plus-cursor handoff.** New subscriptions, retargeted links, rules, and migrations pin `(snapshotCut, logCursor)`, apply entries after the cursor with generation deduplication, and publish the new frontier before retiring old ranges. Where: PLAN §4.3 (851–854).
- **A-161 Autonomous Rules.** Declare `sponsor` / `installedBy` (re-verified on each firing), `on_event` or `coalesce` wake semantics, `(ruleId, ceilingClass)` partitioned fuel/LLM budgets, hop circuit breaker `maxHops = 8`. Coalesced firings persist a §8.9.2 activation record with every touched trigger address and pre-image label snapshot. Confidential rules run on the sponsor's per-user partition. Where: PLAN §4.3 (855–864).
- **A-162 viewerCache.** Frontier-guarded per-viewer cache of `Maintained` results. Where: PLAN §9 item 6 (1452–1455); VAL §4 (110).
- **A-163 Narrow-waist ordering.** `topK(50)` and O(1) `tupleResolver` are applied before a 5-way `leftJoin` in the FabriChat room view. Where: PLAN pure-`.tsx` table (265); README (82).

### Multi-space and federation

- **A-164 Per-space actors.** Each space is an independent actor on a multi-core Rust worker pool; co-hosted reads exchange immutable binary tuple slices, `LabelHash`/`ConfClassId` mappings, and `VerifyReceiptFresh` watermarks in shared memory. Prototype: `CoHostedActorPool`, `SpaceActor`. Where: PLAN §4.4 item 1 (872–880); PRBODY.
- **A-165 Leased federated projection mirror.** The source server maintains the grant-checked projected Z-set for the consumer's principal and pushes binary Z-set deltas over a persistent mTLS/QUIC connection; the consumer reads its local mirror with 0 WAN round trips. Prototype: `FederatedMesh`. Where: PLAN §4.4 item 2 (881–900).
- **A-166 Authority & Revocation Lease.** Short cryptographic lease with `validUntilSec`, paired with immediate push revocation; the consumer records pinned `(spaceBDid, seqB, mmrRootB)` witnesses in commits and fails closed (`RemoteState::Unavailable`) if the lease lapses while partitioned. Where: PLAN §4.4 item 2 (892–898).
- **A-167 Wire label dictionary.** Each delta frame carries `(wireLabelIdx -> redacted InternedConfClause[])`, re-stamped into the receiver's interner. Where: PLAN §4.4 (888–891), §9 item 8.
- **A-168 SubPlanProjection shipping.** The consumer ships the verified read-projection subgraph, column demand, and an optional `frontierCursor` in one parallel RPC per remote server; multi-hop joins colocated on the remote resolve there; a hit returns `FrontierUnchanged`. Where: PLAN §4.4 item 3 (901–914).
- **A-169 VerifyReceiptFresh fences.** High-consequence commits pipeline guard RPCs to all referenced remote servers in one parallel WAN round trip before local sync. Where: PLAN §4.4 item 4 (915–921).
- **A-170 Demand-leak rule for federation.** Outbound subscription wakes and cross-server pulls obey the §2.2 timing/release bounds. Where: PLAN §4.4 (898–900).

### First load, rendering, and optimism

- **A-171 Cold-load Mode A.** One-round-trip First-Screen Bootstrap Frame: bundle templates, viewer-cleared initial view rows, session handle table, watermarks; the server follows declared first-screen sub-plan edges across companion spaces in parallel. Stated as mandatory for every cold load. Prototype: `ColdLoadCoordinator`, `ServerFirstScreenAssembler`. Where: PLAN §5.1 item 1 (941–950), (985).
- **A-172 Cold-load Mode B.** Server also runs Tier-2 clearance, joins, locale formatting, and hole bindings, emitting pre-bound slot values, pre-checked render verdicts, and pre-minted action tokens; a < 15 KB inline shim stamps templates before `.wasm` loads. Where: PLAN §5.1 item 2 (951–959).
- **A-173 Cold-load Mode C (streaming HTML).** Head flush at t ≈ 25 ms with theme CSS and `modulepreload` hints while the space wakes; then server-rendered HTML with `<template shadowrootmode="open">`, with `CfcTrustedRenderProfile` enforced before any byte leaves; then a trailing binary chunk `(renderSeqVector, wireLabelIds, sessionHandles, viewRows)`. A < 5 KB inline shim captures composer intents; the client adopts the existing Shadow DOM. Where: PLAN §5.1 item 3 (960–977).
- **A-174 Hybrid default.** Mode C for initial HTTP document navigation, Mode A for in-session route transitions. Where: PLAN §5.1 (985–993).
- **A-175 Client renderer.** No VDOM cells in storage. Native path: `importNode(template.content, true)` patched by typed-array slot commands (`set-hole`, `list-insert`/`move`/`remove`, `region`). Lit path: ~120 `cf-*` components bind to `SlotBindingHandle<T>` backed by the client `.wasm` VM. Prototype demo renderer: generic `UiNode` renderer in `demo/ui-html.ts`. Where: PLAN §5.2 (997–1005); README (61–63).
- **A-176 `@virtualFor` and two-lane flush.** Large lists bind to keyset windows (~30–50 mounted rows at 10,000 topics); local gestures flush on the microtask lane, remote deltas coalesce onto `requestAnimationFrame`. Where: PLAN §5.2 (1006–1011).
- **A-177 Sealed `<cf-iframe>`.** Mandatory CSP (`default-src 'none'; ... connect-src 'none'`), `RTCPeerConnection` and DNS-prefetch neutered; the host tracks a monotone `iframePcLabel` and gates every outbound message, bridged SQLite write, and `ephemeralRoom` broadcast against it; guest events shaped at ~1 Hz; barred inside `<TrustedSurface>`. Where: PLAN §5.2 (1017–1026).
- **A-178 Client `session` storage.** Client-local, with its own sequence counter. Where: PLAN short version item 5 (94–95), §2.2 item 5.
- **A-179 Rebaseable optimism.** `VisibleView = ConfirmedViewState ⊕ Rebase(pending_ring)` over compiler-verified view-local predictors; `ConfirmedViewState` comes only from server `seq` deltas; intents are acknowledged by `intentId`. Prototype: `RebaseableOptimisticClient`. Where: PLAN §5.3 (1035–1039).
- **A-180 Predecessor naming.** A command submitted while observing an unconfirmed prediction names its confirmed base versions and predecessor `intentId`s; the server buffers out-of-order arrivals and cancels the dependent if a predecessor is refused or alters observed values or labels. Where: PLAN §5.3 (1040–1044).

### Trusted surface

- **A-181 Confirmed-only rendering.** `<TrustedSurface>` renders from `ConfirmedViewState` only, with empty-mounted `UserInput<T>` slots and `<UiPicker>` server-verified row keys. Where: PLAN §5.4 item 1 (1053–1056).
- **A-182 Host-owned chrome.** High-consequence actions open a host-owned top-layer `<dialog>.showModal()` outside every pattern's DOM, with closed Shadow DOM, `all: initial`, BiDi stripping, `isTrusted` checking; inline `<UiAction>` buttons require no ancestor `transform`/`filter`/`opacity < 1`, a stationary bounding rect, and ≥ 300 ms post-paint dwell. Where: PLAN §5.4 item 2 (1057–1063).
- **A-183 Gesture attestation and head verification.** `SignedGestureAttestation` fields: `planHash`, `surfaceId`, `renderSeqVector`, `reviewedRowVersions`, `userInputSlots`, `disclosureDigest`, `gestureNonce`, signature. The server checks plan endorsement, live ACLs/grants/policy epochs at head, `commitTimeSec - gestureTimeSec <= 5` for short intents, foreign `VerifyReceiptFresh` watermarks, and `lastChangeSeq <= renderSeq` for every disclosed, bound-argument, authorship-text, and option-label slot; aborts with `StaleDisclosureConflict` on drift. Prototype: `TrustedSurfaceVerifier`, `verifyGestureAtHead()`. Where: PLAN §5.4 item 3 (1064–1074); VAL §5 (136).
- **A-184 Server recomputation and single use.** The server recomputes the canonical `DisclosurePayload` and bound arguments, ignoring client-supplied ones, and atomically claims a single-use gesture event key. A 15 min undo ring is used only for non-disclosed reachability guards. Where: PLAN §5.4 (1072–1079).
- **A-185 WebAuthn step-up.** Hardware WebAuthn attests human presence over `disclosureDigest`. Where: PLAN §5.4 (1080–1083).

### Timeline, schema evolution, coexistence

- **A-186 Branch-global `space.sec`.** Journaled in the WAL with `(effectiveFromSecSeq, revokedAtSecSeq)` intervals. Holds space ACLs, `CfcGrant`s and revocations, `LongIntent` cancellations, `IngestChannel` revocations, a domain-gated `LinearNullifierSet`, and the `PermanentEgressJournal`. Prototype: `SpaceSecurityPlane`. Where: PLAN §6.1 item 1 (1095–1101).
- **A-187 Per-branch policy trees.** `DeclaredPolicyRatchet` (declared claims and `requiredIntegrity` floors) and `WriteAuthBindings`; forked O(1) on delta-overlay branches, irreversible across undo and point-in-time recovery within a timeline, ratcheted onto `main` only on merge. Where: PLAN §6.1 item 2 (1102–1108).
- **A-188 Transaction abort.** Discards the SSA write-back overlay before `seq` commit; no egress staged. Where: PLAN §6.1 table row 1 (1112).
- **A-189 Client optimistic rollback.** Drops the rejected `intentId` from `pending_ring`, rebases the rest, cancels in-transit dependents on the server. Where: PLAN §6.1 table row 2 (1113).
- **A-190 Multiplayer user undo.** An actor-attributed forward compensating command, checked by CAS or refcounted `CounterDelta(-d)` against server-only pre-images; strips foreign `value-bound` and `provenance` integrity and adds `TransformedBy(Undo, actor)`. Prototype: `applyUserUndo`. Where: PLAN §6.1 table row 3 (1114).
- **A-191 Rehearsal branch and merge.** Delta-overlay branch (`branchDeltas + forkSeq`, no copy-on-write page pinning) with cloned per-branch policy trees, consulting live `space.sec` with `sinkPolicy: "quarantine"`. Prototype: `TimelineBranchOverlay`. Where: PLAN §6.1 table row 4 (1115).
- **A-192 Owner space recovery.** Owner-quorum `RecoveryCommit(targetSeq)` at `headSeq + 1` under a fenced generation; leaves `space.sec` untouched, filters expired rows, restores bytes with original writer evidence, clamps each slot to `join(recordedDeclared, currentBranchDeclared)`, refuses the whole restore if any row fails a tightened floor. Prototype: `applyOwnerSpaceRecovery`. Where: PLAN §6.1 table row 5 (1116).
- **A-193 `fieldUid` descriptors.** Each column gets a permanent baseline-checked `fieldUid`, never reused, with `(writerDescriptorId, readerProjectionId)` offset tables. Additive, defaulted, or renamed changes rewrite no tuples; defaults stamp `(declaredConf, EMPTY_INTEG)`. Prototype: `ProjectionLayoutCache`, `SchemaEvolutionEngine`. Where: PLAN §6.2 (1120–1127); VAL §2 (66).
- **A-194 `pieceCodeEpoch` fencing and micro-batch migration.** Piece headers carry `pieceCodeEpoch: u64` in every handler/rule `readBasis`; tables over 4,096 rows migrate in `MigrateBatchCommit` micro-batches of ≤ 1 ms; contract breaks need Scoped Break Certificates. Where: PLAN §6.2 (1133–1139).
- **A-195 BridgeMembrane.** Legacy `v2` compartments receive `v3` capabilities only as frozen `BridgeCell` proxies tracked in a kernel `WeakMap`; `v2` link schemas are compiled once at bind time into binary-to-JSON emitters. Where: PLAN §6.2 (1141–1145).
- **A-196 `SqliteDb` sidecar cutover.** Existing patterns that commit `db.exec` with cell writes cut over as one fenced atomic group. Where: PLAN §6.2 (1146–1149).
- **A-197 Offline clone migration (`cf space migrate`).** Converts a `memory/v2` snapshot on a writable clone: drops `computed:` and `[UI]` documents, interns `cfc` envelopes, preserves `of:` identities and `op_*` text state, anchors the `v2` SHA-256 fingerprint in the log, asserts exported value and first-screen equivalence before cutover. Prototype function: `migrateV2SnapshotOnClone`. Where: PLAN §6.2 (1150–1156); VAL §6 (151).

### Validation method

- **A-198 Slices A–D.** A: `LunchPoll` shared CRUD and burst. B: `Topics` scale, five pull regimes, confidential backlinks. C: cold-open `Home` and `FabriChatRoom` under Modes A/B/C. D: co-hosted 100-space fan-out and WAN federation. Run by `scripts/run-validation-slices.ts`, 7 interleaved trials per slice. Where: PLAN §8.2 (1280–1304); VAL scope (22–23).
- **A-199 SimulatedRttTransport.** Injects 25 ms one-way on client and inter-server links and bills `clientRoundTripCount` and `interServerRoundTripCount`. Where: VAL scope (28–30).
- **A-200 Deterministic work counters.** `rowsVisited`, `walRecordsPerEvent`, `clientRoundTripCount`, `interServerRoundTripCount`, `oracleParityOk`, `spilledOracleParityOk` appear in result rows. Where: VAL §§3–6.
- **A-201 Four validation runs.** Run 1 differential semantic and privacy oracle; Run 2 four-arm factor attribution; Run 3 label-cardinality and hub stress; Run 4 crash and outbox recovery drill. Where: PLAN §8.2 item 2 (1309–1328).
- **A-202 Heap profiling harness.** `runHeapProfileSlice` under `--v8-flags=--expose-gc`, with a double full GC around each phase. Where: PLAN heap table heading (234–237).
- **A-203 Pure-`.tsx` benchmark.** `runFaithfulPatternsBenchmark`, 7 warm samples per operation, six pattern modules, guarded by the purity gate. Where: PLAN (251–256).

---

## Measurements

"Exercised" repeats what the document says the run did. Where a document gives no such statement the cell says "not stated".

### Conditions that apply to all VAL numbers (VAL lines 18–34)

- **A-204** Hardware and software: Apple M5 Max, macOS, Deno 2.9.8, rustc 1.93.0 (edition 2024; targets `wasm32-unknown-unknown` and `aarch64-apple-darwin`), `@db/sqlite@0.13.0` with WAL, `synchronous = FULL`, `WITHOUT ROWID`. The record names no browser.
- **A-205** 7 interleaved trials per slice.
- **A-206** CFC: `enforce-strict` posture through `SplitCfcEngine`, "differential-tested against @commonfabric/runner/cfc".
- **A-207** Durability: "fdatasync / PRAGMA synchronous = FULL on temporary on-disk SQLite and CFW1 MMR directories". PLAN §9 item 7 states that on macOS this SQLite setting uses `fsync()` (~0.42 ms), not `F_FULLFSYNC` (~3.8–4.0 ms).
- **A-208** Network: 50 ms round trips are simulated (25 ms one way) by `SimulatedRttTransport`, for both client-to-server and inter-server links.
- **A-209** Cold opens start from `parkCold()` (0 open file descriptors, 0 in-memory operator state) and empty client caches.
- **A-210** History invariance is checked at N = 100 and N = 10,000 off-window rows with K = 50.

### Pattern lowering census (VAL §1, lines 36–56; PLAN §1.1, lines 299–311)

| Id | What | Value | Dataset | Exercised |
| --- | --- | --- | --- | --- |
| A-211 | Files scanned | 289 | non-test `.ts`/`.tsx` under `patterns/system`, `product`, `apps`, `examples`, `showcase`; excludes tests, iframe `guest.*`/`contract.ts`, `tools/` | static AST analysis (`runPatternCorpusCensus`) |
| A-212 | Callbacks and bodies analyzed | 2,114 (1,367 reactive, 677 handlers, 70 pattern bodies) | same | same |
| A-213 | `direct-lowered` | 1,951 (92.29%) | same | same |
| A-214 | `pure-local-loop-ssa` | 74 (3.50%): 56 loops, 12 `let` reassignments, 6 `try..catch` | same | same |
| A-215 | Lowered without legacy node | 2,025 (95.79%); gate ≥ 90% | same | same |
| A-216 | `reactive-write-refactor` | 23 (1.09%): 22 `cell-set-in-reactive`, 1 `cell-push-in-reactive` | same | same |
| A-217 | `legacy-compartment` | 66 (3.12%): 60 `Date.now()`, 6 `Math.random()`, 0 `eval`/`Proxy`/`async`/timers | same | same |
| A-218 | With clock/random lowering | 2,091 / 2,114 (98.91%) | same | same |
| A-219 | False positives removed from reactive-write detection | 37+ | same | PLAN §9 item 1 |

### Core microbenchmarks (VAL §2, lines 58–69)

| Id | What | Value | Dataset | Exercised |
| --- | --- | --- | --- | --- |
| A-220 | `.wasm` artifact size | 129,216 B (126.19 KiB); 4,690 LOC safe Rust | — | build output; budget < 128 KiB |
| A-221 | Cold `.wasm` instantiation | 0.64 ms; 0.06 ms warm module clone | — | `WasmCoreEngine.create()`; compared with 117.6 ms JS compile+eval on `main` ("> 180x") |
| A-222 | Function call across the Wasm ABI | 5.58 µs; Reference Interpreter 2.29 µs | 4-op kernel | `WasmCoreEngine.executeFunction()`; compared with 230–355 µs SES callback on `main` |
| A-223 | LtHash element add | 5.15 µs | 2,048 B accumulator | `WasmLtHashAccumulator.addElement()` |
| A-224 | Slot-offset lookup | 10.7 ns | — | `ProjectionLayoutCache` `FieldUid` lookup |
| A-225 | Wide CFC commit check | 0.198 ms median, 0.133 ms min | 800 reads, 200 writes, 1,000 entities | listed against "<= 0.1-0.3 ms target" and 23.0 ms on `main` ("~116x") |
| A-226 | SQLite store durable commit | 0.424 ms for 1 event; 13.10 ms for a 100-event group burst | — | `SqliteTupleStore`, WAL |
| A-227 | MMR store durable commit | 4.042 ms for 1 event with `F_FULLFSYNC`; 11.01 ms for a 100-event group burst; 0.302 ms for a 50-delta catch-up | — | `MmrSlottedTupleStore` |

### Slice A: LunchPoll (VAL §3, lines 71–101)

Setup: file-backed `SqliteTupleStore`, `enforce-strict` `SplitCfcEngine`, `WasmCoreEngine` verified handlers, 50 ms simulated RTT, 7 interleaved rounds.

| Id | What | N = 100 (median / p95) | N = 10,000 (median / p95) | Exercised / counters |
| --- | --- | --- | --- | --- |
| A-228 | Local feedback to author | 0.033 / 0.184 ms | 0.836 / 2.555 ms | 0 round trips; `clientRoundTripCount = 0` |
| A-229 | Durable confirmation to author | 50.49 / 53.31 ms | 51.02 / 51.77 ms | 1 simulated round trip (50 ms) plus server; `walRecordsPerEvent = 1` |
| A-230 | Shared CRUD, author to second viewer | 50.47 / 50.91 ms | 51.03 / 51.47 ms | 1 simulated round trip; `rowsVisited(10,000) = rowsVisited(100) = 1` |
| A-231 | 3-viewer convergence | 50.44 / 50.74 ms | 50.72 / 51.01 ms | `oracleParityOk = true` |
| A-232 | 10-viewer convergence | 50.44 / 50.62 ms | 51.06 / 51.79 ms | `oracleParityOk = true` |
| A-233 | 100-vote concurrent server burst | 5.62 / 9.23 ms | 7.47 / 9.27 ms | `commitGroup`; no network; stated "> 1,500x faster than 11.6 s on main" |

Four-arm interleaved attribution at N = 10,000, 7 rounds, median / p95 (VAL lines 86–91; EXPL ch. 11 adds the interpretation):

| Id | Arm | Value | Exercised |
| --- | --- | --- | --- |
| A-234 | A: JSON Schema walk + derived tally + VDOM SQLite writes | 4.32 / 5.24 ms | EXPL calls it "a minimal single-table JSON Schema + derived-doc write" and says the "full main wave hits 111–210 ms" |
| A-235 | B: raw single-row SQLite WAL write | 0.095 / 0.128 ms | raw storage floor |
| A-236 | C: unfused `Cold` binary tuple scan + `SplitCfcEngine` | 22.06 / 22.66 ms | linear scan of 10,000 rows |
| A-237 | D: compiled `WasmCoreEngine` + `SplitCfcEngine` + WAL + incremental IVM | 1.01 / 1.08 ms | `rowsVisited = 1`; EXPL: "4.3× faster than minimal Arm A and 21.8× faster than unfused Arm C" |

- **A-238** Timezone rollover: a viewer timezone change (`America/Los_Angeles` → `Asia/Tokyo`) with no commits invalidated the `Parked` frontier with 0 WAL writes and hit again on later pulls. Where: VAL (94–96).
- **A-239** Crash drill: mid-send crash recovery delivered 1 logical message on the idempotent sink (`status: "sent"`, `recordedAtSeq > stagedAtSeq`), fenced the non-idempotent sink (`fenced-ambiguous`, 0 post-fence retries), and converged 3 optimistic client replicas with 0 negative multiplicities. Where: VAL (97–101).

### Slice B: Topics (VAL §4, lines 103–122)

| Id | What | Value (median / p95) | Dataset | Exercised / counters |
| --- | --- | --- | --- | --- |
| A-240 | Topic create + RE2 `@top/n` + CFC + K=50, compute only | 0.046 / 0.131 ms (N=100); 0.076 / 0.123 ms (N=10,000) | N = 100, 10,000 | no durability; `rowsVisited = 50` at both sizes |
| A-241 | Same, durable WAL | 0.543 / 2.244 ms | N = 10,000 | `walRecordsPerEvent = 1` |
| A-242 | 2-hop relational join | 0.560 / 1.616 ms; target shown "<= 0.4-1.0 ms" | 2,000 rows, 2,008 joined rows | compared with 67–107 ms on `main` |
| A-243 | `Maintained` pull | 0.0015 / 0.0089 ms | K = 50 at N = 10,000 | "1.5 us median (viewerCache hit)": a read of a cached per-viewer result; uncached was 0.29 ms (A-011) |
| A-244 | `Maintained` 217-topic CLI summary survey | 0.062 / 0.327 ms; 29,986 B wire | 217 topics | maintained read; compared with 3.5–5.1 s and 24.7 MB on `main` |
| A-245 | `Parked` frontier hit | 0.0006 / 0.015 ms | 10,000 unrelated commits | `rowsVisited = 0` (a comparison of frontier fields) |
| A-246 | `Parked` 50-delta catch-up | 0.808 / 0.995 ms | 50 relevant deltas across 10,000 unrelated commits | `rowsVisited = 50` |
| A-247 | `Cold` one-shot unmaterialized pull | 3.421 / 3.525 ms; target shown "<= 4.0 ms p95" | 1,000 SQLite rows over FFI | 0 WAL writes, 0 retained `mat` state; PLAN target for the same regime is ≤ 1.5 / 4.0 ms |
| A-248 | `COLD` parked-space disk wake + checkpoint + tail replay | 3.121 / 3.638 ms | not stated in the row | 0 open file descriptors while parked; "~7,000x over 22 s on main" |
| A-249 | 200 unique `ConfClassId` spill; 500-edge hub | 0.287 / 0.537 ms; 0.356 / 1.015 ms | 200 classes; 500 edges | `spilledOracleParityOk = true`; 0 idle parked WAL writes |
| A-250 | §8.17 backlink truth table | shared universe: 3 edges for both; union `fail`: 4 for Alice, "refused" for Bob; `cleared`: 3 for Bob plus a `SkipAuditRecord` (`skippedStrataCount = 1`) | 3 shared + 1 private edge | Alice's private backlink on `aliceUserSeq = 1` |

### Slice C: cold open (VAL §5, lines 124–136)

All trials: backing stores in `COLD` zero-FD state, empty client caches, 50 ms simulated RTT, `clientRoundTripCount = 1`. Values are median / p95 with wire bytes.

| Id | Surface | Mode A | Mode B | Mode C | Counters / notes |
| --- | --- | --- | --- | --- | --- |
| A-251 | `Home`, N = 100 | 51.85 / 52.73 ms (4,585 B) | 51.80 / 52.81 ms (8,796 B) | 51.74 / 52.29 ms (9,619 B) | `rowsVisited = 8` |
| A-252 | `Home`, N = 10,000 | 51.66 / 52.19 ms (4,601 B) | 51.66 / 52.03 ms (8,812 B) | 51.62 / 51.76 ms (9,635 B) | `rowsVisited = 8`; "323x vs. 16.7 s main" |
| A-253 | `FabriChatRoom`, N = 100, K = 50 + 5 badges | 52.00 / 53.17 ms (12,017 B) | 52.08 / 52.34 ms (18,848 B) | 52.08 / 52.16 ms (30,435 B) | `rowsVisited = 50`; Mode C `headChunk` at 25 ms, 0 adoption DOM mutations |
| A-254 | `FabriChatRoom`, N = 10,000, K = 50 + 5 badges | 102.13 / 106.97 ms (12,220 B) | 103.70 / 107.29 ms (18,951 B) | 102.62 / 109.07 ms (30,738 B) | `rowsVisited(10k) = rowsVisited(100) = 50`; the time is about 50 ms higher than at N = 100; the row gives no cause |
| A-255 | First-time `Home` creation | 56.63 / 58.28 ms (1,465 B) | — | — | 3 SQLite stores, 1 round trip |
| A-256 | `<TrustedSurface>` cross-space disclosure | 50.22 / 50.67 ms | — | — | 10,000 messages, 1 round trip; server `verifyGestureAtHead()` 29.04 µs median |

### Slice D: multi-space and federation (VAL §6, lines 138–151)

| Id | What | Value (median / p95) | Exercised / counters |
| --- | --- | --- | --- |
| A-257 | Co-hosted 2-space foreign join | 0.059 / 0.075 ms | in one process; 0 JSON serializations, 0 schema walks |
| A-258 | Co-hosted cross-space `Rule` cascade | 0.697 / 0.899 ms | durable SQLite; 2 WAL records; `CrossSpaceReference` redaction |
| A-259 | 100-space root summary + CFC labels, warm | 2.476 / 3.105 ms | "> 1,700x faster than 4.2-6.3 s p50 on main" |
| A-260 | 100-space root summary, 100 `COLD` wakes | 40.17 / 42.43 ms; target ≤ 40 / 100 ms | "Single-process Deno run; multi-core Rust actors divide by core count" |
| A-261 | Federated leased mirror join read | 0.027 / 0.104 ms | local read of a mirror; `interServerRoundTripCount = 0`; pinned `(spaceDid, seq, mmrRoot)` witness |
| A-262 | Federated remote write → local `Rule` commit | 25.71 / 25.99 ms | "25 ms WAN + 0.71 ms compute/WAL": a 25 ms simulated one-way delay plus 0.71 ms |
| A-263 | Federated 20-space / 4-server `SubPlanProjection`, warm | 50.41 / 50.81 ms | one simulated 50 ms round trip; 3-hop remote join; 16 B `FrontierUnchanged` |
| A-264 | Same, `COLD` | 57.47 / 58.08 ms | wakes 20 `COLD` remote SQLite stores |
| A-265 | Federated `VerifyReceiptFresh` fenced commit | 50.24 / 50.33 ms | one simulated 50 ms round trip; mid-lease revocation push verified at 25.05 ms |
| A-266 | `v2 → v3` offline clone migration | 86.96% row reduction; 100% exported entity equivalence | `migrateV2SnapshotOnClone`; drops `computed:` / `[UI]` docs; input size not stated |

### Heap, Wasm memory, and disk (PLAN lines 234–249)

Conditions: Apple M5 Max, Deno 2.9.8 with `--v8-flags=--expose-gc`, double full GC around each phase, K = 50.

| Id | What | Value | Dataset | Exercised |
| --- | --- | --- | --- | --- |
| A-267 | `.wasm` binary and arena | 126.56 KiB (129,597 B) binary; 1,152 KiB (1.125 MiB) arena; 0 B growth across 10,000 handler calls; 10.08 KiB V8 wrapper | — | repeated handler calls |
| A-268 | Client replica heap | 8.35 KiB (N=100) → 5.88 KiB (N=1,000) → 5.89 KiB (N=10,000) | K = 50 confirmed rows + 4 pending intents | `RebaseableOptimisticClient` in Deno |
| A-269 | Server heap after checkpoint wake | 578.3 KiB (N=100) → 475.4 KiB (N=1,000) → 506.5 KiB (N=10,000); 79.5 KiB checkpoint | `max(4K, 256)` capped checkpoint | wake from checkpoint |
| A-270 | Server heap with full unpruned `HOT` `mat` | 440.0 KiB → 1.35 MiB → 13.17 MiB (~1.35 KiB/row) | N = 100, 1,000, 10,000 | all N decoded rows cached in `scan` + `top_k` maps; drops to 10.10 KiB on `parkCold()` |
| A-271 | SQLite disk footprint | 188.0 KiB → 1.02 MiB → 8.98 MiB (~941 B/row) | N = 100, 1,000, 10,000 | `.sqlite` + `-wal`, no `computed:` or `[UI]` docs; compared with 24.7 MB (20,039 docs) for 217 topics on `main` |
| A-272 | 217-topic summary survey wire size | 20.35 KiB wire (151.4 KiB V8 payload); "1,213× smaller wire" than 24.7 MB | 217 topics | — |
| A-273 | `Cold` 1,000-row pull | 0 WAL records, 0 retained `mat` | 1,000 rows | — |
| A-274 | Label engine heap | 308.3 KiB (315,712 B) retained, 31.57 B/row including 80 KB of `Uint32Array` columns | 10,000 labeled rows, 16 CNF classes, 32 integrity chains | `SplitCfcEngine` |
| A-275 | LunchPoll 100-vote recast burst memory | 35.55 MiB before → 48.57 MiB peak → 35.45 MiB after GC; 247.4 MiB process RSS | N = 10,000 votes, 3 active viewers | compared with 2.69 GiB RSS on `main` ("11.1× lower") |
| A-276 | 100 co-hosted spaces | 1,010.0 KiB total `COLD` (10.10 KiB/space, 0 FDs); 5.48 MiB total `WARM` (56.1 KiB/space) | 3,200 summary rows across 100 SQLite spaces | `CoHostedActorPool` |

### Pure-`.tsx` application benchmarks (PLAN lines 251–265; README lines 68–85)

Conditions: Apple M5 Max, 7 warm samples per operation, SQLite WAL on disk, `strictWasmIsolation: true`. No network delay is mentioned for these rows.

| Id | What | Value (median) | Dataset | Exercised |
| --- | --- | --- | --- | --- |
| A-277 | Compile of all 6 modules | 111.9–137.6 ms | 276.1 KB source | ahead-of-time compile |
| A-278 | Verify of all 6 modules | 15.2–18.2 ms | 117 `TypedSsaFunction`s (15 `profile-home`, 23 `topics`, 5 `topic-detail`, 21 `lunch-poll`, 8 `fabrichat-manager`, 45 `fabrichat-room`); 0 legacy nodes | `.wasm` `PlanVerifier` |
| A-279 | `Topics` K = 50 active board open | 0.241 ms at 4,222 topics → 0.156 ms at 5,229; synthetic 0.253 → 0.174 ms | synthetic 250 → 1,257; local board 4,222 → 5,229 (+1,000 archived; 13,161 comments, 3,861 links, 4,529 crossrefs) | warm samples |
| A-280 | `Topics` detail open | 326–333 µs; 132–154 µs cached | `top/45`: 59 comments + 11 links | warm samples; cached variant listed separately |
| A-281 | `Topics` inbound hub backlinks | 39.4–46.2 µs | `top/42` | CFC §8.17: `fail` refuses a non-`team-eng` viewer; `cleared` filters and emits a `SkipAuditRecord` |
| A-282 | `Topics` `submitTopic` | 1.08 ms (250-topic DB); 3.15 ms (4,222-topic, 417 MiB SQLite WAL) | as stated | `.wasm` handler + Thompson NFA mention extraction + WAL + cross-space `WishedProfiles` check |
| A-283 | LunchPoll single `castVote` | 0.431 ms | — | `.wasm` handler |
| A-284 | LunchPoll 10×10 = 100 vote burst | 45.6–59.4 ms (0.436–0.529 ms/vote); "195×–254× faster than 11.6 s on main" | 100 votes | `.wasm` handler per vote |
| A-285 | LunchPoll civil-day rollover | 0.586 ms; 0 WAL writes | 10,000 votes | view re-evaluation at midnight |
| A-286 | FabriChat K = 50 room open | 0.325–0.496 ms at 10,000 messages; 0.455–0.674 ms at 100 messages | N = 100, 10,000 | warm samples |
| A-287 | Cold open, `Home` Mode C / `FabriChatRoom` Mode A | 52.8 ms (9.6 KB) / 115.8 ms (12.2 KB) | N = 10,000 | README only (83); 1 HTTP round trip at 50 ms; `rowsVisited(10,000) === rowsVisited(100)` |
| A-288 | Co-hosted 100-space warm fan-out; 4-server WAN 20-space pull | 2.71 ms; 50.46 ms | 100 spaces; 4 servers | README only (84) |
| A-289 | Leased mirror read; delta push | 0.033 ms; 25.75 ms | — | README only (84) |

### Numbers in the PR description ("Key Measured Results")

Heading: "Apple M5 Max, Enforced CFC, Durable SQLite WAL".

| Id | What | Value | Notes given |
| --- | --- | --- | --- |
| A-290 | Compile + verify, 6 modules | 14.29 ms compile; 682.2 µs verify | 55 `TypedSsaFunction`s, 0 legacy nodes; `.wasm` 126.32 KiB; 1.06 MiB arena, 0 B growth; elsewhere in PRBODY: 133.7 KB `.tsx`, 38 `GraphIr` operators |
| A-291 | `Topics` K = 50 board | 0.206 ms median; 0.318 ms p95 | 4,222 topics, 13,161 comments; ratio 0.963x with +5,000 archived (9,222 topics) |
| A-292 | `Topics` heaviest detail; hub backlinks | 3.25 µs detail; 590 µs backlinks | 513 comments; 37 refs; `fail` 590 µs vs `cleared` 602.8 µs |
| A-293 | LunchPoll 100 `castVote` + WAL | 24.22 ms (242.2 µs/vote) | "479x faster than main (11.6 s)"; `#now/300` rollover at 10k votes: 470.9 µs, 0 WAL writes |
| A-294 | FabriChat K = 50 room open | 0.350 ms median; 0.919 ms p95 | N = 10,000; 10k/100 ratio 0.986x; `sendMessage` 0.488 ms; `reactMessage` 0.483 ms |
| A-295 | Cold open at 50 ms RTT | 51.6 ms `Home`; 102.1 ms `Room` | N = 10k; "1-RTT transitive companion resolution" |
| A-296 | 100-space fan-out; 4-server WAN pull | 2.48 ms warm; 9.66 KiB/space `COLD`; 50.41 ms WAN | leased mirror read 27 µs; `<TrustedSurface>` head verify 8.42–29.0 µs |
| A-297 | Tests | 31/31 Deno test suites (294 steps); 12/12 Rust unit tests | PRBODY "Verification". EXPL "Phase 0 Gate" says 33 suites / 310 steps |

### Other prototype numbers in PLAN prose

- **A-298** Cold open under the hybrid default: "~51.6–102.6 ms". Where: PLAN §5.1 (989–990).
- **A-299** Mode A wire payload 4.6–12.2 KB, "2.1×–2.5× smaller wire payload than HTML+DSD". Where: PLAN §5.1 (992–993).
- **A-300** `Maintained` K = 50 read without the viewer cache: 0.29 ms. Where: PLAN §9 item 6 (1455).
- **A-301** Cold-wake deserialization before the checkpoint cap: ~77 ms at N = 10,000. Where: PLAN §9 item 5 (1441–1443).
- **A-302** `.wasm` size without the size discipline: past 190 KiB. Where: PLAN §9 item 2 (1418).

### Baseline numbers for `main` quoted in PLAN

Conditions (PLAN 215–219): commit `06aae87ec3`, idle 18-core Apple M5 Max, Deno 2.9.8, "alongside production and integration profiles". Several rows cite older history records.

| Id | What | Value | Exercised |
| --- | --- | --- | --- |
| A-303 | Share of CPU in pattern logic | 0.07%–2.8% | "across end-to-end profiles" (12–13) |
| A-304 | Raw `memory/v2` read of 256 docs; 100 raw writes + commit | 1.3 ms (~5 µs/doc); 10.5 ms | in-process benchmark (223) |
| A-305 | 100 `Cell.set()` transactions; 100 cell sink deliveries with schema | 113.7 ms; 224.5 ms | in-process benchmark (224) |
| A-306 | Handler walking 74 / 296 / 1,184 rows | 15.0 / 40.7 / 111.2 ms; 294 ms full dispatch; user JS 0.21 ms | `plainWalk` (225) |
| A-307 | Note create + remove at 0 / 32 / 128 listed notes | 14.2 / 27.7 / 66.9 ms | (226) |
| A-308 | CFC `prepare`, P = 8 → 200 written paths, R = 800 reads | 3.5 → 23.0 ms | (227) |
| A-309 | Pattern module compile + eval; ESM verify of 450 KB; SES callback | 117.6 ms; 71–84 ms; 230–355 µs | (228) |
| A-310 | FabriChat setup: home cold / home warm / room / reopen | 16.7 s / 5.7 s / 4.3 s / 2.1 s | "served in-process, 0 ms RTT"; 5,504 VDOM sinks and 190 commits on a 30-message load (229) |
| A-311 | LunchPoll burst 10×10 votes | 11.6 s, 1,608 rejected commits | "server-exec off; crashes on" (230) |
| A-312 | LunchPoll 3 voters × 12 recasts served | 979 ms; 2.69 GiB RSS; 111 ms per serving cycle | served (230) |
| A-313 | Topics 217-topic CLI survey | 3.5–5.1 s; 24.7 MB; 20,039 docs; 57 KB/topic | (231) |
| A-314 | Topics list board, 100 seeded items | 274 s and 2.6 GB | labeled "historical" (231) |
| A-315 | Topics cold park wake | 21.9–22.8 s | (231) |
| A-316 | Weaver 93-space family root, `cell:get` / `cell:getCfcLabel` | 4.2–6.3 s p50; 22.8–36.5 s p90; 301 s max | handler 3–8 ms behind 5–76 s stalls (232) |
| A-317 | Server target tables, "Measured on main" column | 14–67 ms (Note 0→128); 111–210 ms/wave; 284–891 ms (Topics); 11.6–28.7 s burst "or serving-loop starvation timeout"; 67–107 ms (`eager-link-read`); 16–23 ms (`cfc-prepare-ladder`); 1,079 ms (Loom); 8–31 ms single `cell:get`; 5.0 s (30-topic pre-sync); 300 ms–5.0 s cold pull; 30–150+ ms 2-space join; 300 ms–2.0+ s rule cascade | (178–202); two cells give only "Tens to hundreds of ms" and "Hundreds of ms to seconds" |
| A-318 | Federated table baseline column | 150 ms–3+ s; 2–15+ s; 5–30+ s; "Unbounded / multi-second serial handshakes" | column is headed "Naive / current chatty multi-RTT cost", not "Measured on main" (206–211) |
| A-319 | Gap to budget | "misses these budgets by 20×–1,000×" | (219) |

### Explainer-only measurement notes (EXPL only)

- **A-320** The interactive simulator's values for `main` and for four alternatives (`p1`–`p4`) are computed by formulas in the page script, for example `main = 4300 + 4.5 * rtt + (N / 100 - 1) * 950` for the room cold open and `main = rtt + 45 + N * 0.42` for shared CRUD; the block is headed "Calibrated to Apple M5 Max Measurements". Where: EXPL simulator script, `WORKLOADS`.
- **A-321** Explainer lesson 13 gives 9.66 KiB/space `COLD`, 533.8 KiB woken heap, and 13.19 MiB unpruned, where PLAN gives 10.10 KiB, 506.5 KiB, and 13.17 MiB. Where: EXPL ch. 11 lesson 13; PLAN (243–244, 249).
- **A-322** "OCC conflict storms (1,608 → 0)" and "allocateSeq <50 ns". Where: EXPL ch. 10, tradeoff 3.

---

## Stated open problems and deferred work

### Deferred to later phases (PLAN §8.3, lines 1355–1379)

- **A-323** Phase 1: land the §8.1 `commonfabric/specs` updates.
- **A-324** Phase 1: the `oxc` + `tsgo` compiler frontend, compiling existing `patterns/` TSX plus `Relation`/`Statement`/`Rule` imports into bundles.
- **A-325** Phase 1: the `LegacyCompartmentNode` bridge.
- **A-326** Phase 1: "validate with blinded agent authoring tasks and pass pattern test suites."
- **A-327** Phase 2: production `Statement` universes, `notice`s, durable `Rule`s.
- **A-328** Phase 2: the winning server cold-load pipeline, with the 250 / 500 ms cold open and 500 ms / 1 s first-time `Home` creation gates in CI under 50 ms RTT.
- **A-329** Phase 2: `SlotBindingHandle<T>` across `@commonfabric/ui`, zero-commit LLM streaming, `<TrustedSurface>` top-layer dialog verification, sealed `<cf-iframe>`.
- **A-330** Phase 2: rewrite the reactive-writer system patterns (`backlinks-index`, `fabrichat/manager`, `topics` migrating lift). The census counts 23 reactive-write sites in total (A-216).
- **A-331** Phase 3: `BridgeMembrane`, `SqliteDb` atomic-group cutover, delta-overlay rehearsal branches, `fieldUid` migrations and verb variance gates, offline clone-verified `cf space migrate`.
- **A-332** Phase 4: swap `TupleStore` from SQLite to the Single-WAL MMR + LtHash + 4-tier slotted engine with AEAD pages, `2f+1` witness quorum countersigning, and attested enclave key handoff, "held bit-exact against the Reference Interpreter."

### Specification work not yet done (PLAN §8.1 table, lines 1258–1266)

- **A-333** Split `ConfClassId` + `IntegRecord` + `TrustGate` + `ExpiryTimerWheel`: classified "Conforming implementation"; action is a memoizing adapter over the `spec-snapshot.json` critical functions.
- **A-334** Plan Verifier as §8.9.1 flow-precision authority, and row/column headers for §4.6.4 envelopes: "Spec extension + proof". Formalize `PlanBundle` flow derivations and prove a bijection between headers and schema-valid path envelopes.
- **A-335** Multi-issuer statements in named universes, notices, and per-user partition union under audited skip: "Spec extension + proof". Extend §8.5 / §8.17.
- **A-336** Plan-bound `<TrustedSurface>` verification at head: "Spec update + proof". Update §6.3 and §18.4.
- **A-337** Server-side authenticated DSD / bound-slot first-screen rendering: "Host arrangement / §18.4 profile". Document server execution of `CfcTrustedRenderProfile`.
- **A-338** Federated projection leases and sub-plan shipping: "Conforming implementation / host arrangement".
- **A-339** Per-branch `DeclaredPolicyRatchet` merge and §8.12.10 recovery floor clamping: "Spec ruling + proof".

### Trade-offs and residual risks

- **A-340** Mode C "Requires strict server/client DSD template parity across cf-* Lit components." Listed under "Trade-off to measure in Phase 0 / Phase 2". Where: PLAN §5.1 table (983); EXPL ch. 10 tradeoff 1 (~120 components; Mode B as the alternative without that burden).
- **A-341** Mode A "Waits on client .wasm + Lit custom-element boot"; "sensitive to cold JS/WASM parse time." Where: PLAN §5.1 table (981).
- **A-342** Mode B "Avoids server Lit DSD maintenance while decoupling first screen from .wasm boot." Where: PLAN §5.1 table (982).
- **A-343** Two engines during coexistence (EXPL only). Quote: "Avoiding a flag day means running v2 and compiled spaces side-by-side during migration." Stated mitigation: the census bounds legacy nodes (< 10%) and rewriting "the ~5 reactive-writer system patterns". Where: EXPL ch. 10 tradeoff 2.
- **A-344** Single sequencer forbids long handler loops (EXPL only). Quote: "One sequencer per space eliminates OCC conflict storms ... but forbids long handler loops." Stated mitigation: heavy work moves to incremental views and outboxes; "static write sets allow future intra-space sharding." Where: EXPL ch. 10 tradeoff 3.
- **A-345** Row-unique labels and WAN partitions (EXPL only). Quote: "If every row has a unique personal label, audited skip aggregates spill to O(connected viewers); during WAN partitions past validUntilSec, federated leases fail closed." Where: EXPL ch. 10 tradeoff 4.
- **A-346** Trusted display does not cover a compromised OS. Where: PLAN §5.4 (1080–1083). See A-051.

### Targets the validation record shows as not met, or met only on one statistic

- **A-347** `Cold` one-shot 1,000-row pull: measured 3.421 / 3.525 ms against a PLAN target of ≤ 1.5 / 4.0 ms. PLAN §9 item 6 says < 0.5–1.0 ms median "requires" predicate evaluation in Rust over lazy slot slices, which is not described as built. Where: VAL §4 (114); PLAN (193, 1456–1461).
- **A-348** 2-hop join over 2,000 rows: measured 0.560 / 1.616 ms against a PLAN target of ≤ 0.4 / 1.0 ms. Where: VAL §4 (109); PLAN (183).
- **A-349** 100 `COLD` wakes: measured 40.17 / 42.43 ms against ≤ 40 / 100 ms; the row's note is that it was a single-process Deno run. Where: VAL §6 (145).
- **A-350** Wide CFC commit check: measured 0.198 ms median against a PLAN target of ≤ 0.1 ms median / 0.3 ms p95. Where: VAL §2 (67); PLAN (184).
- **A-351** MMR store single-event durable commit: 4.042 ms against a ≤ 1.5 ms target, attributed to `F_FULLFSYNC`. Where: VAL §2 (69); PLAN §9 item 7.
- **A-352** Compile time for the six modules: 111.9–137.6 ms and verify 15.2–18.2 ms (PLAN, README), against stated targets of < 15 ms incremental compile and < 1 ms verify. PRBODY gives 14.29 ms and 682.2 µs for 55 functions. No document states which of the two is the incremental figure. Where: PLAN (260, 34–35, 42); PRBODY.

### Items planned for Phase 0 where the validation record reports something different or says nothing

- **A-353** Plan: Phase 0 drives "real browser views over a 50 ms RTT link" and measures "3- and 10-viewer DOM convergence". VAL names Deno as the runtime and `SimulatedRttTransport` as the link and does not mention a browser. The cold-open target requires a "client paint-to-interactive path" budget of ≤ 60 / 150 ms; VAL reports no paint time. Where: PLAN §8.2 (1270–1274, 1284–1285), (162–163); VAL (18–34).
- **A-354** Plan Run 2 arm (a) is "current main (including main's indexed Topics board as live control)", with process-tree RSS recorded. VAL Arm A is "JSON Schema walk + derived tally + VDOM SQLite writes" at 4.32 ms, which EXPL describes as minimal. Where: PLAN §8.2 (1315–1320); VAL (86–91).
- **A-355** Plan Run 1 lists the oracle's coverage (inserts, retractions, relabels, mid-review revocations, midnight rollovers, cache evictions, out-of-order dependent speculative intents). VAL reports `oracleParityOk = true` on convergence rows and `spilledOracleParityOk = true` on the spill row, with no per-category results. EXPL states "Phase 0 Gate — PASSED" with "100% differential oracle agreement against main ... and an independent full-recomputation evaluator". Where: PLAN §8.2 (1310–1314); VAL (82–83, 116); EXPL ch. 10.
- **A-356** Plan Run 3 asks for "1 unique label per row". VAL reports 200 unique `ConfClassId`s. Where: PLAN (1321–1324); VAL (116).
- **A-357** Plan Slice D specifies a "2-server" federated harness; VAL reports a 4-server pull. Federation transport is specified as persistent mTLS/QUIC; VAL's link is `SimulatedRttTransport`. Where: PLAN (1298–1304, 891–892); VAL (28–30, 148).
- **A-358** PLAN §7 states CI enforcement (round-trip counters, byte ceilings, work counters). PRBODY "Verification" lists the package's own tests and the repository gates that passed; it lists no new CI gate for those rules. Where: PLAN §7; PRBODY.
- **A-359** PRBODY says PLAN contains a "four-way proposal comparison" of the four source proposals. PLAN at this commit has no such section. Where: PRBODY "Architecture Plan & Explainer"; PLAN headings.

---

## Targets and budgets

### Client journeys at 50 ms RTT (PLAN lines 114–141), median / p95

| Id | Journey | Target | Completeness condition |
| --- | --- | --- | --- |
| A-360 | Cold open of an existing `Home` or chat room | 250 ms / 500 ms | from navigation to interactive first screen; parked space; no cached client data |
| A-361 | First-time `Home` creation | 500 ms / 1.0 s | through durable multi-space creation and a usable onboarding action |
| A-362 | Shared CRUD, author to second viewer | 100 ms / 250 ms | second viewer sees the committed result, including tally, ordering, page-boundary changes |
| A-363 | Local feedback to author | 1 frame (~16.7 ms) / 50 ms | optimistic, no network round trip |
| A-364 | Durable confirmation to author | 100 ms / 200 ms | `fdatasync` completed, pending intent settled |
| A-365 | Three-viewer convergence | 150 ms / 300 ms | all three render the same committed state |

- **A-366** Overall aim: "roughly a 100× improvement on workloads dominated by runtime overhead". Where: PLAN (116–117).
- **A-367** Mandatory conditions: `enforce-strict` CFC; file-backed WAL with `fdatasync`; 50 ms client-to-server RTT (25 ms each way); cold loads from a parked space and a fresh browser context; CRUD runs with views open; targets flat as unrelated history and off-window rows grow from 100 to 10,000+ with K = 50. Where: PLAN (129–141).

### Sub-budgets (PLAN lines 143–163)

- **A-368** Server critical path for shared CRUD (decode, CFC, handler, one WAL sync, delta propagation, socket write): ≤ 15 ms median / ≤ 50 ms p95.
- **A-369** Durable confirmation: same ≤ 15 ms median server commit budget.
- **A-370** Cold open: ≤ 1 application round trip after connection.
- **A-371** Cold open: server parked-wake plus first-screen assembly ≤ 40 ms median / ≤ 120 ms p95.
- **A-372** Cold open: client paint-to-interactive ≤ 60 ms median / ≤ 150 ms p95.

### Server-only targets (PLAN lines 165–211), median / p95

Common conditions: `enforce-strict` CFC, real WAL sync on committing paths, invariance from 100 to 10,000+ rows, each ≥ 100× over `main`.

| Id | Operation | Target |
| --- | --- | --- |
| A-373 | Single-event handler + CFC + IVM wave, compute only | ≤ 0.2 ms / 0.8 ms |
| A-374 | Same with durable WAL commit (one sync; `wal_records_per_event == 1`) | ≤ 1.5 ms / 4.0 ms |
| A-375 | 100-event concurrent server burst, durable | ≤ 25 ms / 60 ms (≤ 0.25 ms/event) |
| A-376 | 2,000-row 2-hop join / 1,184-row handler walk, unmaterialized | ≤ 0.4 ms / 1.0 ms |
| A-377 | Wide CFC commit verification (800 reads, 200 writes, 1,000 entities) | ≤ 0.1 ms / 0.3 ms |
| A-378 | `Maintained` pull, K = 50 | ≤ 0.1 / 0.4 ms |
| A-379 | `Maintained` 217-row board summary survey | ≤ 1.5 / 4.0 ms; ~40 KB |
| A-380 | `Parked` pull, frontier hit (0 relevant deltas in 10,000 commits) | ≤ 0.02 ms / 0.1 ms |
| A-381 | `Parked` pull, 50 relevant deltas in 10,000 commits | ≤ 1.0 ms / 3.0 ms |
| A-382 | `Cold` one-shot pull over 1,000 warm rows | ≤ 1.5 ms / 4.0 ms; 0 WAL writes; 0 retained heap |
| A-383 | `COLD` parked-space disk wake | ≤ 15 ms / 40 ms; 0 JS module evaluation |
| A-384 | Co-hosted 2-space join or statement + notice dereference, warm | ≤ 0.3 ms / 1.0 ms |
| A-385 | Co-hosted cross-space `Rule` cascade, durable | ≤ 3.0 ms / 8.0 ms (≤ 0.5 ms compute only); 2 WAL syncs |
| A-386 | 100-space co-hosted fan-out pull | ≤ 5 ms / 15 ms warm; ≤ 40 ms / 100 ms with 100 `COLD` spaces on SSD |
| A-387 | Federated `Maintained` join read within lease | ≤ 0.5 ms / 1.5 ms; 0 WAN round trips |
| A-388 | Remote write → local `Maintained` view or `Rule` durable commit | ≤ 30 ms / 65 ms; 0.5 WAN round trip plus ≤ 5 ms compute/WAL |
| A-389 | One-shot `Cold` or `Parked` pull across 1..20 spaces on K remote servers | ≤ 55 ms / 90 ms warm remote; ≤ 70 ms / 130 ms `COLD` remote; 1.0 parallel WAN round trip |
| A-390 | Federated `VerifyReceiptFresh` / two-authority fenced commit | ≤ 55 ms / 100 ms; 1.0 parallel WAN round trip |

### Round-trip ceilings (PLAN §7 item 2, lines 1175–1190)

- **A-391** Client cold open: ≤ 1 application round trip after connection, or 1 streaming HTTP navigation in Mode C.
- **A-392** First-time `Home` creation: 1 pipelined server-orchestrated round trip.
- **A-393** Local feedback: 0 round trips. Two-viewer CRUD: 0.5 + 0.5 = 1.
- **A-394** Federated: 0 WAN round trips for leased mirror reads; 0.5 for remote write → local push; ≤ 1 parallel for sub-plan pulls and commit fences.

### Work-counter invariants

- **A-395** `rows_visited(10,000) == rows_visited(100)` for bounded CRUD and windowed cold opens; `index_seeks` may grow at most logarithmically. Where: PLAN §7 item 3 (1191–1200).
- **A-396** `wal_records_per_event == 1`; no `mat`, session, or diagnostic writes on the commit path. Where: PLAN §7 item 4 (1201–1207); §8.2 gate (1332).
- **A-397** `Cold` pull: 0 WAL writes, 0 retained heap. Parked views: zero work per write. Where: PLAN (193, 844).
- **A-398** Viewport size held at K = 50. Where: PLAN (138–141).

### Compiler, verifier, VM, and binary budgets

- **A-399** Incremental compile < 15 ms. Where: PLAN (34–35, 323).
- **A-400** Plan verification < 1 ms. Where: PLAN (42, 341–342).
- **A-401** Plan Verifier ~2k LOC safe Rust. Where: PLAN (42, 341).
- **A-402** VM ~3k LOC (short version); ~3k–4.5k LOC (§1.2). Where: PLAN (42–43, 347).
- **A-403** Plan load ~100 ns. Where: PLAN (347, mermaid 272).
- **A-404** Shared browser `.wasm` < 128 KiB uncompressed; ~0.64 ms cold instantiation. Where: PLAN (361–362, 241).
- **A-405** `PlanBundle` bytecode blobs 2–15 KB. Where: PLAN (362).
- **A-406** `fabric-stdlib.d.ts` < 1,500 lines. Where: PLAN (325).
- **A-407** Handler execution against live state < 50 µs. Where: PLAN §3.3 (777).
- **A-408** Handler turn fuel cap ≤ 1–2 ms. Where: PLAN §7 item 6 (1218, 1223).
- **A-409** Cost classes for new checks: verify time (0 ns), per-`ConfClassId` memo (< 50 ns), or per touched delta row. Where: PLAN §7 item 5 (1213–1216).
- **A-410** Legacy fallback: ≥ 90% of existing callbacks and handlers must lower without a `LegacyCompartmentNode`. Where: PLAN §8.2 (1352–1353).

### Storage budgets

- **A-411** Inline tuple values ≤ 128 B; slotted arena pages 16 KB; CAS above 16 KB. Where: PLAN §3.1 (696–702).
- **A-412** WAL segment headers 128 B; slot directory 16 B per slot. Where: PLAN §3.1 (685, 694).
- **A-413** Materialized store flush every 50–100 ms; crash replay < 20 ms. Where: PLAN §3.1 (692–693).
- **A-414** LtHash accumulator ~2 KB, ~1 µs per commit. Where: PLAN §3.1 (712–714).
- **A-415** `mat` criterion: collections ≥ 256 rows or ≥ 1 ms rebuild fuel. Where: PLAN §4.1 (810).
- **A-416** `mat` checkpoint cap `max(4 * K, 256)` tuples. Where: PLAN §9 item 5.
- **A-417** Parked space: 0 idle RAM, 0 file descriptors. Where: PLAN §4.1 (812), §3.1 (709).
- **A-418** Migration micro-batches ≤ 1 ms each for tables over 4,096 rows; background work in ≤ 1 ms yielded slices. Where: PLAN §6.2 (1135–1136), §7 item 6 (1225).
- **A-419** `fieldUid` offset table lookup ~2 ns. Where: PLAN §6.2 (1122–1123).
- **A-420** Space migration row reduction > 80%. Where: PLAN §6.2 (1152); VAL (151).

### Demand, rules, and federation limits

- **A-421** Promote a parameterized view to Tier-1 maintenance when `|activeKeys| > 0.2 × |Table|`. Where: PLAN §4.3 (843).
- **A-422** Aggregate class spill threshold: more than 64 classes. Where: PLAN §4.2 (826).
- **A-423** Rule hop circuit breaker `maxHops = 8`. Where: PLAN §4.3 (859–860).
- **A-424** Co-hosted cross-space hop < 50 µs. Where: PLAN §4.4 (877).
- **A-425** `FrontierUnchanged` reply < 100 B. Where: PLAN §4.4 (913).
- **A-426** Federated mirror read ≤ 0.5 ms with 0 WAN round trips while the lease is valid. Where: PLAN §4.4 (895–896).

### Timing-channel parameters

- **A-427** `event.timeSec` on a 1 s grid; `#now/N` ticks ≥ 1 s; expiry retractions on ≥ 1 s ticks. Where: PLAN §2.2 (468–470), §3.2 (733).
- **A-428** Ingress shaping ~1 Hz sustained with a bounded queue of 256. Where: PLAN §2.2 item 3 (473–475).
- **A-429** Outbox timing leakage bounded to `log2(1 + W/t)` bits; 0 bits under fixed-delay release. Where: PLAN §2.2 item 4 (479–483).
- **A-430** `cf-iframe` guest → pattern events shaped at ~1 Hz. Where: PLAN §5.2 (1025).

### Cold-load and UI budgets

- **A-431** Parked space wake on first request "< 15–30 ms". Where: PLAN §5.1 (942–943).
- **A-432** Mode B inline bootstrap < 15 KB. Where: PLAN §5.1 (956).
- **A-433** Mode C head flush at t ≈ 25 ms; inline event capture shim < 5 KB; 0 second fetch, 0 re-render flash. Where: PLAN §5.1 (963, 973–976).
- **A-434** First-screen compressed wire payload ≤ 64 KB for `Home` or a 50-message room; CI byte ceilings on bootstrap HTML/CSS/JS and `.wasm`. Where: PLAN §7 item 7 (1232–1235).
- **A-435** `@virtualFor`: ~30–50 mounted DOM rows at 10,000 topics. Where: PLAN §5.2 (1007–1008).
- **A-436** Token streaming at 60 fps with zero commits. Where: PLAN (94, 405–406).

### Trusted-surface parameters

- **A-437** Gesture verification at head < 50 µs. Where: PLAN (99, §5.4 heading 1046, 1064).
- **A-438** `commitTimeSec - gestureTimeSec <= 5` for short intents. Where: PLAN §5.4 (1068).
- **A-439** Inline action button dwell ≥ 300 ms after paint. Where: PLAN §5.4 (1063).
- **A-440** Undo ring 15 min, used only for non-disclosed reachability guards. Where: PLAN §5.4 (1072–1073).

### Process and gate parameters

- **A-441** ≥ 5 interleaved A/B pairs on matched fixtures for a performance change. Where: PLAN §7 item 8 (1239–1240); §8.2 (1315).
- **A-442** Phase 0 duration 2–3 weeks. Where: PLAN §8.2 heading (1268).
- **A-443** Phase 0 gate: 100% oracle equivalence on outputs, CFC verdicts, labels, and privacy traces. Where: PLAN §8.2 (1330–1331).
- **A-444** Phase 0 gate numeric list (repeats A-360 to A-390 for the measured subset): single-event compute ≤ 0.2 / 0.8 ms; durable ≤ 1.5 / 4.0 ms; 100-event burst ≤ 25 / 60 ms; frontier hit ≤ 0.02 / 0.1 ms; 50-delta catch-up ≤ 1.0 / 3.0 ms; `Cold` 1,000-row pull ≤ 1.5 / 4.0 ms; `COLD` wake ≤ 15 / 40 ms; 100-space fan-out ≤ 5 / 15 ms warm; leased mirror read ≤ 0.5 / 1.5 ms; remote write → local commit ≤ 30 / 65 ms; sub-plan pull ≤ 55 / 90 ms warm and ≤ 70 / 130 ms cold with `interServerRoundTripCount <= 1`; local echo ≤ 1 frame / 50 ms; durable confirmation ≤ 100 / 200 ms; shared CRUD ≤ 100 / 250 ms; three-viewer convergence ≤ 150 / 300 ms; cold open ≤ 250 / 500 ms. Where: PLAN §8.2 item 3 (1329–1353).
- **A-445** Cold scan stretch figure: "< 0.5–1.0 ms median on 1,000-row Cold scans". Where: PLAN §9 item 6 (1458).

---

## Cross-document inconsistencies (added section)

The four documents report different values for the same quantity. Listed without resolution.

- **A-446** Number of lessons: "nine" in PLAN line 1388 with 11 listed; 14 in PRBODY and the EXPL table of contents; 16 in the EXPL chapter heading and list; 12 in an EXPL HTML comment.
- **A-447** Census size: "Automated 221-Pattern Lowering Census" over "every deno task cfcheck pattern" in PLAN §8.2 (1305–1308) and EXPL ch. 10; 289 files in VAL §1, PLAN §1.1, and PRBODY.
- **A-448** `.wasm` size: 129,216 B / 126.19 KiB (VAL §2); 126.2 KiB (PLAN §9); 129,597 B / 126.56 KiB (PLAN heap table, README, EXPL lesson 5); 126.32 KiB (PRBODY).
- **A-449** Verified function count and source size: 117 functions from 276.1 KB (PLAN, README); 55 functions and 38 `GraphIr` operators from 133.7 KB (PRBODY).
- **A-450** Compile / verify time: 111.9–137.6 ms / 15.2–18.2 ms (PLAN, README); 14.29 ms / 682.2 µs (PRBODY).
- **A-451** LunchPoll 100-vote burst: 5.62–7.47 ms median via `commitGroup` (VAL Slice A, "> 1,500x"); 13.10 ms `SqliteTupleStore` group burst (VAL §2); 45.6–59.4 ms (PLAN pure-`.tsx`, README, "195×–254×"); 24.22 ms (PRBODY, "479x").
- **A-452** Topics detail and backlinks: 326–333 µs detail for `top/45` and 39.4–46.2 µs backlinks for `top/42` (PLAN, README); 3.25 µs "heaviest detail (513 comments)" and 590 µs backlinks for 37 refs (PRBODY).
- **A-453** Topics K = 50 board: 0.241 → 0.156 ms across 4,222 → 5,229 topics (PLAN, README); 0.206 ms median at 4,222 topics with a +5,000 archived comparison (PRBODY).
- **A-454** FabriChat room open at 10,000 messages: 0.325–0.496 ms (PLAN, README); 0.350 ms median / 0.919 ms p95 (PRBODY).
- **A-455** Cold open at N = 10,000: `Home` 51.62 ms and Room 102.13–103.70 ms (VAL); 51.6 / 102.1 ms (PRBODY); 52.8 / 115.8 ms (README).
- **A-456** 100-space warm fan-out: 2.476 ms (VAL); 2.48 ms (PRBODY); 2.71 ms (README).
- **A-457** Leased mirror read: 0.027 ms (VAL, PRBODY); 0.033 ms (README). Delta push: 25.71 ms (VAL); 25.75 ms (README). WAN pull: 50.41 ms (VAL, PRBODY); 50.46 ms (README).
- **A-458** `<TrustedSurface>` head verification: 29.04 µs median (VAL); 8.42–29.0 µs (PRBODY).
- **A-459** 217-topic survey wire size: 29,986 B (VAL §4); 20.35 KiB (PLAN heap table).
- **A-460** `COLD` retention per space: 10.10 KiB (PLAN); 9.66 KiB (PRBODY, EXPL). Woken heap at N = 10,000: 506.5 KiB (PLAN, README); 533.8 KiB (EXPL).
- **A-461** Test counts: 31 suites / 294 steps (PRBODY); 33 suites / 310 steps (EXPL).
- **A-462** Phase 0 status: PLAN §8.2 describes Phase 0 as a 2–3 week experiment with go/no-go gates and §8.3 as "gated on Phase 0"; EXPL states "Phase 0 Gate — PASSED".
- **A-463** VM size: ~3k LOC (PLAN short version), ~3k–4.5k LOC (PLAN §1.2); VAL gives 4,690 LOC of safe Rust for the whole `.wasm` artifact (verifier, VM, codec, regex, LtHash together).
