---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the Build 37 language implementations, local timing controls and work deferred by the owner."
---

# Joins, quantified reads and arithmetic projections

The owner prioritized language capabilities and performance. We chose three
source programs to demonstrate independent capabilities. Each can run outside
the four demo workload names. The release groups multiple language additions
into one rehearsal. Access-change permutations, less common update sequences
and defects in superseded demo code are follow-up work. The complete milestone
counts still include these obligations.

## What the fixtures exercise

- Room Assignments uses a bounded public inner join. Both row identities form
  the result key. Two bookings with the same guest and room remain individually
  identifiable. We group the right relation once during evaluation. Full
  snapshot input, indexed maintenance and protected joins remain distinct
  performance and language questions.
- An installed inventory can test whether any or every admitted row satisfies
  a supported scalar comparison. The evaluator stops at the first witness or
  counterexample. A predicate that examines unrelated tables requires different
  dependency information.
- Line Prices uses multiplication, signed addition, subtraction and remainder
  inside a sorted projection. The row numeric domain imposes a safe-integer
  check on each intermediate result. We left general division open because
  TypeScript division may return a fraction. Native and Wasm results match the
  ordinary JavaScript fixture for the tested inputs.
- Topics and independently installed fixtures declare search and paging.
  FabriChat and an independent fixture declare a row editor. Legacy activity
  metadata seeds a generic rank index. The upgrade keeps imported activity and
  the 4,222 archived records. Individual search-hit templates and full removal
  of demo-specific services remain open.
- Build 36 CI observed an open SQLite descriptor immediately after the host
  announced readiness. Operator startup concurrently inspects each stored
  space for transforms to resume. The memory test now waits for the existing
  bounded parked condition, including the released writer lock, before taking
  its cold sample.

## Local measurements

The native join figures include process IPC. The Wasm join figures include
request and response exchange over the wire ABI. Both used identical input and
required byte-identical replies. With exactly two matches, the medians at 100,
1,000 and 10,000 rows per relation were 0.22, 1.78 and 19.93 ms in native and
0.75, 4.58 and 40.13 ms in Wasm. Seven samples followed warm-up per size.

For Line Prices we installed the plan once in release Wasm and measured 21
reads after four warm-ups. The timed region covered request serialization,
evaluation and reply decoding. Every returned row was checked against
JavaScript outside the timer. At 500 and 4,000 lines the six-operation
projection took 3.98 and 30.55 ms median. Resolving each verified binary
instruction once and invoking its checked numeric kernel brought these to 2.35
and 18.66 ms. Direct projected fields took 2.30 and 17.31 ms in the second run.
At 4,000 lines computed-read p95 fell from 33.87 to 20.60 ms. These are local
whole-view costs and include emitting all 4,000 results.

The quantifier benchmark started with a materialized public image. At 100,000
rows a first witness took 0.125 µs median over 21 samples, compared with 3.407
ms for filter and count. With no witness the times were 3.830 and 5.861 ms.

At 4,222 Topics the warm 50-row board read took 2.04 ms median and a selective
three-hit search took 0.93 ms. Broad search took 10.23 ms before the scoring
change. In a separate in-process FTS benchmark with the same matching
population, candidate scoring fell from 1.33 to 0.94 ms in Topics and from
1.31–1.34 to 0.94–0.97 ms in Workshop. The alternating optimized release builds
returned the same top 20 keys, positions and score bits. End-to-end search
latency includes work outside that scoring benchmark.

[Join and scale fixture](../../../runtime/core/tests/composition/keyed_join.mjs) ·
[Line Prices source](../../../row-patterns/samples/line-prices.ts) ·
[Quantifier installation](../../../runtime/core/server/tests/row_quantifiers.py)
