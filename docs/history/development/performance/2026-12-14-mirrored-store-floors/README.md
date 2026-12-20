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
it, so it runs last. [run.sh](run.sh) runs the three for one size. It is
the script that was used, with its paths made arguments and with a stop at
a mode that fails, and no mode failed in these runs. The files
`results-*.jsonl` hold every line the program printed, and after each mode
one line that the script adds, `mode.seconds`, with the mode's wall time
and the machine's load averages when it ended. The tables below are those
lines as [render.py](render.py) prints them:

```text
run.sh mail-floors DIR 1000 7300 > results-1000.jsonl
run.sh mail-floors DIR 10000 7300 > results-10000.jsonl
run.sh mail-floors DIR 100000 7300 > results-100000.jsonl
run.sh mail-floors DIR 215000 7300 > results-215000.jsonl
run.sh mail-floors DIR 1000000 10000 > results-1000000.jsonl
python3 render.py results-*.jsonl
```

The last argument is the mean length of a body in bytes: 7,300 for the
stores of 1,000 to 215,000 messages and 10,000 for the store of 1,000,000,
as the workload states.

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
  copy of the text. It has `secure-delete` set and does not use
  `contentless_delete`, as SEARCH-18 requires.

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
  throughout. The one-minute load average after each run was between 19
  and 41, and the last table gives all three averages for each. The times
  are therefore higher than an idle run gives, and a comparison between two
  rows of one table is worth more than either figure. The three smallest
  stores were first run under load averages above 100. Those runs were
  discarded and the three run again, so the five columns come from two
  sittings on one day. Every write ends in a sync that reaches stable media
  (`fullfsync`), which takes about 4 ms on this machine and is most of
  each small write.
- The `write` mode adds about 56,000 messages as it runs, in the order of
  the write table's rows: 300 for the single message, 26,400 for the rates
  by transaction size, 24,000 for the three rows that compare what is kept,
  and 5,000 for the transactions of 1,000 records. Every line it prints
  carries the size the store had when the mode started. The rates in the
  column for 1,000 messages are therefore those of a store that grows to
  57,000 while they are taken, and those in the column for 10,000 of one
  that grows to 66,000.
- The messages the `write` mode adds come from a second generator, which
  numbers its conversations and its rare tokens from one, and reaches
  about 49,000 conversations. A message it adds therefore joins a stored
  conversation wherever the store holds one of its number, so its kept row
  is changed and not created: every added message from 100,000 messages
  up, and about the first sixth and the first fiftieth of them in the
  stores of 10,000 and of 1,000. The token at the end of its body is one that a
  stored message holds. The reads run before the `write` mode and see
  neither.
- The first of the three changes to a row found by its key changes the
  subject in the row and not in the text index, as a store with no text
  index does. In the smaller stores a later change can pick the same row
  and remove its entries by a subject that was never indexed, so the text
  index is not a correct index of the store once the `write` mode has run.
  Nothing reads it afterwards.
- The program generates 100 queries from the words of stored subjects. It
  runs the first once untimed and times the other 99. The counts of matching
  rows beside those searches are those of the first 20 of the 100. In the
  table of searches for any word they are those of the first 10 of the 20,
  and the program compares the scores of the two rows of a pair for those
  10.
- Where fewer rows match than the 1,000 or the 10,000 newest that a row of
  the search table names, every match is scored.
- A store of 1,000 messages is written in one transaction, so it has no
  tenths.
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
| The 50 newest messages, by the index on the time | 0.013 / 0.025 | 0.011 / 0.012 | 0.017 / 0.030 | 0.013 / 0.024 | 0.013 / 0.034 |
| The same with each message's body | 0.065 / 0.147 | 0.076 / 0.142 | 0.069 / 0.144 | 0.063 / 0.172 | 0.094 / 0.186 |
| The 50 newest messages of one sender, by one index on sender and time | 0.012 / 0.020 (122 hold the key) | 0.013 / 0.019 (1,164 hold the key) | 0.015 / 0.020 (11,530 hold the key) | 0.013 / 0.026 (25,008 hold the key) | 0.014 / 0.015 (116,301 hold the key) |
| The same by an index on the sender alone, then a sort | 0.099 | 1.141 | 14.7 | 27.2 | 288 |
| One conversation with its bodies | 0.006 / 0.012 | 0.007 / 0.022 | 0.011 / 0.024 | 0.008 / 0.015 | 0.023 / 0.425 |
| One message by its key | 0.002 / 0.003 | 0.003 / 0.010 | 0.005 / 0.008 | 0.004 / 0.010 | 0.007 / 0.063 |
| The newest message of each of the 50 newest conversations, by walking the time index and probing the conversation index | 0.018 / 0.020 | 0.018 / 0.022 | 0.024 / 0.031 | 0.019 / 0.085 | 0.025 / 0.049 |
| The same from a kept table of conversations with an index on the newest time | 0.016 / 0.037 | 0.015 / 0.018 | 0.020 / 0.025 | 0.016 / 0.049 | 0.022 / 0.066 |
| The same by grouping every row | 0.207 | 0.822 | 8.876 | 16.4 | 90.8 |
| Opening the file on a new connection and reading the 50 newest messages | 0.626 / 6.410 | 4.764 / 37.1 | 0.492 / 6.190 | 1.192 / 9.672 | 0.728 / 46.4 |

