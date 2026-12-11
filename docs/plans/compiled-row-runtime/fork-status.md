# Execution status on the implementation fork

The [HTML implementation tracker](../../../runtime/row-client/implementation.html)
gives the user story, local evidence and substantial omissions for each milestone.
The demo serves it at `/implementation`. Update it when a story becomes usable,
a substantial omission changes, or a gate is decided. The work-package chart
uses the numbered headings from each plan. Update the evidence notes in
`runtime/row-client/update-progress.py` and run that script to refresh the
standalone HTML. Its `--check` option verifies the saved chart.

The owner asked the fork to continue implementation across milestone boundaries
with outside decisions recorded. A runnable slice in this table does not close
the milestone's acceptance gate. The
[proposal's checklist](README.md#milestones) retains those gates.

| Milestone | Running or verified on the fork | Outstanding work |
| --- | --- | --- |
| M0 | Rust native/Wasm builds, workload controls, local runtime and hardware probes | Complete comparable floors and control records. Reference machine, stable media and signed-off Wasm budget need outside evidence. |
| Language | Workload census, authoring types, search references and checked-in operation vectors | Complete original-test parity and remove the remaining prototype operations, semantics for unsupported constructs and author trials. |
| M1 | Verified scalar and structured programs, native and Wasm evaluation, identity mint, 729 of 787 counted operation vectors. Row-plan integer addition and Boolean negation call the verified interpreter. The correspondence gate rejects public Rust decisions with missing or stale spec claims. | Full portable IR, remaining operations, additional policy decisions and resource bounds. |
| M2 | SQLite batches, scoped retries, durable ingress reservations, writer locking and a copy-on-write column image with fixed scalars and packed UTF-8 shared by reads and transaction-local handlers. First view and subscription reads can load bounded images off the writer thread and validate the store, generation, scope, plan and revision before adoption. New operator-installed public primitive relations use checked field-ID columns and indexed windows. | Typed migration of prior rows, protected layouts, cached reference slots, arena accounting, full label integration, bounded WAL and fault qualification. |
| M3 | Join, vote, recast and remove, three independent rendered voters, predictions, authoritative SSE updates, restart | General CFC decisions and paired-world observability, replay under proofs, full workload behavior and target figures. |
| M4 | Verified dependencies for installed local views, public prepared snapshots, per-viewer marks, scoped subscriptions, indexed top-50 Topics, class-qualified FTS5, maintained search updates and older board references, archived discussion, locally owned comment edits and retractions, per-actor card paging and activity ordering. | General demand graph, history-floor catch-up for parked views, independent recomputation across label changes and history-size targets. |
| M5 | Local profile creation, selection and edit, personal room creation and rename, locally addressed shared rooms, replies, indexed append, a bounded parent-and-children read, per-user and per-occurrence ownership and grouped reads. Owned items binds a row action to a keyed child across reordering. | Independent child deployment, general composition, nested collection lifetimes, production profile membership and original workload parity. |
| M6 | 100 independent databases, idle park/wake, four shared workers, typed public cross-space projection and a paired storage comparison at 100 to 50,000 Topics. Configured public rules deliver idempotently to a second space through the ordinary sequencer. | General rule lowering, protected references, full fairness targets and Gate A on the designated storage and hardware. |
| M7 | The host loads a separately compiled startup catalog. All four authored workload modules have been compiled. Each has native, Wasm and plain-JS comparisons. The compiler emits stable field locks. An operator can install a fifth separately compiled source in a running space. | Language-wide lowering, field locks, diagnostics and verifier coverage. |
| M8 | All four workloads and Checklist use checked source-authored templates. Chat uses a host room roster, a bounded thread read and client-managed drafts. Topics uses indexed search, subscriptions for new matches and keyed discussion reads. A sixth program imports its row child and its handler. Checklist loads the original registered cf-input on demand. Chromium exercises typed events, independent readers and reload. A Wasm worker predicts Lunch votes. All four demos have an authoritative first API response. | Full template language, registered components on the four starter screens, shell navigation from a space and target ID, source migration of specialized interactions, offline semantics and full worker protocol. |
| M9 | An authored event can atomically queue a typed loopback request. Owner-scoped subscribers can attach during delivery and recover the terminal response after restart. Worker recovery, cancellation, retry and unknown outcomes are exercised across crashes. | General sink policy, stream bindings for browser templates, dialogs, agent tools and embedding effects. Derived requests await ruling D14. |
| M10 | Four native hosts over delayed persistent mTLS connections, public source filter and projection, signed mirror leases, revocation, durable generation floor, exact-position fenced events, public push, explicit stream release and reconnect repair. | Public two-commit delivery across two native hosts has a crash and deduplication test. Live grant-change ordering, cross-host restore reconciliation, general remote scheduling and private mirrors remain open. |
| M11 | Compatible offline upgrade of 100,000 rows, a public carry through ordinary verbs, installed-pattern upgrades preserving data, a private checkpoint and comparison rehearsal for the public Checklist fixture, and compiled-host adapters for CLI, state inspector and FUSE. | Online field upgrades, copy-on-write branches with live grants, merge, undo and recovery, additional carry maps, owner carry and rewrite list and original-test parity. |
| M12 | Online backup, restore journals, private staging, operator counts and local accept and decline rehearsals. The original engine resumed on decline and its archive stayed byte-identical on acceptance. | Coordinated drain of the team deployment, comparison for every production space and authorized member, owner decision, then retirement and archiving. |

Production carry selection, acceptance of the comparison, switching the team's
deployment and deleting the replaced packages require the owner. The four named
workloads guide local implementation while those decisions remain open.
