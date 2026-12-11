---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded Build 41 language, binding, refusal and selected-discussion proofs."
---

# Bound query providers, held-row writes and discussion pages

## Separate installations

The compiler emitted opt-in query interfaces for the Departure Feed and My
Departures. A private operator request matched the exported scalar fields to
the requested fields by type and name and persisted the field IDs and both
executable digests. The consumer had a per-viewer route selection. Its
SQLite read sought into the selected provider before limiting the results.
No departure rows were copied into the consumer's durable store.

Tests rebound an unchanged reader between distinct providers, reopened it
and confirmed a stale pin refused. A reader with no binding received a
refusal. A valid query with no results returned an empty list. Chromium
checked live additions, changing one viewer's route independently of another,
and reload. An obsolete source subscription closed and the reader reconnected
to the new provider. The provider's unrequested note stayed outside the reader
projection. In native tests with 100 and 10,000 unrelated rows, the same two
results required 35 SQLite VM steps for typed rows and 28 for JSON. The range
statements performed no full scans or sorts.

We kept this first operator binding local to one space and to explicitly
exported public rows in an unlabeled store. Cross-space grants, protected
providers and writable binding chains needed further work. Corrupting a
disposable binding pin required the normal writer's restore sidecar: copying
only the main SQLite file tested startup recovery instead. The final refusal
test changed the stopped disposable store in place.

## Held rows, partial writes and refusal visibility

A handler could assign to a row it found with a real keyed lookup, after
checking the same binding for presence. Integer compound assignments reused
existing verified reads and partial writes. The compiler lowered
`Object.assign(held, { ... })` to one partial write and checked each property's
type because TypeScript's general Object.assign signature permits unrelated
fields. The fixture also used `satisfies Partial<Parcel>`. A separately
compiled self-only store verified that absent or unreadable keys skipped
the assignment and retained unrelated fields. The installed scale run used
the SQLite primary key at 16 and 10,000 rows.

LANG-40 permits refusal with a reason, and LABEL-33 limits what the caller
can distinguish. We reused the evaluator's request-only guard-prefix proof
for bounded literal reasons. A direct blank parcel filing returned its
authored reason. A refusal after a staged write discarded the write and kept
the uniform message. A prior row read, a nested branch, protected state, a
bound action or internal dispatch also kept the uniform message. Dynamic
reasons and reasons authorized through more general label derivations
remained open. The default Wasm module was 240,955 bytes gzip.

## Paged item transport

On an installed host the first document, point read and live subscription
selected the same authorized item page. Chromium navigated in both directions
and saw a remote edit on the selected page. Reassembling the returned IDs
matched the full response at 100, 1,000 and 10,000 child rows for each of
two separately named workloads.

Measurements below used the release binary, 20 warm loopback GETs after
three warmups, and uncompressed JSON. Times include decoding the response.

| 10,000 child rows | Full bytes | First 50 bytes | Last 50 bytes | Full / first / last median |
| --- | ---: | ---: | ---: | --- |
| Topics, archived and live | 3,300,204 | 16,756 | 17,109 | 51.25 / 1.65 / 6.97 ms |
| Workshop, captured JSON | 3,019,184 | 13,486 | 13,598 | 31.09 / 12.88 / 12.74 ms |

Deep offsets still cost work. Captured JSON still required parsing the large
archive on the server. The compatibility endpoint remained callable for raw
full reads. The four demos reopened on Tailscale, including archived topic
2884. The live switch preserved all 4,222 captured topics and 71 receipts.
A vote on a copy of the shared store reached authoritative confirmation
without moving the focused card. The two new public samples were installed
and bound through the operator with no synthetic departure events.

The optional wider test selection against main also exercised the original
Toolshed FabriChat join flow. A visitor's group failed to appear in the chat
manager within 300 seconds. That test drove the original runtime. The
compiled-host first-document and browser checks passed on this release.

[Query proof](../../../runtime/core/tests/composition/query_bindings.py) ·
[Held parcel proof](../../../runtime/core/tests/composition/held_row_assignment.py) ·
[Page benchmark](../../../runtime/core/server/tests/item_page_scale.py)