### Text search

Milliseconds for a 50-row window, or for 1,000 rows where the row says so,
as median / 95th percentile where 300 samples were taken, with the rows that
match. A row of this table matches when it holds every word of the query,
which is the default of a search.

| Search, by messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| One token that one message holds, ranked | 0.017 / 0.049 | 0.023 / 0.053 | 0.042 / 0.065 | 0.029 / 0.056 | 0.054 / 0.149 |
| The first three words of a stored subject, ranked | 0.166 (median 11 match, most 651) | 0.775 (median 166 match, most 9,900) | 6.511 (median 1,109 match, most 99,077) | 15.0 (median 12,440 match, most 205,771) | 85.9 (median 14,910 match, most 527,974) |
| The same, the first 50 matches unranked | 0.041 | 0.095 | 0.233 | 0.326 | 0.398 |
| Three of the most frequent words, ranked | 2.765 (867 match) | 23.1 (8,532 match) | 263 (85,713 match) | 614 (184,152 match) | 5,875 (888,665 match) |
| The same, the first 50 matches unranked | 0.025 | 0.036 | 0.164 | 0.067 | 0.092 |
| A prefix that 1,000 tokens begin with, ranked | 0.615 | 0.663 | 0.763 | 0.728 | 0.873 |
| The first three words of a stored subject, the 1,000 best rows | 0.133 | 0.977 | 9.438 | 34.1 | 138 |
| Three of the most frequent words, the 1,000 best rows | 2.908 | 23.6 | 269 | 650 | 6,387 |
| Three of the most frequent words, the best 50 of the newest 1,000 matches | 2.308 | 2.915 | 9.807 | 19.0 | 148 |
| The same, of the newest 10,000 matches | 2.394 | 19.5 | 63.9 | 41.0 | 216 |

### A search for any of its words

Milliseconds for the scores of the best rows among those that hold any word
of the query, as the median of 20 queries, or of three runs of the one query
for the frequent words. The second row of each pair reads the whole list of
a word only where the word can change the best rows, and gives the same
scores as the first.

| Search, by messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| The first three words of a stored subject, the 50 best rows, every match scored | 0.865 (median 998 match) | 11.1 (median 9,978 match) | 262 (median 99,827 match) | 305 (median 214,883 match) | 2,302 (median 982,893 match) |
| The same, the lists of frequent words skipped | 0.820 (1.9 of 3 lists read whole) | 3.298 (1.4 of 3 lists read whole) | 41.7 (1.2 of 3 lists read whole) | 85.0 (1.2 of 3 lists read whole) | 201 (1.1 of 3 lists read whole) |
| The first three words of a stored subject, the 1,000 best rows, every match scored | 1.598 (median 998 match) | 12.9 (median 9,978 match) | 146 (median 99,827 match) | 290 (median 214,883 match) | 2,585 (median 982,893 match) |
| The same, the lists of frequent words skipped | 2.997 (2.9 of 3 lists read whole) | 10.5 (2.0 of 3 lists read whole) | 45.6 (1.4 of 3 lists read whole) | 80.6 (1.4 of 3 lists read whole) | 199 (1.1 of 3 lists read whole) |
| Three of the most frequent words, the 50 best rows, every match scored | 2.552 | 26.4 | 300 | 656 | 4,953 |
| The same, the lists of frequent words skipped | 2.822 (1.0 of 3 lists read whole) | 34.0 (1.0 of 3 lists read whole) | 303 (1.0 of 3 lists read whole) | 646 (1.0 of 3 lists read whole) | 5,185 (1.0 of 3 lists read whole) |

