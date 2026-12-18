---
status: historical
created: 2026-11-30
archived: 2026-11-30
reason: "Compared changes to the uncached serving render walk on one Topics board."
---

# The cost of a full serving render walk

An offline serving runtime opened the same fixed Topics board as in [the
attached-view investigation](2026-11-30-serving-view-walk.md). Each first
publication started a fresh process, engine, replica, and publisher. It read
the tree from its root with no prior walk to replay. A second publication added
another session with the first still attached. The replay read from a local
SQLite copy through the storage engine, without a browser or network service.

The experiments found ways to reduce heap use. None established a repeatable
reduction in cold walk time large enough to justify changing the traversal. The
runtime kept its existing behavior.

## What the walk cached

Of 17.40 s sampled under the walk, 13.13 s went through schema projection
(`validateAndTransform`). That included 7.01 s loading document roots and
2.82 s decoding stored values. Those times overlap.

Each of the 39,396 walked cells opened a read transaction. Reading a cell
through that transaction hashed its view reference, looked up the projected
value, and stored it on a miss. Across the first publication the transactions
reported 91,929 misses, 91,929 insertions, and zero hits. The original
serving-worker CPU profile attributed 0.85 seconds of a 17.40-second walk to
hashing those references, including callees.

The cache-bypass candidate read node values, props, children, and component
projections through the same transaction and schemas, skipping just that
transaction's projected-value cache in the render walk. Link resolution and the
per-cell walk and invalidation caches kept their ordinary behavior.

## First publication

Eleven paired trials on the merge of #10330 used Deno 2.9.8 on an Apple M5 Max.
The order alternated within each batch. Each trial started a fresh process and
used the same SQLite state and empty execution snapshot. The walk timer
surrounded `collectViewRenderReads`. Walk thread CPU covered the synchronous
interval from the end of snapshot comparison through the render timer.
Publication CPU included all process threads. Two full collections after
synchronization measured live JavaScript heap relative to the empty runtime.
The first viewer also populated the engine and replica caches.

| Median | Walk (s) | Publication (s) | Walk thread CPU (s) | Publication CPU (s) | Added heap (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Control | 14.70 | 14.98 | 14.59 | 19.20 | 1,188 |
| Change | 15.09 | 15.43 | 14.96 | 20.20 | 1,184 |

The last six pairs also measured instructions retired across all process
threads during the walk interval using macOS `proc_pid_rusage`.

| Pair | First run | Walk (ms), control / change | Walk thread CPU (ms), control / change | Retired instructions (billions), control / change |
| ---: | --- | ---: | ---: | ---: |
| 1 | Control | 21,080 / 18,815 | 19,280 / 17,874 | — |
| 2 | Change | 14,695 / 18,965 | 14,586 / 18,328 | — |
| 3 | Control | 14,248 / 12,559 | 14,165 / 12,504 | — |
| 4 | Change | 14,393 / 15,982 | 14,278 / 15,631 | — |
| 5 | Control | 14,723 / 14,508 | 14,633 / 14,404 | — |
| 6 | Change | 13,734 / 15,087 | 13,653 / 14,964 | 148.07 / 151.47 |
| 7 | Control | 15,358 / 13,197 | 15,268 / 13,050 | 151.58 / 143.87 |
| 8 | Change | 17,496 / 14,984 | 17,167 / 14,857 | 143.72 / 144.70 |
| 9 | Control | 14,728 / 15,750 | 14,620 / 15,598 | 147.91 / 143.62 |
| 10 | Change | 13,980 / 15,870 | 13,836 / 15,688 | 143.26 / 145.68 |
| 11 | Control | 12,890 / 12,055 | 12,806 / 11,975 | 145.75 / 145.73 |

The candidate finished first in six of eleven pairs. The median paired
difference (change minus control) was -0.21 s. The first five pairs had median
walk times of 14.70 s and 15.98 s. The next six had medians of 14.35 s and
15.04 s. Median instruction counts in the six instrumented pairs were 146.83
and 145.19 billion. Host load varied across runs, and the individual wall times
overlap.

The later viewer's median walk took 1.04 s in control and 1.08 s with the
candidate. It added 387 and 387 MiB respectively. All 44 publications in the
eleven pairs selected the same 29,559 input documents. The complete ordered
argument to `setViewSelection` had SHA-256
`2476aec7136b1477656cfa7ec691e3feeb6eadeb31ca73786f32d5afdeef9524`.

## Other trials

Each row compares a prototype with its own batch's control. The first three ran
before #10330 merged and the rest ran on its merge commit. Host load varied
considerably. In the first batch the control's walks ranged from 18.70 to
132.66 s. The table includes all numbered trials for each prototype.
Only the last three trials of the first batch had CPU samples for every arm. All 188
recorded publications, including preliminary runs, had the same selection.

| Prototype | Trials per version | Median walk, control → prototype (s) | Median publication CPU, control → prototype (s) | Added heap, control → prototype (MiB) |
| --- | ---: | ---: | ---: | ---: |
| Group read addresses by path and keep a set of document IDs | 4 | 32.67 → 68.32 | 25.23 → 24.65 | 1,188 → 1,106 |
| Allocate child maps and action sets only where a trigger trie uses them | 4 | 32.67 → 27.36 | 25.23 → 25.23 | 1,188 → 1,104 |
| Shorten schema memo keys when the link and document name the same entity | 4 | 32.67 → 39.08 | 25.23 → 26.13 | 1,188 → 1,188 |
| Build each trigger trie on its first lookup | 3 | 29.11 → 32.97 | 24.98 → 27.13 | 1,188 → 880 |
| Freeze freshly parsed JSON without recording every container in the weak cache | 3 | 29.11 → 32.14 | 24.98 → 24.83 | 1,188 → 1,116 |
| Defer only a single reader with at most eight paths | 3 | 21.26 → 24.05 | 24.34 → 24.76 | 1,189 → 1,124 |
| Combine bounded trie deferral with JSON freezing | 3 | 21.26 → 21.14 | 24.34 → 23.16 | 1,189 → 1,052 |
| Bypass the value cache for structural reads and keep it for component projections | 9 | 16.32 → 15.55 | 21.37 → 20.24 | 1,188 → 1,184 |
| Bypass the value cache for all explicit cell reads in the walk | 9 | 16.32 → 14.53 | 21.37 → 19.32 | 1,188 → 1,184 |

Deferring every trie saved the most heap. It also moved work proportional to a
document's whole readership onto the first matching write. Freezing plain JSON
sped up decoding in isolation, but checking a decoded graph for deep frozenness
could then traverse it again. The transaction-cache experiment was confined to
reads the planner made during a cell's walk. A component that requests the same
projection twice in one walked cell can pay for it twice. The zero-hit
observation and speed measurements describe this board.
