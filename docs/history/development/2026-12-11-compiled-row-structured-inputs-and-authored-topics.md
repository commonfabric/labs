---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded Build 43 handler and Topics proofs, timings and remaining host work."
---

# Structured handler inputs, indexed uniqueness and authored Topics

## Applying a batch

Catalogue Adjustments accepted an event with a typed array inside a record.
Its handler destructured the event, renamed fields from each array element,
read the current stock row and wrote it in the same transaction. Two entries
for one SKU saw each other's changes in input order. The installed fixture
accepted 128 updates, refused 129, preserved zero and an empty string, and
used the previous memo when an optional field was omitted. A malformed
later entry or a refusal after staging an earlier update left the stock
unchanged. Reopening SQLite retained the result. Native and default Wasm
matched JavaScript for accepted inputs and ordinary handler refusals.

The compiler bound destructured fields to their immutable event paths.
Nested and direct access emitted identical plans. The type-level check also
covered an input composed from two intersected records. Existing top-level
scalar destructuring retained its wire form. We kept explicit null, tagged
unions, arbitrary array mutation and aggregate helper parameters open for
separate work. A field's omission and an explicit null require separate
event semantics. The default Wasm was 247,832 bytes gzip under the provisional
250,000-byte guard.

## Checking a natural key before writing

A public register's equality count read through its declared natural-key index
on the writer transaction. The handler subtracted each touched row's durable
match and added its staged match, including renumbering and removal. Two
requests for one number in the same physical commit produced one success and
one refusal. Actor-scoped relations used their authorized evaluator path.

The matched comparison used 15 warm loopback event requests per case with
durable receipts in both release binaries. Each table entry is the median in
milliseconds for the scan control followed by the indexed version.

| Unrelated rows | Existing key | Missing key | Uniqueness refusal |
| ---: | ---: | ---: | ---: |
| 100 | 5.00 → 4.99 | 5.02 → 4.94 | 5.04 → 4.95 |
| 1,000 | 5.04 → 5.05 | 4.96 → 5.01 | 5.11 → 5.04 |
| 10,000 | 9.42 → 4.98 | 9.35 → 4.89 | 9.07 → 5.01 |

At every size a typed single-match statement took 17 SQLite VM steps and a
JSON single match took 18. Neither performed a full scan. Reading a field
through an ordinary natural-key find was a separate capability.

## Opening an authored Topics screen

A public window and declared references supplied the current board, linked
items and choices. Museum exhibits used different field names and opaque
key-based routes. Its two-row window exposed a related exhibit beyond the
window. In Chromium a reader followed that link, opened the next exhibit
and returned through browser history. Removing the lookup declaration
caused installation to refuse the template.

Removing the Topics presentation wrapper first exposed an upgrade bug:
a retained catalog display's verified origin had been inferred from the
old wrapper. The running program now retains its verified catalog origin
through upgrade and reopen. Ordinary installs still have to pass the
verifier. Only FabriChat still requires a named presentation adapter for
its current screen. The Topics-specific archive, discussion, mention and
backlink services and earlier display compatibility remain.

Two local release hosts used copies of the same populated store. Over 12 warm
navigations after three warmups per host, alternating which host ran first,
the median navigation-to-render time for 50 board cards was 31.80 ms with
Build 42 and 32.15 ms with Build 43. Topic 2884 took 31.60 and 30.35 ms.
The measurement ended on the next animation frame with the relevant DOM
present. Headings matched on both hosts. These timings describe the local
comparison. The retirement removed a browser dependency.

On a disposable import all 4,222 archive summary/detail records were
byte-identical after a reference write and restart. The live upgrade
preserved 72 receipts, all six existing operator installations and the
departure binding. A copied-store vote confirmed once with stable focus and
geometry. Museum exhibits was subsequently installed as a seventh sample.

[Installed batch proof](../../../runtime/core/tests/composition/structured_events.py) ·
[Indexed handler comparison](../../../runtime/core/tests/composition/indexed_handlers.py) ·
[Archived reference proof](../../../runtime/core/server/tests/public_reference_lookup.py)