### Writes

Each transaction ends with one sync that reaches stable media (`fullfsync`).
A rate is the median of four rounds. A round takes each transaction size
once, one after another, and the four rounds follow one another. The three
lines that compare what is kept are taken the same way in four rounds of
their own. The lines that are compared are therefore spread over the same
minutes, and the result files hold every round with its number.

| Write, by messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| One message with its body, its text index entries, and its conversation's kept row, in milliseconds | 7.974 / 20.9 | 12.5 / 36.0 | 6.686 / 27.9 | 12.4 / 99.7 | 8.944 / 34.0 |
| One field of a row found by its key, in milliseconds | 6.909 / 15.0 | 10.2 / 22.3 | 7.808 / 16.8 | 13.8 / 35.2 | 8.686 / 18.0 |
| The same where the field is in the text index, removing and writing that field's entries | 7.408 / 13.3 | 11.1 / 20.8 | 7.961 / 14.2 | 14.1 / 32.6 | 10.0 / 17.8 |
| The same, removing and writing the entries of every field of the row | 19.3 / 58.1 | 29.4 / 127 | 41.3 / 167 | 50.3 / 286 | 76.0 / 357 |
| One transaction of 1,000 records found or not found by key, 500 changed and 500 created, in milliseconds | 316 | 373 | 387 | 883 | 907 |
| One message whose body is 1 MiB, in milliseconds | 55.1 | 60.1 | 70.8 | 99.0 | 103 |
| Reading that body back, in milliseconds | 0.159 | 0.240 | 0.216 | 0.224 | 0.217 |
| 1 message per transaction: messages a second | 83.5 | 110 | 118 | 52.5 | 83.0 |
| 1 message per transaction: MB of text a second | 0.772 | 0.962 | 1.018 | 0.477 | 0.817 |
| 1 message per transaction: milliseconds per transaction | 12.0 | 9.040 | 8.504 | 19.0 | 12.5 |
| 10 messages per transaction: messages a second | 440 | 390 | 574 | 175 | 374 |
| 10 messages per transaction: MB of text a second | 3.324 | 3.135 | 4.304 | 1.337 | 3.912 |
| 10 messages per transaction: milliseconds per transaction | 22.7 | 26.4 | 17.4 | 58.2 | 26.8 |
| 100 messages per transaction: messages a second | 1,133 | 790 | 1,225 | 325 | 532 |
| 100 messages per transaction: MB of text a second | 8.564 | 6.093 | 9.520 | 2.452 | 5.611 |
| 100 messages per transaction: milliseconds per transaction | 88.5 | 127 | 82.7 | 309 | 188 |
| 1,000 messages per transaction: messages a second | 1,442 | 2,032 | 2,214 | 508 | 663 |
| 1,000 messages per transaction: MB of text a second | 11.0 | 15.7 | 17.3 | 3.955 | 6.897 |
| 1,000 messages per transaction: milliseconds per transaction | 694 | 492 | 452 | 2,030 | 1,566 |
| 100 per transaction, everything kept: messages a second | 676 | 1,077 | 1,206 | 543 | 563 |
| 100 per transaction, no kept table of conversations | 1,004 | 1,164 | 1,164 | 447 | 615 |
| 100 per transaction, no text index | 2,396 | 2,781 | 2,502 | 1,200 | 2,210 |

### Writing the store

The store is written 1,000 messages to a transaction. A rate is the messages
or the megabytes of text divided by the time inside the transactions.

| Writing the store, by messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Messages a second, whole store | 903 | 2,235 | 1,807 | 639 | 494 |
| MB of text a second, whole store | 7.150 | 17.1 | 13.8 | 4.889 | 5.113 |
| Messages a second, first tenth |  | 2,243 | 1,906 | 918 | 624 |
| Messages a second, last tenth |  | 1,249 | 1,434 | 1,182 | 619 |
| Messages a second, slowest tenth |  | 1,249 | 1,371 | 376 | 350 |

### Disk and memory

