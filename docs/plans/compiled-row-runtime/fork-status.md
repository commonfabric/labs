# Execution status on the implementation fork

The owner asked the fork to continue implementation across milestone boundaries
with outside decisions recorded. A runnable slice in this table does not close
the milestone's acceptance gate. The
[proposal's checklist](README.md#milestones) retains those gates.

| Milestone | Running or verified on the fork | Outstanding work |
| --- | --- | --- |
| M0 | Rust native/Wasm builds, workload controls, local runtime and hardware probes | Complete comparable floors and control records. Reference machine, stable media and signed-off Wasm budget need outside evidence. |
| Language | Workload census, authoring types, search references and checked-in operation vectors | Complete original-test parity and remove the remaining prototype operations, semantics for unsupported constructs and author trials. |
| M1 | Verified fixture IR, scalar and structured function verifiers and interpreters, native and Wasm evaluator, versioned identity mint and 517 executable operation vectors | Portable function IR, SSA verifier, full operations, kernel correspondence and resource bounds. |
| M2 | SQLite batched sequencer, scoped retries, durable ingress reservations, writer lock, previous row values and crash tests | Schema-driven indexes, chunked memory image, complete label integration, bounded WAL, full recovery matrix and physical I/O counters. |
| M3 | Join, vote, recast and remove, three independent rendered voters, predictions, authoritative SSE updates, restart | General CFC decisions and paired-world observability, replay under proofs, full workload behavior and target figures. |
| M4 | Shared read for immutable public snapshots, per-viewer own marks, scoped subscriptions, indexed top-50 Topics board validated at three sizes | Class-qualified Topics FTS5 is executable. Remaining work includes restricted maintained windows, demand graph, parked views, independent recomputation across label changes, history-size checks. |
| M5 | Personal room creation, replies, indexed append and read, per-user and per-occurrence ownership, grouped-read tests | General ownership and collection occurrences, composition, lifecycle, multi-member behavior and parity. |
| M6 | 100 independent database files, idle park/wake, four shared commit workers, typed public cross-space projection and current source grants | Cross-space rule delivery, protected references, full fairness targets, Gate A matched comparison. |
| M7 | Cargo compiles all four authored workload modules. Their plan digests match the deployed versions. Each has native, Wasm and plain-JS comparisons. The compiler emits stable field locks. An operator can install a fifth separately compiled source in a running space. | Language-wide lowering, field locks, diagnostics and verifier coverage. |
| M8 | All four workloads use the keyed template renderer and render an authoritative first API response. A fifth independently installed pattern uses a generic descriptor-driven form in Chromium. Lunch predicts locally in a Wasm worker. The server sends scoped snapshots and changes. | Complete template language, offline and stale event handling, host and worker protocol and local-state tests. |
| M9 | Opt-in typed loopback connector, durable reservations and attempt journal, cancellation, retry and unknown outcome on ambiguous non-idempotent delivery. | General sink policy, streaming, dialogs, agent tools and embedding effects. |
| M10 | Four native hosts, three delayed persistent mTLS links, a signed end-viewer proof and source-side revocation | Remote pushdown, mirror leases and fences. Mirror policy needs a ruling. |
| M11 | SQLite store upgrades preserve legacy sessions, receipts, room links and plan digests. | A compatible offline upgrade covers 100,000 rows and a first explicit public carry through ordinary verbs is implemented. Remaining work includes online field upgrades, branches, undo, additional carry maps, tool adapters, owner carry/rewrite list and original-test parity. |
| M12 | Fixture host online backup and stopped-host restore with generation and ingress journal checks | Local vintage copies inspected. Remaining work includes production-space comparison under each viewer, production backup and monitoring, owner switch decision, then retirement and archiving. |

Production carry selection, acceptance of the comparison, switching the team's
deployment and deleting the replaced packages require the owner. The four named
workloads guide local implementation while those decisions remain open.
