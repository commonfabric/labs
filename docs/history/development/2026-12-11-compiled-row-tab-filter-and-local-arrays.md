---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the Build 53 language subset and browser timings."
---

# Tab-local filters over shared records and captured arrays

Two tabs using one writer cookie opened a compiled Tab Board with North and
South records. Changing a filter caused zero writes. Filing one new South
record sent one durable event. Both tabs received it and continued to show
their own selection. A reader could filter the records. Reopening the database
preserved all three records and their receipts. Restarting a tab reset its
choice. Neither the local filter gesture nor its value appeared in the ledger.

The compiler split verbs by the scope of their reads and writes. Each stage
used the same verifier and row evaluator. The source page exposed the host
and session plans. The first implementation required a browser worker before
the selected rows appeared. Evaluating the default selection over the actor's
existing public projection let the host send a ready first screen. Matching
the subscription's first snapshot preserved that result until a change
required a worker. The 753-byte tab plan and 385-byte three-record frame are
uncompressed JSON. The default Wasm measured 249,157 gzip bytes and all
three profiles together measured 522,963 bytes.

Chromium alternated between the two packaged implementations after one warm-up
per build. Two disposable stores held matching North and South records. Over
eight opens per build with 50 ms emulated network latency, time to the first
visible record fell from 203.20 to 124.80 ms median. The first implementation
requested Wasm on all eight opens. The later one requested it on zero.

## Scope decisions and gaps

The mixed stage accepted up to four public relations with 100 rows per
relation and 64 KiB of inputs per frame. A 101st row and an oversized string
frame both produced a refusal. Two named spaces running the identical pattern
returned only their own records. The labeled-store test denied a shared read,
a first frame, and a durable write. Support for authorized projections with
labels, larger input windows and a handler that clears or restores a tab
draft as it sends a durable message remained open.

The separate dispatch fixture captured a bounded dense scalar array before
a row update. An alias saw the original value after that update. A guarded
selection handled a null or absent element. The tests rejected a sparse
literal, a spread and a 129-element literal. Mutation and further
transformations of local arrays remained open. All 43 authored sample and
playable sources compiled with their locks. The last unchanged-source census
was 0 of 477.

[Tab Board source](../../../row-patterns/samples/tab-board.tsx) ·
[Dispatch source](../../../base/pattern-compiler/test/fixtures/dispatch-choices.ts) ·
[Browser and durable checks](../../../runtime/core/server/tests/tab_board.py)