| By messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Text held, MB | 8 | 77 | 765 | 1,644 | 10,340 |
| File, MB | 14 | 124 | 1,224 | 2,624 | 16,066 |
| File as a multiple of the text | 1.74 | 1.62 | 1.60 | 1.60 | 1.55 |
| of which the bodies | 1.05 | 1.05 | 1.05 | 1.05 | 1.04 |
| of which the text index | 0.55 | 0.49 | 0.48 | 0.47 | 0.46 |
| of which the rows, their five indexes, and the kept table | 0.07 | 0.07 | 0.07 | 0.07 | 0.05 |
| Resident memory of the reading process after the windows and lookups, MB | 7 | 12 | 50 | 88 | 88 |
| after grouping every row, MB | 7 | 12 | 51 | 88 | 88 |
| after the searches, MB | 19 | 43 | 902 | 1,115 | 850 |

### The runs

| By messages stored | 1,000 | 10,000 | 100,000 | 215,000 | 1,000,000 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Seconds for `fill`, and the machine's load averages after it | 2, 32.14 24.98 27.41 | 4, 24.49 24.18 26.90 | 57, 27.69 25.78 27.11 | 340, 35.32 60.13 91.63 | 2112, 21.81 26.42 31.67 |
| Seconds for `read`, and the machine's load averages after it | 1, 32.14 24.98 27.41 | 7, 26.19 24.54 26.99 | 28, 41.36 29.40 28.39 | 52, 31.14 55.21 88.01 | 465, 24.21 24.24 28.35 |
| Seconds for `write`, and the machine's load averages after it | 72, 23.32 23.94 26.83 | 86, 24.17 24.54 26.77 | 74, 26.40 27.45 27.73 | 187, 31.04 44.19 76.80 | 152, 18.70 21.81 26.68 |
## What the figures show

**A read by an index does not grow with the store.** The 50 newest messages,
the 50 newest of one sender, one conversation, one message by its key, and
the newest message of each of the 50 newest conversations take the same time
at 1,000 messages and at 1,000,000, to within the noise of a loaded machine.
Reading 50 bodies with a window costs four to seven times the window alone
at every size.

**A window over the rows of one key needs one index on the key and the
order.** With an index on the key alone, the rows that hold the key are read
and sorted, and the time grows with them: it is about twenty thousand times
the indexed window where 116,301 rows hold the key.

**The newest row of each group needs no stored state.** Walking the index on
the time and keeping each row that a probe of the index on conversation and
time shows to be its conversation's newest reads in the same time as a kept
table of conversations, at every size. The kept table costs a write in each
insert. The last three rows of the write table put that between nothing and
a third of the rate, and at two sizes the rate with the kept table was the
higher, so the machine's load moved both rows by as much. Grouping every
row grows with the store. In this data a conversation's newest messages are
few. A store in which one group holds thousands of the newest rows makes
the walk longer, and the kept table does not have that case.

**A ranked text search costs what it matches, and not what it returns.** A
search for one rare token is flat. A search for the first three words of a
subject grows with the messages that hold them, and a search for three
frequent words, which most messages hold here, takes seconds at 1,000,000.
The first 50 matches of the same queries, unranked, are read in under half
a millisecond at every size. A prefix that 1,000 tokens begin with is flat.
Asking for the 1,000 best rows in place of the 50 best costs the same for
the frequent words and up to a little over twice as much for the words of a
subject, because every match is scored for either.

**A search for any of its words can skip the lists of its frequent words,
and gains nothing where every word is frequent.** The second row of each
pair in that table scores the rows that hold the query's rarest word, and
adds the list of a more frequent word only while that word's largest
possible score could change the best rows. It gives the same scores as
scoring every match. For the 50 best rows of a query made of a subject's
words it takes a third to a twelfth of the time from 10,000 messages on,
and for the 1,000 best rows a third to a thirteenth from 100,000 on. At
1,000 messages, where the 1,000 best rows are every row, it is the slower
of the two. For three frequent words the rarest word's list is already most
of the store, and the two rows take the same time. The skipping search
still grows with the store, from under 1 ms to 200 ms, because it reads the
rarest word's list and FTS5 counts the rows that hold each word by reading
that word's list.

**Scoring only the newest matches bounds the scoring and not the count.**
The best 50 of the newest 1,000 matches of three frequent words take a
fortieth of the time of ranking every match at 1,000,000 messages. The time
still grows with the store, from 2 ms to 148 ms, for the reason above: FTS5
reads each word's whole list to count its rows before it scores the first
one. A search whose cost is to be flat needs those counts kept.

