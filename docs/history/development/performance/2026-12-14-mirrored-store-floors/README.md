---
status: historical
created: 2026-12-14
archived: 2026-12-14
reason: "Floors measured once, to back amendments to a specification."
---

# Floors for a mirrored store

These are the operations of a mirrored mail store written by hand in SQLite,
with no engine, at 1,000, 10,000, 100,000, 215,000, and 1,000,000 messages.
They were taken on 2026-12-14 to find out what the compiled row runtime's
specification can ask of a store of that size, and to choose between designs
where the specification left one open. No figure here is a result for the
engine.

## What was run

The program is [floors.rs](floors.rs), with the generator
[generate.rs](generate.rs) beside it. It has three modes, each a process of
its own. `fill` writes the store, 1,000 messages to a transaction. `read`
takes the read and search figures in a process that has done nothing else.
`write` takes the write figures and leaves the store larger than it found
it, so it runs last. The files `results-*.jsonl` hold every line the
program printed, and the tables below are those lines as
[render.py](render.py) prints them:

```text
mail-floors fill  --work DIR --messages 215000 --body-bytes 7300
mail-floors read  --work DIR --messages 215000 --body-bytes 7300
mail-floors write --work DIR --messages 215000 --body-bytes 7300
python3 render.py results-*.jsonl
```

The store is laid out as the specification lays out a space:

- One table of messages with a key, a conversation, a sender, a subject, a
  snippet of 200 bytes, and a time. It has a unique index on the key, an
  index on the time, one on the conversation and the time, one on the
  sender and the time, and one on the sender alone. The last exists only
  to measure a window that has no index on its order.
- The bodies in a table of their own, as large values are.
- A table of conversations with each one's newest message and an index on
  that message's time, written in the transaction of each message. It
  exists only to compare a kept relation with a walk.
- An FTS5 table over the subject, the body, and the sender that holds no
  copy of the text.

The messages are generated from a seed. No real store was read. A body is
drawn from 4,000 paragraphs of 60 to 140 words each, over a vocabulary of
30,000 words with a Zipf distribution, and ends in a token no other message
holds. Its mean length is 7.3 KB up to 215,000 messages and 10 KB at
1,000,000. About one message in eight joins one of the 5,000 most recent
conversations, and a sender is drawn from 3,000 with a Zipf distribution,
so the most frequent sender holds about one message in nine.

## What the figures leave out

- There are no labels. A store with labels has a class column leading each
  index and one seek for each class a viewer reads.
- There is no log record, no change index, and no outcome row, so a write
  here is less than an event's commit writes.
- The operating system's file cache held the file for every read, the wake
  included.
- The machine was an Apple M5 Max with 18 cores and 128 GiB, on macOS
  27.2.1, with SQLite 3.46.0 through rusqlite 0.32.1. It ran other work
  throughout, with load averages between 50 and 100, which the last table
  gives for each run. The times are therefore higher than an idle run
  gives, and a comparison between two rows of one table is worth more than
  either figure. Every write ends in a sync that reaches stable media
  (`fullfsync`), which takes about 4 ms on this machine and is most of
  each small write.
- The text is synthetic. Every body shares its paragraphs with others, so
  a search for frequent words matches most of the store. Real mail has a
  longer tail, and a search of it for frequent words matches fewer
  messages than here.

## The figures

### Reads

Milliseconds, as median / 95th percentile of 300 samples, or the median
alone where fewer were taken.

| Read, by messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| The 50 newest messages, by the index on the time | 0.012 / 0.014 | 0.012 / 0.042 | 0.013 / 0.014 | 0.013 / 0.022 | 0.012 / 0.029 |
| The same with each message's body | 0.068 / 0.266 | 0.079 / 2.078 | 0.065 / 0.197 | 0.076 / 0.578 | 0.081 / 0.150 |
| The 50 newest messages of one sender, by one index on sender and time | 0.013 / 0.024 (122 hold the key) | 0.013 / 0.025 (1,164 hold the key) | 0.015 / 0.427 (11,530 hold the key) | 0.014 / 0.015 (25,008 hold the key) | 0.011 / 0.026 (116,301 hold the key) |
| The same by an index on the sender alone, then a sort | 0.104 | 1.031 | 19.6 | 28.7 | 383 |
| One conversation with its bodies | 0.006 / 0.011 | 0.008 / 0.023 | 0.013 / 0.055 | 0.011 / 0.019 | 0.020 / 0.416 |
| One message by its key | 0.002 / 0.003 | 0.003 / 0.009 | 0.006 / 0.017 | 0.005 / 0.007 | 0.007 / 0.125 |
| The newest message of each of the 50 newest conversations, by walking the time index and probing the conversation index | 0.018 / 0.025 | 0.019 / 0.019 | 0.023 / 0.482 | 0.022 / 0.022 | 0.025 / 0.039 |
| The same from a kept table of conversations with an index on the newest time | 0.015 / 0.023 | 0.015 / 0.016 | 0.019 / 0.020 | 0.019 / 0.020 | 0.020 / 0.024 |
| The same by grouping every row | 0.200 | 0.846 | 14.0 | 24.2 | 92.0 |
| Opening the file on a new connection and reading the 50 newest messages | 0.673 / 6.477 | 8.507 / 26.2 | 0.652 / 8.235 | 1.509 / 14.3 | 0.296 / 0.538 |

