# Mail store workload

A space that mirrors a mail connector's store: one row for each message, with
its headers and its body text. The workload measures whether the row runtime
holds such a store at 215,000 messages with 1.6 GB of body text, and at
1,000,000 messages with 10 GB.

Run from `runtime/core`.

```sh
cargo test --locked --workspace --test mail
cargo build --release --locked -p commonfabric-core-cf
cargo build --release --locked -p commonfabric-core-workloads --example mail-store
target/release/examples/mail-store --work /tmp/mail --sizes 1000,10000,215000 --floor > /tmp/mail-figures.jsonl
```

[The driver](driver.rs) starts `cf serve` as a process of its own on a
deployment under `--work`, installs [the pattern](main.ts), and writes generated
messages through the pattern's `append` verb. At each size in `--sizes` it stops
and takes every read and write figure, so one run shows how each figure grows
with the store. It prints one JSON line for each figure. Delete the work
directory when a run is done. Allow space for both the server and the SQLite
floor when running with `--floor`.

| Option                          | Meaning                                                                           |
| ------------------------------- | --------------------------------------------------------------------------------- |
| `--sizes`                       | The message counts at which figures are taken, ascending                          |
| `--body-bytes`                  | The mean body length. `0` writes header-only rows of about 265 bytes of text      |
| `--body-cap`                    | The longest body. `0` sets no bound                                               |
| `--batch-rows`, `--batch-bytes` | The most rows and the most text bytes in one `append` call                        |
| `--samples`                     | Samples for each timed figure. A 95th percentile is printed from 300              |
| `--floor`                       | Also run the same reads and writes on [a hand-written SQLite store](floor.rs)     |
| `--text-units`                  | The length in UTF-16 units of the one text value the driver writes and reads back |
| `--cf`, `--port`, `--seed`      | The server binary, its loopback port, and the generator's seed                    |

## What is generated

[The generator](generate.rs) is seeded and gives the same messages on every
platform. Words are drawn from a 30,000-word vocabulary with a Zipf
distribution, bodies are whole paragraphs from a pool of 4,000, and body lengths
are exponential around the mean. Each message carries one token that no other
message holds, so a search for one message has one answer. A message joins one
of the 5,000 most recent conversations with probability 0.12 and starts a
conversation otherwise. All of the data is synthetic.

## What is measured