**The resident memory of a process that searches is several times what
SQLite holds.** The page cache is capped at 64 MiB. After the windows and
lookups the process's resident memory is 7, 12, 50, 88, and 88 MB at the
five sizes, which is the part of the cache it has filled and little else. A
pass that groups every row adds nothing, because SQLite streams it through
the same cache. After the searches the process's resident memory is 850 MB
to 1.1 GB from 100,000 messages on. That is not memory the searches hold.
The read mode was run once more at 100,000 messages with [one probe
added](memory-probe/probe.patch) and with `FLOORS_MEMORY=1` set, which turns
the probe on. The probe prints SQLite's own count of the bytes it holds
after each figure, and [its output](memory-probe/output.txt) is in this
directory. A figure the program takes at two bounds is printed twice there,
first for the smaller: the newest 1,000 and then the newest 10,000 matches,
and the 50 best and then the 1,000 best rows. The count is 47 MB after the
search for one token, where the page cache is not yet full, and 81 MB after
every search from the first ranked one on, of which 64 MiB is the page
cache. Its highest value during any ranked search is 115 MB, while the
resident memory rises by up to 200 MB at each ranked search of many matches
and never falls. The program itself keeps the scores of one query and
nothing more, so the rest is pages that have been freed and that the
system's allocator has not returned. A server whose memory is read from
outside the process is charged for them.

**The file is about 1.6 times the text.** The bodies are the text once, the
text index is about half of it again, and the rows, five indexes, and the
kept table are a twentieth. Nothing here holds the text a second time.

**A bulk write holds the target's rate at every size, and its rate varies
between the tenths of one store with no trend.** Writing the store at 1,000
messages to a transaction gives 494 to 2,235 messages a second and 4.9 to
17.1 MB of text a second. Within the largest store, the first tenth, which
is its first 100,000 messages, was written at 624 messages a second and the
last tenth at 619. The tenths of one store differ by up to a factor of three
with no trend from first to last: the last tenth was written at 0.56, 0.75,
1.29, and 0.99 of the rate of the first, in the order of the sizes from
10,000 up, and a tenth of the smallest of those is one transaction. The text
index merges its segments at intervals, and the machine's load changed
during the longer runs. The rates of the five stores differ by more than
that, and the record cannot say how much of the difference is the size. The
store of 100,000 messages was written at 1,807 messages a second in one
sitting, and the first 100,000 messages of the largest store at 624 in the
other, with bodies a third longer, so most of the difference is there before
the two stores differ in size. The load and the length of a body differ
between the columns as well. The text index is most of the cost of a write:
without it the rate is two to four times higher. One transaction of 1,000
messages takes 0.45 to 2.0 seconds, one of 100 takes 83 to 309 ms, and one
of 10 takes 17 to 58 ms. One message alone takes 7 to 13 ms in the first row
of the write table and 9 to 19 ms a transaction in the rounds, of which the
sync is about 4.

**A change to a row found by its key costs one small write, and a change to
one searched field costs the row's whole text.** Changing one field of a
row found by a unique index takes 7 to 14 ms, as one message does. Where
the field is in the text index, the specification removes the row's entries
with each field's text as it was and writes them again (SEARCH-16), which
is the third row of that group: the body is tokenized twice to change a
subject, and it takes 2.6 to 7.6 times as long as the second row. The index
has secure deletion on, as the specification requires, so each removal
rewrites the lists it touches. The second row removes and writes the
entries of the changed field alone, in the same time as a change to a field
that is not searched, to within 15%. FTS5 accepts that, and a search still
finds the row by its other fields. FTS5's own record of the row's length
then holds the changed field alone, so the form is open only to a design
that keeps each field's length outside FTS5, and no requirement asks for
it. One transaction that finds 1,000 records by key, changes 500, and
creates 500 takes 0.3 to 0.9 seconds.

**A body of 1 MiB is written in 55 to 103 ms and read back in 0.16 to
0.24 ms.**

## What they do not show

The 95th percentiles of the small reads moved by several times from run to
run with the machine's load, so none is a figure for a target. The time to
open the file and read a window varied more than any other figure and is
not a floor for a wake, which has to start in a fresh process with a cold
file cache. The stores of 215,000 and 1,000,000 messages were written and
read under a higher or a longer load than the three smaller ones, so a
difference between those two groups of columns in the write tables is the
load's and not the size's. The searches are FTS5's own ranking and not the
specification's score, which differs in how it weighs a word that most rows
hold, so the search figures bound the cost of reading and scoring the
lists and say nothing about which rows either ranking puts first.

The directory `discarded/` holds the output of the three runs that were
set aside, for the record of what the load did to them.