### Text search

Milliseconds for a 50-row window, as median / 95th percentile where 300
samples were taken, with the rows that match.

| Search, by messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| One token that one message holds, ranked | 0.017 / 0.019 | 0.024 / 0.060 | 0.042 / 0.157 | 0.051 / 0.238 | 0.054 / 0.231 |
| The first three words of a stored subject, ranked | 0.160 (median 11 match, most 651) | 2.574 (median 166 match, most 9,900) | 12.8 (median 1,109 match, most 99,077) | 24.2 (median 12,440 match, most 205,771) | 95.9 (median 14,910 match, most 527,974) |
| The same, the first 50 matches unranked | 0.040 | 0.094 | 0.247 | 0.304 | 0.536 |
| Three of the most frequent words, ranked | 2.153 (867 match) | 24.5 (8,532 match) | 931 (85,713 match) | 603 (184,152 match) | 4,353 (888,665 match) |
| The same, the first 50 matches unranked | 0.030 | 0.036 | 0.068 | 0.063 | 0.056 |
| A prefix that 1,000 tokens begin with, ranked | 0.553 | 0.665 | 0.882 | 0.596 | 0.766 |

### Writes

Each transaction ends with one sync that reaches stable media (`fullfsync`).

| Write, by messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| One message with its body, its text index entries, and its conversation's kept row, in milliseconds | 8.916 / 21.9 | 14.1 / 64.6 | 13.6 / 60.0 | 11.7 / 44.5 | 4.074 / 18.1 |
| One field of a row found by its key, in milliseconds | 6.769 / 15.1 | 10.2 / 27.1 | 9.708 / 25.5 | 6.610 / 16.1 | 3.030 / 4.649 |
| The same where the field is in the text index | 8.757 / 24.0 | 12.9 / 50.0 | 12.4 / 60.1 | 8.266 / 41.0 | 3.807 / 18.1 |
| One transaction of 1,000 records found or not found by key, 500 changed and 500 created, in milliseconds | 832 | 1,142 | 1,935 | 324 | 661 |
| One message whose body is 1 MiB, in milliseconds | 43.3 | 105 | 141 | 34.0 | 36.7 |
| Reading that body back, in milliseconds | 0.319 | 0.261 | 0.262 | 0.158 | 0.228 |
| 1 message per transaction: messages a second | 72.0 | 44.5 | 45.0 | 74.5 | 172 |
| 1 message per transaction: MB of text a second | 0.657 | 0.412 | 0.390 | 0.607 | 1.688 |
| 1 message per transaction: milliseconds per transaction | 13.9 | 22.6 | 22.2 | 14.1 | 5.860 |
| 10 messages per transaction: messages a second | 360 | 212 | 176 | 360 | 510 |
| 10 messages per transaction: MB of text a second | 2.771 | 1.644 | 1.316 | 2.770 | 5.293 |
| 10 messages per transaction: milliseconds per transaction | 28.1 | 49.7 | 56.8 | 28.3 | 19.7 |
| 100 messages per transaction: messages a second | 786 | 338 | 400 | 394 | 739 |
| 100 messages per transaction: MB of text a second | 6.082 | 2.546 | 3.026 | 3.062 | 7.640 |
| 100 messages per transaction: milliseconds per transaction | 134 | 297 | 255 | 271 | 135 |
| 1,000 messages per transaction: messages a second | 1,375 | 668 | 745 | 950 | 742 |
| 1,000 messages per transaction: MB of text a second | 10.4 | 5.088 | 5.782 | 7.396 | 7.569 |
| 1,000 messages per transaction: milliseconds per transaction | 727 | 1,514 | 1,343 | 1,086 | 1,358 |
| 100 per transaction, everything kept: messages a second | 452 | 294 | 354 | 552 | 473 |
| 100 per transaction, no kept table of conversations | 644 | 282 | 306 | 828 | 576 |
| 100 per transaction, no text index | 766 | 1,004 | 1,474 | 2,105 | 2,404 |

### Writing the store

The store is written 1,000 messages to a transaction. A rate is the messages
or the megabytes of text divided by the time inside the transactions.

