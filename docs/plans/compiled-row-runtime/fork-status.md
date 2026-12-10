# Execution status on the implementation fork

The owner asked the fork to continue implementation across milestone boundaries
with outside decisions recorded. A runnable slice in this table does not close
the milestone's acceptance gate. The
[proposal's checklist](README.md#milestones) retains those gates.

| Milestone | Running or verified on the fork | Outstanding work |
| --- | --- | --- |
| M0 | Rust native/Wasm builds, workload controls, local runtime and hardware probes | Complete comparable floors and control records. Reference machine, stable media and signed-off Wasm budget need outside evidence. |
| Language | Workload census, authoring types, search references and checked-in operation vectors | Complete the four source rewrites and parity map, semantics for unsupported constructs and author trials. |
| M1 | Verified fixture IR, scalar function verifier and interpreter, native and Wasm evaluator, versioned identity mint and 517 executable operation vectors | Portable function IR, SSA verifier, full operations, kernel correspondence and resource bounds. |
| M2 | SQLite batched sequencer, scoped retries, durable ingress reservations, writer lock, previous row values and crash tests | Schema-driven indexes, chunked memory image, label dictionary, bounded WAL, parking, full recovery matrix and physical I/O counters. |
| M3 | Join, vote, recast and remove, three independent rendered voters, predictions, authoritative SSE updates, restart | General CFC decisions and paired-world observability, replay under proofs, full workload behavior and target figures. |
| M4 | Shared read for immutable public snapshots, per-viewer own marks, scoped subscriptions, indexed top-50 Topics board validated at three sizes | Restricted windows and search, demand graph, parked views, independent recomputation across label changes, history-size checks. |
| M5 | Personal room creation and navigation in Home, message/reply and actor-scoped rows | General ownership and collection occurrences, composition, lifecycle, multi-member behavior and parity. |
| M6 | Multiple logical workload partitions in one host | Directory, independent files and workers, typed cross-space binding, rule delivery, fairness, Gate A matched comparison. |
| M7 | Cargo compiles the authored FabriChat module and embeds its verified plan. Its digest equals the earlier deployed plan. Two authored fixtures have native, Wasm and plain-JS comparisons. | Language-wide lowering, source-generated plans for the four complete workloads, field locks, diagnostics and verifier coverage. |
| M8 | All four workloads use the keyed template renderer and run in Chromium. Lunch predicts locally in a Wasm worker. The server sends scoped snapshots and changes. | Complete template language, offline and stale event handling, host and worker protocol and local-state tests. |
| M9 | Workload fixtures require no external sinks. | Durable outbox, sink policy, reservation, connector delivery, streaming, dialogs, agent tools and embedding effects. |
| M10 | Loopback HTTP on one host | Independently authenticated peers, socket delay harness, pushdown, mirror leases and fences. Mirror policy needs a ruling. |
| M11 | SQLite store upgrades preserve legacy sessions, receipts, room links and plan digests. | General plan and field upgrades, branches, undo, authorized carry through verbs, tool adapters, owner carry/rewrite list and original-test parity. |
| M12 | Fixture host online backup and stopped-host restore with generation and ingress journal checks | Real-space copies, comparison under each viewer, production backup and monitoring, owner switch decision, then retirement and archiving. |

Production carry selection, acceptance of the comparison, switching the team's
deployment and deleting the replaced packages require the owner. The four named
workloads guide local implementation while those decisions remain open.
