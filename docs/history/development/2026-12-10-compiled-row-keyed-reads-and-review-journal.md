---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Recorded Build 36 candidate evidence for keyed reads, native review recovery and managed-reader regression coverage."
---

# Opening keyed records and recovering consumed reviews

## Selection and addressing

An authored related collection supplies the same verified, bounded read for
initial selection and the selected-root subscription. The Field Specimens
fixture exercises two independent roots, a live edit, a bounded result, and
unchanged main-view output. FabriChat and the same independently authored
fixture exercise access under their own scopes. Revocation sends an
unavailable frame and closes the selected subscription. [Native fixture](../../../runtime/core/server/tests/related_collection.py)
[Browser fixture](../../../runtime/row-client/test/related-collection.cjs)

The startup catalog assigns a numeric URL segment to a collection. The initial
response can include one checked item outside the current list rather than
requiring a separate detail fetch. Topics keeps its existing `/top/<number>`
links. The independent Trail Register fixture uses `/mile/13`. Its authored
record has a label and numeric key. The native fixture covers authorized
lookup, a missing item and refusal of a mismatched instance. [Item route fixture](../../../runtime/core/server/tests/item_route.py)
[Browser route fixture](../../../runtime/row-client/test/item-route.cjs)

Topics declares the archived summary fields included in search projections.
The checked archive lookup uses the workload and row key and keeps its
existing authorized source projection. Archive ingestion, activity
ordering and enrichment, prose mentions and backlinks, editable discussion,
and the explicit web-link service still use Topics code. The generic route
does not itself reproduce those behaviors. [Search fixture](../../../runtime/core/server/tests/public_search.py)

## Review consumption and storage regression

The native review record binds the exact snapshot bytes to the actor, workload,
instance, row, action, positions, and plan and template hashes. Distinct rows
showing equal values cannot exchange claims. A transaction commits the claim
and local update together. Its result is released only after the consumed
nonce reaches the external restore journal. A child process exited between
commits and startup repaired the journal without applying the write twice.
Stopped restore rejected journal lag, retained consumed nonces for the
matching store, and discarded pending reviews. Canonical review
materialization, evidence validation and handler argument reconstruction
remain separate prerequisites to reviewed-action admission. Chat sends and
replies still use ordinary authorization. [Native review tests](../../../runtime/core/store/src/reviews/journal.rs)
[Stopped restore fixture](../../../runtime/core/server/tests/review_backup_restore.py)

CI runs the managed-reader fixture at 100, 1,000 and 10,000 rows in typed and
ordinary stores. It checks edits, retained receipts, reopen, parking, and
bounded indexed reads. This regression complements the separate Build 34
Darwin process-malloc and RSS measurements. It does not establish per-space
arena attribution, physical device reads, or reference-hardware targets.
[Storage fixture](../../../runtime/core/server/tests/store_memory_accounting.py)
[Build 34 measurements](2026-12-10-compiled-row-archive-room-and-nesting.md#separate-build-34-managed-reader-measurements)

## Regressions found during integration

A second favorite click could be discarded while the first save was pending.
The button now exposes its disabled state to the browser during the save and
retains focus. A held-request Chromium test observed both durable writes from a
second tab once each button became available.

The copied-board search rehearsal assumed every predecessor predated authored
search. It now checks the predecessor's declaration. Comparing optimized hosts
on the same 4,222-item copy preserved scores, spans, captured summaries and
detail. Thirty loopback requests had medians of 1.55 ms on Build 35 and 1.45 ms
on the candidate. A separate comparison with a debug binary took 21.99 ms on
the candidate and was excluded from the like-for-like figures.

Two independent public rule cascades each admitted eight hops and retained a
terminal refusal. Replaying the original event identifiers after a process
restart preserved both receipts, all eighteen feed entries and all sixteen
inbox receipts. More general cyclic policy remains open.

The compiler accepted malformed optional Chat adapter inputs that could fail
during rendering. The adapter now checks the projected row type for each
optional input that the source exports. Archive declarations also receive
source diagnostics for invalid or duplicate field names and for a declared
summary exceeding its detail fields.

Two startup directories could claim one personal-room destination. SQLite
rejected the second binding after the catalog had already recorded the extra
workload. The host now checks uniqueness before recording the catalog. A
rejected change can be followed by an ordinary reopen with the original
configuration.
