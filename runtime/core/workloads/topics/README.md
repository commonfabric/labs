# Topics workload

Run from `runtime/core`.

```sh
cargo test --locked -p commonfabric-core-workloads
cargo test --release --locked -p commonfabric-core-workloads --test topics-figures -- --measure > /tmp/topics-figures.jsonl
```

The runner writes JSON Lines with 300 release samples per timing row. It covers
a 50-row activity window at all nine combinations of topic count and unrelated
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
individual detail queries.

Rows, pages, bytes, SQLite VM steps, and syncs come from the binding. The
binding currently leaves index seeks uninstrumented and the report records
`index_seeks` as null. Indexed window reads have no result cache in this
fixture. The report covers local server endpoints using the verified
hand-written plan, with no browser proxy, reference hardware calibration, or
matched control.

The regular scaling test asserts flat rows, pages, and bytes across unrelated
history and 50 decoded rows across relation sizes. The exact physical-I/O gate
across topic counts is opt-in while M4.7 is open.

```sh
cargo test --locked -p commonfabric-core-workloads --test topics t_view_74_activity_window_physical_io_is_flat_across_topic_counts -- --ignored
```