| Writing the store, by messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Messages a second, whole store | 705 | 763 | 598 | 597 | 1,139 |
| MB of text a second, whole store | 5.584 | 5.848 | 4.578 | 4.565 | 11.8 |
| Messages a second, first tenth | 705 | 608 | 1,053 | 801 | 1,491 |
| Messages a second, last tenth |  | 943 | 599 | 701 | 1,329 |
| Messages a second, slowest tenth | 705 | 608 | 353 | 379 | 774 |

### Disk and memory

| By messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Text held, MB | 8 | 77 | 765 | 1,644 | 10,340 |
| File, MB | 14 | 124 | 1,224 | 2,624 | 16,069 |
| File as a multiple of the text | 1.74 | 1.62 | 1.60 | 1.60 | 1.55 |
| of which the bodies | 1.05 | 1.05 | 1.05 | 1.05 | 1.04 |
| of which the text index | 0.55 | 0.49 | 0.48 | 0.47 | 0.46 |
| of which the rows, their five indexes, and the kept table | 0.07 | 0.07 | 0.07 | 0.07 | 0.05 |
| Resident memory of the reading process after the windows and lookups, MB | 7 | 11 | 50 | 88 | 88 |
| after grouping every row, MB | 7 | 11 | 51 | 88 | 88 |
| after the searches, MB | 19 | 40 | 398 | 793 | 740 |

### The runs

| By messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Seconds for `fill`, and the machine's load averages after it | 2, 75.67 75.97 75.86 | 14, 57.60 68.93 73.09 | 169, 101.53 89.37 81.03 | 365, 86.83 96.56 90.66 | 971, 38.29 51.09 63.12 |
| Seconds for `read`, and the machine's load averages after it | 1, 75.67 75.97 75.86 | 6, 54.67 68.13 72.79 | 24, 115.41 93.62 82.81 | 29, 89.21 96.46 90.84 | 102, 60.11 56.17 63.82 |
| Seconds for `write`, and the machine's load averages after it | 111, 54.19 68.92 73.16 | 166, 94.51 78.71 76.18 | 160, 118.33 102.09 87.97 | 108, 57.67 82.16 85.87 | 95, 59.31 56.68 63.18 |

## What the figures show

**A read by an index does not grow with the store.** The 50 newest messages,
the 50 newest of one sender, one conversation, one message by its key, and
the newest message of each of the 50 newest conversations take the same time
at 1,000 messages and at 1,000,000, to within the noise of a loaded machine.
Reading 50 bodies with a window costs about six times the window alone at
every size.

**A window over the rows of one key needs one index on the key and the
order.** With an index on the key alone, the rows that hold the key are read
and sorted, and the time grows with them: it is tens of thousands of times
the indexed window where 116,301 rows hold the key.

**The newest row of each group needs no stored state.** Walking the index on
the time and keeping each row that a probe of the index on conversation and
time shows to be its conversation's newest reads in the same time as a kept
table of conversations, at every size. The kept table costs a write in each
insert. The last three rows of the write table put that between nothing and
a third of the rate, and the machine's load moved both rows by as much.
Grouping every row grows with the store. In this data a conversation's
newest messages are few. A store in which one group holds thousands of the
newest rows makes the walk longer, and the kept table does not have that
case.

**A ranked text search costs what it matches.** A search for one rare token
is flat. A search for the first three words of a subject grows with the
messages that hold them, and a search for three frequent words, which most
messages hold here, takes seconds at 1,000,000. The first 50 matches of the
same query, unranked, are read in a time that does not grow. A prefix that
1,000 tokens begin with is flat.

**The memory of a process that searches is not bounded by the page cache.**
After the windows and lookups, the process holds its 64 MiB page cache and
little else, at every size. A pass that groups every row adds nothing,
because SQLite streams it through the same cache. After the searches the
process holds several hundred megabytes from 100,000 messages on.

**The file is about 1.6 times the text.** The bodies are the text once, the
text index is about half of it again, and the rows, five indexes, and the
kept table are a twentieth. Nothing here holds the text a second time.

**A bulk write holds the target's rate at every size, and one large
transaction takes about a second.** Writing the store at 1,000 messages to a
transaction gives several hundred to more than a thousand messages a second
and 4 to 12 MB of text a second, and the last tenth of each store is written
at a rate within the spread of the others. The text index is most of the
cost: without it the rate is two to five times higher. One transaction of
1,000 messages takes 0.7 to 1.5 seconds, one of 100 takes 0.13 to 0.3
seconds, and one of 10 takes 20 to 57 ms. One message alone takes 4 to 14
ms, of which the sync is about 4.

**A body of 1 MiB is written in 34 to 141 ms and read back in a fraction of
one.**

## What they do not show

The 95th percentiles of the small reads moved by an order of magnitude from
run to run with the machine's load, so none is a figure for a target. The
time to open the file and read a window varied more than any other figure
and is not a floor for a wake, which has to start in a fresh process with a
cold file cache. The largest store was written and read under the lowest
load of the five, and its write figures are the best of the five for that
reason and not for its size.
