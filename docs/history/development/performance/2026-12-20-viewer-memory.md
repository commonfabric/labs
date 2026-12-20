---
status: historical
created: 2026-12-20
archived: 2026-12-20
reason: "Five local T-TGT-15 viewer memory samples at ef00f23053."
---

# T-TGT-15 viewer memory

Five runs of the [viewer test](https://github.com/commonfabric/labs/blob/ef00f2305354aa63b41878a18ac851ab116043ce/runtime/core/server/tests/t_tgt_15.rs#L1282)
used the Cargo test profile on an Apple M5 Max running macOS 27.2.1 and
Rust 1.93.0. A release build ran concurrently. These are local diagnostics.

## Additional bytes per viewer class

Each entry divides the change across 16 additional classes by 16. All five
runs met both [memory limits](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#protocol-memory-and-wake-bounds).
The columns overlap and cannot be summed.

| Sample | Space arena | Live Rust | Live SQLite | Process RSS |
| --- | ---: | ---: | ---: | ---: |
| 1 | 0 | 46,851 | 0 | 45,056 |
| 2 | 0 | 44,903 | 0 | 45,056 |
| 3 | 0 | 46,187 | 0 | 44,032 |
| 4 | 0 | 46,175 | 0 | 41,984 |
| 5 | 0 | 46,159 | 0 | 40,960 |
| Median | 0 | 46,175 | 0 | 44,032 |
| Limit | 65,536 | Diagnostic | Diagnostic | 65,536 |

## Method

Each run started an isolated process. The [fixture](https://github.com/commonfabric/labs/blob/ef00f2305354aa63b41878a18ac851ab116043ce/runtime/core/server/tests/support/board.rs#L373)
populated the synthetic board through its verbs and checked the stored count
of 10,000 rows. All 18 clients opened their own sockets and read their Home
aliases before the first sample. Two clients warmed the worker pool and
subscribed to the board before the baseline. The remaining 16 subscribed
in turn. Each client checked the same 50 ranks in descending order and
kept its subscription open through the final sample.

The test counted requested Rust bytes still allocated and queried
`sqlite3_memory_used()` across all connections. Both samples in each run
had a positive SQLite reading. The test read the board's arena meter and
sampled resident memory with `ps`. It used the server's Rust allocator
selection, system on macOS and mimalloc on Linux. The test kept SQLite
accounting enabled and skipped the Linux server's glibc startup tuning.

Run from `runtime/core` at `ef00f23053`.

```sh
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=4
for sample in 1 2 3 4 5
do
  cargo test --locked -p commonfabric-core-server --test t_tgt_15 -- \
    t_tgt_15_viewer_class_memory_bound --exact --nocapture
done
```
