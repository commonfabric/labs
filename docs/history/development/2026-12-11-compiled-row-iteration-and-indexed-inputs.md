---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded Build 40 language bounds, measured ordinary HTTP reads and authored selected-item rows."
---

# Atomic row iteration, indexed query inputs and authored discussion

## Updating several rows in one verb

Warehouse Reset iterated a complete public writable relation in row-key order,
captured the before-images once and committed the selected changes together.
A negative value on a later row refused the whole request. A policy-bearing
store refused this form. The first implementation covered one current-row write
site, allowed up to 32 body steps, and bounded both captured input and output
at 8 MiB. We chose explicit refusal above 1,024 rows because silently taking
the first page would give an incorrect meaning to a complete loop. Private
relations, writes before the loop and larger resumable changes remained open.

One release-host request changed 1,021 of 1,024 bins in 20.83 ms. Opening a
1,025-row store and running the same verb produced a refusal in 6.13 ms with
no changed rows. Separate native and Wasm runs also refused at 10,000 rows.
The combined default Wasm artifact was 240,712 gzip bytes.

## Supplying a query from storage

Route Board uses a caller-owned parameter, a public provider and a private
provider. The verified bounded ascending equality shape allowed the store
to read the parameter and both ranges in one transaction. Storage indexes
included the authorization partition. The caller saw only their own reminders.
A missing match yielded an empty window. Other query shapes kept their
previous read path. Separately installed and rebound providers remained open.

Median localhost GET time in milliseconds over 25 warm reads on each host:

| Unrelated rows per provider | Two matches, baseline | Two matches, indexed | Empty, baseline | Empty, indexed |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 5.88 | 0.81 | 4.33 | 0.72 |
| 1,000 | 7.99 | 0.91 | 6.16 | 0.82 |
| 10,000 | 54.27 | 2.47 | 67.94 | 1.14 |

Concurrent development made absolute latencies variable. A separate isolated
comparison at 10,000 rows measured 32.09→0.35 ms for two matches and
31.40→0.32 ms for an empty result. The SQLite range statements took 26 and 14
VM steps for the public provider and 28 and 16 for the private provider at
every scale, with zero scan or sort steps. A separate point seek supplied the
parameter. The portable JavaScript, native and Wasm comparisons used full
input images and established result parity.

## Rendering the selected item's rows

Topics display revision 21 supplied comment body, author, dates and management
controls through the same verified child-collection binding as an independently
installed Workshop. Selection distinguished archived and live keys. The DOM
window held 50 rows. The detail endpoint still transferred the whole selected
discussion. Links, thread context and permission handling still required some
Topics-specific presentation. We kept the named-adapter count at two.

The combined build also accepted composite keys in sorted scalar projections,
retained stored names across a grouped summary field rename, and type-checked
summary aggregation against Integer fields. The current Rust issuer-write
admission already checked existing row ownership on deletion, including on
the Maintenance Ranking example.

The copied-store vote completed with an unchanged focused card and a confirmed
receipt. The live switch preserved 4,222 archived topics and 68 receipts.
Chromium checked five live addresses and opened topic 2884 over Tailscale.

[Warehouse fixture](../../../runtime/core/tests/composition/warehouse_iteration.py) ·
[HTTP comparison](../../../runtime/core/tests/composition/query_inputs.py) ·
[Authored discussion](../../../row-patterns/playable/topics.tsx)