Each timed figure is taken twice. `median` runs from the row client's request to
its reply, over a loopback socket. A call's reply follows the durable commit. A
read or a call through the client is a resolve, a describe, and the operation,
and a call also syncs the client's journal, so `median` includes those.
`server_median` is the server's own time for the operation, from the request's
entry into the directory to its outcome, which the server records for each
request when `CF_WORK_LOG` is set
([the server's settings](../../server/README.md)). The driver sets it. A target
is a server figure. The driver uses server times when every sample has one and
client times otherwise. `judged_on` identifies that choice. A figure is `met`
only when its median and every required 95th percentile meet their targets. With
fewer than 300 samples a passing median and a required 95th percentile give
`measured` until the percentile is available. The first read after a restart
counts every request since the restart, so that it includes waking the space.

| Figure                                              | What it times                                                                                                    |
| --------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `bulk`                                              | Rows and megabytes of text per second through `append`, over the whole fill, its first tenth, and its last tenth |
| `read.number.repeated`                              | The exported count, read again with nothing changed                                                              |
| `event.insert_by_key`                               | `upsert` of one message whose key is not stored                                                                  |
| `read.window.after_write`                           | The 50 newest messages, after a write                                                                            |
| `read.newest_per_key.after_write`                   | The newest message of each of the 50 most recent conversations, after a write                                    |
| `event.update_by_key`                               | `upsert` of one message whose key is stored, at keys spread over the store                                       |
| `event.unrelated_value`                             | A write to one value that no message row depends on                                                              |
| `read.rows_with_key.after_write`                    | The messages of one conversation, after that conversation is selected                                            |
| `work.rows_with_key`                                | Rows read and decoded, pages read, and expected message count for each successful conversation read              |
| `read.search.rare_term`, `read.search.common_terms` | The first 50 hits for a token one message holds, and for three common words                                      |
| `fresh.write_to_subscriber`                         | From sending one new message until a subscriber of the conversation list has it                                  |
| `memory.*`                                          | The server's resident memory after the figures at a size, and with the subscriber                                |
| `disk`                                              | Bytes under the deployment's `data` directory over bytes of text written                                         |
| `text.one_value`                                    | Whether one text value of `--text-units` is written and read back                                                |
| `limit.event_bytes`, `limit.commit_size`            | What a call past a bound returns, and whether the space answers a read afterwards                                |
| `wake.first_read.*`                                 | The first read after the server process starts                                                                   |

A figure whose request is refused prints the refusal in place of a time, and its
status is `refused`. A figure whose answer has the wrong number of rows has the
status `wrong`.

For each search, `work.search` records hits, rows read, rows decoded and pages
read. The driver marks a search wrong if it decodes more than the hits and the
two input rows. With `--floor`, the driver measures the rare token and three
common words at every requested size. The median must stay within twice the
corresponding SQLite median and, through 100,000 messages, within 8 ms. The
driver reports the corresponding 95th percentile targets at twice the floor and
20 ms.

## Floors at the design size

[`floors.rs`](floors.rs) writes the same generated store by hand in SQLite, in
the layout the specification gives a space, and takes each read and write with
no engine. Where the specification leaves a design open it runs each candidate.
It has three modes, each a process of its own, and prints one JSON line for each
figure.

```sh
cargo build --release --locked -p commonfabric-core-workloads --example mail-floors
target/release/examples/mail-floors fill --work /tmp/mail-floors --messages 215000 --body-bytes 7300
target/release/examples/mail-floors read --work /tmp/mail-floors --messages 215000 --body-bytes 7300
target/release/examples/mail-floors write --work /tmp/mail-floors --messages 215000 --body-bytes 7300
```

`write` leaves the store larger than it found it, so it runs last. A store of
1,000,000 messages with bodies of 10 KB is 16 GB.

## Not yet measured

- The page path. The pattern has no view template, so every figure is taken
  through the row client.
- Several clients at once.

## Targets and figures

The
[targets](../../../../docs/specs/compiled-row-runtime/01-targets-and-measurement.md)
apply at 1,000,000 messages. Times are server medians in milliseconds unless
marked otherwise.

### Watershed with message bodies

Both `mail-store --floor` runs on Watershed (`c4-highcpu-32`, 32 vCPUs)
completed the fill without a refusal. At `4360c85359`, the mean body was 7,300
bytes and the sizes were 1,000, 10,000 and 215,000 messages. At `8cd540389f`,
the mean was 10,000 bytes and the run added a fourth size of 1,000,000. The
middle column below gives the starting point for the latter run.

| Operation                       | 215,000 at `4360c85359` | 1,000 at `8cd540389f` | 1,000,000 at `8cd540389f` |
| ------------------------------- | ----------------------: | --------------------: | ------------------------: |
| Repeated count                  |                   0.690 |                 0.436 |                     0.456 |
| Newest 50 after a write         |                   2.975 |                 3.604 |                     3.036 |
| Newest per key after a write    |                   3.553 |                 3.669 |                     3.544 |
| Rows with one key after a write |                   0.763 |                 0.693 |                     0.819 |
| Insert by key                   |                   4.596 |                 4.420 |                     4.625 |
| Update by key                   |                  27.326 |                14.279 |                     4.597 |
| Write an unrelated value        |                   2.775 |                 2.681 |                     2.916 |
| Rare search                     |                   0.932 |                 0.840 |                     1.228 |
| Common search                   |                  62.711 |                22.770 |                   198.133 |

The update-by-key medians at `8cd540389f` ranged from 4.597 ms at 1,000,000 rows
to 33.491 ms at 215,000. That 7.29× spread exceeds the 2× limit. Neither run
sampled 100,000 rows, so the five-size comparison is incomplete.

Both newest-per-key medians were below 5 ms at the final sizes. The bound
applies to p95, which the runs did not establish. The window and rows with one
key missed the 0.1 ms median target, and the three writes missed 1.5 ms.

The rare search decoded one hit and read a median of 112 and 178 pages at the
two final sizes. Both times missed twice the SQLite floor (0.108 and 0.198 ms
for SQLite). Common search beat SQLite at both sizes, 62.711 against 216.559 ms
and 198.133 against 1,213.944 ms. These comparisons cover medians. The engine
samples were too few for a 95th percentile.

| Final size                          | 215,000 | 1,000,000 |           Target |
| ----------------------------------- | ------: | --------: | ---------------: |
| Text (GB)                           |   1.644 |    10.340 |                  |
| Store (GB)                          |   3.935 |    22.102 |                  |
| Store / text                        |   2.39× |     2.14× | ≤3× (5× ceiling) |
| Server RSS with one subscriber (MB) |  118.03 |    112.93 |             ≤200 |
| Bulk write (rows/s)                 |     149 |       120 |             ≥400 |
| Last tenth (rows/s)                 |     115 |       106 |                  |
| Bulk text (MB/s)                    |    1.14 |      1.24 |               ≥3 |
| Write to subscriber (client ms)     |  15.981 |    29.540 |                — |
| First count after restart (ms)      |  11.546 |    42.701 |              ≤15 |
| First window after restart (ms)     |  14.284 |    45.087 |              ≤15 |

The final fill intervals started at 10,000 and 215,000 rows respectively. Both
missed the bulk throughput targets. The subscriber figures measure time to
receipt at the client. The 10 ms bound applies to server p95 from event
admission to handing the frame to the subscriber's socket. These runs leave that
bound unverified.

Both restart medians met 15 ms at 215,000 and missed it at 1,000,000. At a
million rows, the server also read back a value of 1,048,576 UTF-16 units and
remained usable after refusing an oversized event.

### Measurements on the 18-core host

The machine was under load throughout these runs. Compare each result with the
floor taken in the same run.

#### At `fe0f8b0933`, before any change

[Header-only rows](figures/fe0f8b0933-headers.jsonl) to 40,000 messages, and
[rows with bodies](figures/fe0f8b0933-bodies.jsonl), which stop at 760 messages
because the space goes offline.

| Target                                   | Target at 1,000,000 messages                                             |                                                   1,000 rows |            10,000 rows |                                                                                                                       40,000 rows |
| ---------------------------------------- | ------------------------------------------------------------------------ | -----------------------------------------------------------: | ---------------------: | --------------------------------------------------------------------------------------------------------------------------------: |
| Flatness of every figure                 | Within 2 times from 1,000 rows                                           |                                                              | 7 times for one number |                                                                                                           19 times for one number |
| Read one number                          | Flat                                                                     |                                                         12.4 |                   87.0 |                                                                                                                             239.7 |
| Read a 50-row window by an indexed order | 0.1, and at most 2 times the floor plus 1 ms                             |                                                         59.7 |                refused |                                                                                                                           refused |
| Read the rows with one key               | 0.1                                                                      |                                                         16.4 |                  223.9 |                                                                                                                           refused |
| Newest row for each key, 50-row window   | 5                                                                        |                                                         77.3 |                refused |                                                                                                                           refused |
| Text search, 50-row window               | At most 2 times the floor                                                |                                       22.0 rare, 25.1 common |                refused |                                                                                                                           refused |
| One event, durable, a new key            | 1.5                                                                      |                                                        106.0 |                refused |                                                                                                                           refused |
| One event, durable, a stored key         | 1.5                                                                      |                                                         95.0 |                refused |                                                                                                                           refused |
| One event, durable, an unrelated value   | 1.5                                                                      |                                                         63.6 |                  174.3 |                                                                                                                             437.7 |
| A new record until a subscriber has it   | 10                                                                       |                                192.2 at 760 rows with bodies |                        |                                                                                                                   no first answer |
| Bulk write, header-only rows per second  | 400, the same at the end as at the start                                 |                                                          372 |                    282 |                                                                                                                                89 |
| Bulk write with bodies                   | 400 messages and 3 MB of text per second, 1,000 rows or 8 MB in one call | 173 messages and 1.3 MB per second, then offline at 760 rows |                        |                                                                                                                                   |
| Wake and answer a read                   | 15                                                                       |                                 84.6 at 760 rows with bodies |                        |                                                                                   1,432 for one number, and the window is refused |
| Server memory for one space              | Under 200 MB with a conversation list and one conversation subscribed    |                                                        43 MB |                 106 MB |                                                                                                294 MB, and 316 MB during the fill |
| Disk over text                           | 3, and at most 5                                                         |                                                         14.4 |                    7.3 |                                                                                                  7.0 header-only, 3.8 with bodies |
| A limit that is reached                  | A refusal that names the limit and its value, and the space stays usable |                                                              |                        | The session is closed and the space is offline until the server restarts, for an event over 1 MiB and for a commit over 512 pages |
| One text value                           | 1,048,576 UTF-16 units                                                   |                                                              |                        |                                                                                         Rejected as an invalid event above 32,768 |

The floor in the same header-only run, at 40,000 rows: a 50-row window 0.014,
the rows with one key 0.006, one row by key 0.005, the newest of each key 0.026,
search 0.05 for a rare term and 0.69 for common words, an insert 4.3, and an
update by key 4.1.

Every refused read above is refused as `not-found`, and every refused event as
`budget` with no detail.

#### At `fb78eb643d`

[Header-only rows](figures/fb78eb643d-headers-1000.jsonl) at 1,000 messages,
taken for the one target below. The other figures of that run are those of a
store of 1,000 rows and are not figures for a target.

| Target                  | Target at 1,000,000 messages                                             | Figure                                                                                                                                                                                                                     |
| ----------------------- | ------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A limit that is reached | A refusal that names the limit and its value, and the space stays usable | An event of 2 MB is rejected as `budget` with `event-bytes` and 1,048,576. A commit past the write-ahead batch is refused as `budget` with `commit-pages` and 512. The space answers a read after each. Met at 1,000 rows. |

The bounds themselves are unchanged, so one call still carries less than the
target asks, and one text value is still refused above 32,768 UTF-16 units.

#### At `3866c7b259`, a request loads the relations it reads

[Header-only rows](figures/3866c7b259-headers.jsonl) at 1,000, 10,000, and
40,000 messages, and [the same run](figures/24d08ff066-headers.jsonl) on the
commit before it. The one-minute load average was 30 during the earlier run and
18 during the later one. Each cell is the earlier median and then the later one.

| Target                                 | Target at 1,000,000 messages                  | 1,000           | 10,000            | 40,000            |
| -------------------------------------- | --------------------------------------------- | --------------- | ----------------- | ----------------- |
| Read one number                        | Flat, and at most 2 times the floor plus 1 ms | 8.3, then 3.5   | 66.3, then 1.5    | 176.4, then 1.4   |
| One event, durable, an unrelated value | 1.5                                           | 60.8, then 51.8 | 129.7, then 155.7 | 246.2, then 168.1 |

Reading one number no longer grows with the store. At 1.4 ms it is above the 1
ms its bound allows over a floor that this run does not take. An event that
writes an unrelated value reads the same 22 rows at 1,000 and at 10,000
messages, and its time still grows: a profile at 10,000 puts it in the commit
and in admission, and not in the handler's run. Every other figure has the
status it had: a window, a search, and a write by key are still refused from
10,000 messages.

#### At `f5ebd8b857`, an event syncs once

[Header-only rows](figures/f5ebd8b857-headers.jsonl) at 1,000, 10,000, and
40,000 messages, and [the same run](figures/7f221eb9ed-headers.jsonl) on the
commit before it, taken one after the other. The one-minute load average was 7
at the start of the earlier run and 8 at the start of the later one. Each cell
is the earlier median and then the later one.

| Target                                  | Target at 1,000,000 messages                  | 1,000           | 10,000                           | 40,000                             |
| --------------------------------------- | --------------------------------------------- | --------------- | -------------------------------- | ---------------------------------- |
| Read one number                         | Flat, and at most 2 times the floor plus 1 ms | 1.5, then 1.7   | 1.6, then 1.2                    | 1.4, then 1.3                      |
| One event, durable, an unrelated value  | 1.5                                           | 40.3, then 22.1 | 44.0, then 26.9                  | 42.0, then 23.3                    |
| One event, durable, a new key           | 1.5                                           | 49.6, then 33.3 | refused, then refused            | refused, then refused              |
| One event, durable, a stored key        | 1.5                                           | 47.8, then 30.0 | 93.2, then 79.3, one sample each | 246.9, then 230.3, one sample each |
| A new record until a subscriber has it  | 10                                            |                 |                                  | no result, then no result          |
| Bulk write, header-only rows per second | 400, the same at the end as at the start      | 688, then 747   | 461, then 692                    | 228, then 324                      |

An event that writes an unrelated value takes the same time at each size, on
both commits. The growth the section above records did not repeat in separate
runs at one size each on the earlier commit (41.4, 39.5, 41.7, and 45.5 at
1,000, 10,000, 20,000, and 40,000 messages) and followed the load of the machine
within a run. A second pair of runs gave 47.5, 42.6, and 108.0 on the earlier
commit and 29.2, 28.7, and 23.6 on the later one.

The later commit removes four of the five syncs the server made for one event.
The server's own time for this event, taken with a timer that is not in the
tree, is 6.1 at 1,000 messages and 6.2 at 40,000, and 10.2 for the one event in
ten whose commit also starts a new write-ahead log. The rest of the 22 to 27 the
client measures is the client's journal, which syncs a file and its directory,
and a resolve and a describe before the call. The target of 1.5 is missed at
every size. The floor for one durable insert in this run is 4.1, so the target
is below what one sync costs on this machine.

Every other figure has the status it had. An event that adds a message is
refused from 10,000 messages with `fuel` and 1,000,000. An event that updates a
stored message commits one sample and is then refused the same way, and the time
of that sample grows with the store: the event reads every message. A window, a
search, and the newest row for each key are refused from 10,000 messages with
`elements` and 4,096, and the rows with one key at 40,000 with `value-bytes` and
33,554,432. The freshness figure has no result, because its subscriber receives
no first delivery within 30 seconds. Reading one number is unchanged, and is
above the 1 ms its bound allows over a floor this run does not take. The bulk
write is above 400 rows per second at 1,000 and 10,000 messages in the later run
and below it at 40,000, where it is slower at the end of the store than at its
start: 471 rows per second in the first tenth and 247 in the last. At 1,000
messages the bulk figure of the earlier commit was 131 in one run and 688 in the
other, so the pair does not show whether the bulk write changed.

The floor in the later run, at 40,000 rows: a 50-row window 0.010, the rows with
one key 0.004, one row by key 0.003, the newest of each key 0.026, search 0.03
for a rare term and 0.25 for common words, an insert 4.1, an update by key 3.9,
and a bulk write of 8,904 rows per second.

#### At `7abb267807`, a window of the newest rows reads an index

[Header-only rows](figures/7abb267807-headers.jsonl) at 1,000, 10,000, and
40,000 messages. The one-minute load average was 42 at the start and 13 at the
end. [The run before it](figures/78afea5863-headers.jsonl) is on `78afea5863`,
at 1,000 and 10,000 messages, with 40 samples and a load of 27. It timed the
server from the request's entry into the space's turn, and the later run from
its entry into the directory. Times are the server's median in milliseconds.

| Target                                  | Target | Before, 1,000 | Before, 10,000 | 1,000 | 10,000  | 40,000  |
| --------------------------------------- | ------ | ------------- | -------------- | ----- | ------- | ------- |
| The 50 newest messages                  | 0.1    | 21.9          | refused        | 1.8   | 1.4     | 1.7     |
| First read after a restart, that window | 15     |               | refused        |       |         | 7.7     |
| One event, durable, an unrelated value  | 1.5    | 6.4           | 6.5            | 7.7   | 6.5     | 9.5     |
| Rows with one key                       | 0.1    | 7.5           | 70.0           | 10.2  | 63.4    | refused |
| One event, durable, a new key           | 1.5    | 18.4          | refused        | 22.6  | refused | refused |

The window is answered at every size and does not grow with the store. It misses
0.1, and it misses twice the floor plus 1 ms, which is 1.03 in this run. At
1,000 messages each read follows a write. At 10,000 and 40,000 the write by key
is refused, so those reads follow no write. The first read of the window after a
restart meets its target at 40,000, from 10 samples.

The newest row for each key and the text search are still refused from 10,000
messages with `elements`, and the writes by key with `fuel`. The bulk write was
971 rows per second up to 1,000 messages and 234 from 10,000 to 40,000, where
the last tenth ran at 196: it misses 400 and slows as the store grows. No run
compares it under the same load with and without the index, so the index's cost
to a write is not known. The server held 323 MB at 40,000 messages with one
subscriber, over the 200 MB target.

#### At `f4e7dc26d6`, an append does not load the collection

[Header-only rows](figures/f4e7dc26d6-headers.jsonl) to 40,000 messages in calls
of 40 rows, and [to 100,000](figures/f4e7dc26d6-headers-1000-row-calls.jsonl) in
calls of 1,000. The runs before it,
[in calls of 40](figures/c28242f7a4-headers.jsonl) and
[of 1,000](figures/c28242f7a4-headers-1000-row-calls.jsonl), are on
`c28242f7a4`, which merged the bulk-write, memory, and text-value packages. The
one-minute load average was 23 to 69 in the earlier runs and 36 to 110 in the
later ones, so a time here is an upper bound at best.

| Bulk write, rows per second           | First tenth | Last tenth | All  |
| ------------------------------------- | ----------- | ---------- | ---- |
| Calls of 40, 10,000 to 40,000, before | 265         | 85         | 146  |
| Calls of 40, 10,000 to 40,000         | 560         | 576        | 392  |
| Calls of 1,000, to 10,000, before     | 1488        | 1354       | 1394 |
| Calls of 1,000, to 10,000             | 1896        | 1783       | 1763 |
| Calls of 1,000, 10,000 to 100,000     | 889         | 768        | 491  |

The rate no longer falls as the store grows. In both longer runs the middle was
slower than either end, for a reason not yet known. The rows have no bodies, so
the target of 400 messages with 3 MB of text each second is not measured.

Server medians at 100,000 messages, from 10 samples: one number 1.3 ms, the 50
newest messages 4.4, one durable event that writes an unrelated value 10.9, the
first read after a restart 9.7 for one number and 16.2 for the window. The
window, the event, and the first read of the window miss their targets of 0.1,
1.5, and 15.

The server held 328 MB at 40,000 messages and 697 MB at 100,000, where the
target is 200. These are taken after reads that load every message before they
are refused. The newest row for each key, the search, and the writes by key are
refused from 10,000 messages, and the rows with one key from 40,000. The
freshness figure has no result, because its subscriber receives no first
delivery.

One text value of 1 MiB is accepted at every size. Its read back is refused with
`value-bytes` at 40,000 messages. The first append after a wake, after
the last row was removed or moved up, or after a commit that did not come from
an event of the list's own pattern, passes over the table once.
