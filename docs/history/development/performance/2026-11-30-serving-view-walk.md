---
status: historical
created: 2026-11-30
archived: 2026-11-30
reason: "CPU attribution and paired heap and timing measurements for a Topics board snapshot."
---

# The serving worker's first render walk for a Topics viewer

## Where the worker spent its time

Three existing V8 sampling profiles span the returning viewer's navigation
through visible board text. The table attributes samples to the stack below
`collectViewRenderReads` in the serving worker. Each row includes its callees.
The rows overlap.

| Stack frame | Run 1 (s) | Run 2 (s) | Run 3 (s) |
| --- | ---: | ---: | ---: |
| `collectViewRenderReads` | 17.19 | 18.80 | 17.40 |
| `walkCell` | 15.55 | 17.07 | 15.74 |
| `validateAndTransform` | 12.91 | 14.14 | 13.13 |
| `resolvePath` | 8.67 | 9.54 | 8.78 |
| Transaction `#loadRoot` | 6.98 | 7.57 | 7.01 |

In the third profile, 6.89 seconds passed through replica read-through on a
miss. The engine's state read took 4.76 seconds, including 2.73 seconds decoding
stored documents. Integrating the read into the replica took another 1.98
seconds. By comparison, adding reads to the aggregate took 0.41 seconds of
self time. Replaying an identity-free cell avoids its transaction and renderer
schema traversal together.

## Board and comparison

The local benchmark used an Apple M5 Max with 128 GiB of memory and Deno
2.9.4. A browser opened a private copy of the board over loopback. The replay
used its captured speculative view, viewing identity, and execution snapshot
against the same fixed SQLite store through the serving runtime's
`engineReadThrough`. This view had one root and no observed execution nodes.

The walk reached 39,396 distinct cell addresses. It collected 174,032
distinct recursive reads and 259,354 distinct shallow reads. Sixteen addresses
in each list were scoped to a viewer. Reusing a whole walk required every read
to be identity-free. Reusing individual cells allowed the later viewer to read
five cells under its own identity and replay the other 39,391 from a still
attached viewer. It followed child links from its own roots in both cases.

An intermediate implementation kept a whole-walk read index alongside the
per-cell indexes. Its second viewer added 721 MiB of live heap. Letting an
invalidated cell expire the complete result removed the duplicate index for
both the first viewer and the later viewer. A viewer borrowing a complete
identity-free result keeps an aggregate index of its own.

Each trial started a fresh serving runtime and publisher. It published the
captured view once, kept that viewer attached, then added a distinct session
for the same principal in a separate publication. Both revisions used the
same view, storage state, and execution observations. Both ran on main
(`ec3733f392`) with the session-detach work from #10322 (`e79b9b1323`)
merged in. The walk timer surrounded `collectViewRenderReads`. The publication
timer included selection and delivery to an in-process recorder. Forced heap
collections ran outside both timers.

Heap measurements used V8's live JavaScript heap after storage synchronization,
runtime idle, and two full collections on separate event-loop turns. The first
viewer also populated the serving replica and engine caches. The second
viewer's heap delta measures the additional live heap with both viewers
attached. These measurements exclude the browser and the native SQLite cache.

## Results

Five pairs alternated which revision ran first. Median results follow.

| Viewer | Walk, control → change (s) | Publication, control → change (s) | Additional live heap, control → change (MiB) |
| --- | ---: | ---: | ---: |
| First attached viewer | 24.53 → 25.55 | 26.38 → 26.00 | 1,528 → 1,194 |
| Later viewer | 12.26 → 1.62 | 14.08 → 2.04 | 921 → 387 |

With both viewers attached, median total live heap fell from 2,491 to 1,624 MiB.
These totals include the 42 MiB live before the first publication. Each trial
measured the total directly, before rounding the per-viewer deltas.
The fastest later-viewer walks were 9.48 and 1.19 seconds.
The first viewer still traversed every cell. The host was busy, with one-minute
load averages of 26–131 at trial start.

| Raw samples in trial order | Control | Change |
| --- | --- | --- |
| First walk (ms) | 17620, 23249, 26362, 24526, 24665 | 18718, 24585, 26272, 26290, 25547 |
| First publication (ms) | 18823, 24972, 28311, 26376, 26463 | 19077, 25120, 26784, 26868, 26001 |
| First additional heap (MiB) | 1529, 1529, 1528, 1528, 1528 | 1194, 1194, 1196, 1194, 1194 |
| Later walk (ms) | 9476, 12950, 13024, 12146, 12262 | 1192, 2812, 1638, 1616, 1560 |
| Later publication (ms) | 11384, 14950, 14936, 14039, 14084 | 1507, 3410, 2221, 2042, 1952 |
| Later additional heap (MiB) | 920, 920, 921, 921, 921 | 387, 387, 386, 387, 387 |

## Selection and lifetime

The recorder hashed the complete JSON argument to `setViewSelection`, including
array order, generation, roots, inputs, pieces, eligible actions, producers,
and errors. All 20 publications delivered the same 29,559 input documents
and the same SHA-256 digest,
`2476aec7136b1477656cfa7ec691e3feeb6eadeb31ca73786f32d5afdeef9524`.

A repeat on #10322 alone and with this change, using the repository's Deno
2.9.8, gave the same digest. The later viewer added 920 and 387 MiB in that
comparison.

The publisher tests also exercised identity-dependent selections. Two
principals reached different visible children through a user-scoped cell.
Two sessions for one principal reached different children through a
session-scoped cell. The later session reused a common sibling, excluded the
first viewer's private child, and published the same selection as a fresh
publisher planning it alone. After the first viewer detached, changing the
common sibling invalidated the remaining session's walk.
