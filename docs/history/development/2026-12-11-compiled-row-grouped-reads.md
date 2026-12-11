---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the Build 38 candidate's language decisions, per-feature evidence, and remaining limits."
---

# Compiling ordinary grouped reads, string expressions and authored search cards

## Language choices

Room Bookings counts reservations for each room using a filtered collection
inside a bounded parent map. Room Utilization uses the same source shape for
count, sum and null-seeded extrema. The compiler recognizes the relationship
between the parent key and the child field. The aggregate descriptor matches
the explicit `summarizeRows` implementation. Several parents can share a join
key and retain their individual keys. An empty group keeps its parent with
zero count and sum, and null extrema.

We started with an explicit operator to establish what a backend could
execute. That alone left the plan's ordinary authored expression unsupported.
The second pass proved that the nested TypeScript expression produces the same
executable and lock. The evaluator reads both snapshots, groups only keys in
the requested parent window, and traverses the contributing rows once.
Incremental maintenance across commits and indexed joins are open.

The shipment fixture delivers the same labels using a module-local function and
arrow helper. We limited guarded helpers to arguments whose evaluation can be
inlined safely. Switch arms use literal labels and a default return. A default
handles a stored or supplied tag beyond the author's usual cases. This slice
does not validate arbitrary tagged unions at admission. Event parameter
destructuring uses the original wire field even if renamed locally. The actual
Lunch Poll cast handler uses it and shorthand row fields. Its compiled event
instructions match Build 37.

The catalog-label fixture uses UTF-16 length, prefix, suffix, substring
membership and first-match index. Optional numeric positions can fall in the
middle of a surrogate pair. The ordinary installed JSON transport accepts
well-formed Unicode, while the portable text operation library can represent
unpaired surrogates. The compiler diagnoses an unrepresentable literal.

## Presentation and host behavior

Workshop and Topics templates render authorized search hits. The checked item
key opens the declared record route. Workshop can display its public edition
field. It cannot project a detail-only field into search. Topics display 18
uses the archived byline, comment count and date on authored search cards.
The 17→18 private upgrade left executable digest, archived detail, and the
recorded retry receipt intact. The Topics adapter still supplies discussion
and search state. Room Assignments also became a separately installed demo on
the serving Build 37, with room and reservation controls visible in a writer
browser.

## Measurements

A local release run with 10,000 parent and 10,000 contributing rows, returning
20 summaries, took 20.97 ms median in native IPC and 42.55 ms via the Wasm
wire interface on the ordinary-source implementation. An earlier combined
run measured 16.16 and 32.49 ms. Dataset, returned rows and the inclusion of
JSON transfer matter when comparing these figures. Neither benchmark measures
an indexed SQLite join.

With six string projections per row, 21 measured reads at 1,000 and 10,000 rows
took 3.87 and 37.76 ms median through native NDJSON. Prepared Wasm took 6.56
and 64.85 ms including JSON transfer. These are complete projections. The
combined default Wasm build measured 249,733 bytes gzip against the
provisional 250,000-byte guard.

[Grouped source](../../../row-patterns/samples/room-utilization.tsx) ·
[Native and Wasm comparison](../../../runtime/core/tests/composition/grouped_summary.mjs) ·
[String fixture](../../../base/pattern-compiler/test/fixtures/catalog-labels.ts)
