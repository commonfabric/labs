# Topics workload

Run from `runtime/core`.

```sh
cargo test --locked -p commonfabric-core-workloads
cargo test --release --locked -p commonfabric-core-workloads --test topics-figures -- --measure > /tmp/topics-figures.jsonl
```

The runner writes JSON Lines with 300 release samples per figure. It covers a
50-row activity window at all nine combinations of topic count and unrelated
history. The unrelated edits target rows in the Topics relation outside the
returned window. Each cold sample parks and reopens SQLite. The operating system
manages file-cache residency throughout the run. Warm reads use fresh read
snapshots and the repeated row reissues the same request.

The server figures cover one space, from the request to the verified result or
to the durable handler batch and resulting activity window. Each catch-up sample
branches from a checkpoint with all unrelated writes after the view's saved
position. It times the indexed read that finds 50 relevant changes and refreshes
the filing window. The join runs against a loaded world. Text search uses a
weighted FTS5 index maintained in the same transaction as the handler writes.
The release output also reports scan-based text search and the work of
individual detail queries. The scan-based search diagnostic uses 30 samples.

Rows, pages, bytes, SQLite VM steps, and syncs come from the binding. The
binding currently leaves index seeks uninstrumented and the report records
`index_seeks` as null. Indexed window reads have no result cache in this
fixture. The report covers local server endpoints using the verified
hand-written plan, with no browser proxy, reference hardware calibration, or
matched control.

## Release measurements

The tables compare the M4.8 figures in `41d3c84ef5`, a fresh run of that
revision, and [the current run](figures.release.jsonl) on an Apple M5 Max with
128 GiB of memory. Timings are medians in milliseconds. Host load varies between
runs. The JSONL identifies the parent revision and marks the working tree
containing the storage changes as dirty.

| Operation                  |       M4.8 | Fresh baseline |    Current |
| -------------------------- | ---------: | -------------: | ---------: |
| Join, 20 rows per input    |   0.116542 |      0.1040415 |   0.156938 |
| Join, 200 rows per input   |   1.182312 |       1.343792 |   1.025833 |
| Join, 2,000 rows per input | 56.6808335 |     69.7636255 | 12.0812085 |
| Wake and first window      |   20.24825 |     34.2915625 |   3.729583 |
| Full syncs on wake         |          4 |              4 |          0 |

The loaded join reads 6,000 input rows at the largest size and returns 2,000
rows. The two joins build 4,000 index entries and make 4,000 probes in place of
8,000,000 candidate pairs. Fuel still accounts for pair comparisons. The timing
includes scan ordering, field and label checks, projection, and 4,000 derived
row identities. It exceeds the 1 ms goal.

The wake sample uses 10,000 topics and 10,000 unrelated edits. A read lease
validates the WAL and durable head under the space lock. On a current store with
a reconciled journal, WAL restart and the epoch write wait for the first mutable
lease. Migration and restore reconciliation can still write.

### Durable writes and first window

The full run overlapped the store crash tests. The last column repeats the same
300-sample `write_figures` function alone against the release libraries after
the tests and full measurement finished. The median for each write type was one
full sync. Load on the shared host varies, so the timings do not isolate the
cost of maintaining the covering indexes.

| Operation       |       M4.8 | Fresh baseline |   Full run | Separate run |
| --------------- | ---------: | -------------: | ---------: | -----------: |
| Edit            | 13.9920835 |         8.9945 | 30.2795005 |    29.914063 |
| Create          | 10.0037495 |      9.0618335 | 15.4336455 |     16.05025 |
| 100-event batch |  17.974479 |      12.979896 | 43.4083125 |   55.4994585 |

A separate experiment alternated which of two fresh boards ran first for 300
rounds of the same edit, create, and batch requests. Both used the current
release libraries. On one board the two forward indexes ended at the row ID. The
other kept the covering payload. The table shows medians from that experiment,
outside the JSONL run. Creates wrote 25% more bytes. The timing difference
between boards was under 3% for each operation.

| Operation       | Key only (ms) | Covering (ms) | Key only (bytes written) | Covering (bytes written) |
| --------------- | ------------: | ------------: | -----------------------: | -----------------------: |
| Edit            |     20.110917 |       20.7055 |                   98,880 |                   78,312 |
| Create          |     13.788625 |     14.125958 |                   82,400 |                  103,000 |
| 100-event batch |     36.367229 |     36.340083 |                1,161,840 |                1,198,920 |

### Work at 100 / 1,000 / 10,000 topics

Each series below uses 100 unrelated edits. Binding rows include the snapshot
catalog. On a public board the verified equality filter selects an ordered or
inverse index prefix. Backlinks seek each distinct source number through the
filing index. Mixed visibility uses full evaluation to preserve observations and
skip audits.

| One-result read | Baseline binding rows | Current binding rows | Current decoded rows |
| --------------- | --------------------: | -------------------: | -------------------: |
| Detail          |    111 / 1011 / 10011 |         12 / 12 / 12 |            1 / 1 / 1 |
| Comments        |    112 / 1012 / 10012 |         12 / 12 / 12 |            1 / 1 / 1 |
| Links           |    112 / 1012 / 10012 |         12 / 12 / 12 |            1 / 1 / 1 |
| Backlinks       |    112 / 1012 / 10012 |         13 / 13 / 13 |            2 / 2 / 2 |

| Activity window pages        |         M4.8 | Fresh baseline |      Current |
| ---------------------------- | -----------: | -------------: | -----------: |
| Wake and first window        | 34 / 62 / 98 |  34 / 60 / 102 | 33 / 35 / 36 |
| After relevant write         | 17 / 45 / 81 |   17 / 43 / 85 | 14 / 16 / 17 |
| First read by another viewer | 17 / 45 / 81 |   17 / 43 / 85 | 14 / 16 / 17 |
| Repeated read                | 17 / 45 / 81 |   17 / 43 / 85 | 14 / 16 / 17 |

The forward index for a stored window includes the encoded payload after the
total order key. This trades index space and write work for contiguous window
reads. Large values still use external blob slots.

The two T-VIEW-74 tests run by default. Their empty-body fixture reads 62
binding rows and decodes 50 at every size. A fresh one-row seek, including both
ends of the visibility range, reads 13 / 15 / 17 pages at 100 / 1,000 / 10,000
topics across all three history sizes. Seven pages hold the SQLite schema,
including the membership tables. The tests allow one additional level per end
per tenfold increase and at most two more pages for the remaining 49 rows.
Rewriting the window can move its last row across one leaf boundary.
