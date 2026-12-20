---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M0 Controls, floors, and the reference machine

Milestone 0 of [the implementation plan](README.md). It builds no engine. It
records what today's runtime does under the target conditions, what each
operation costs when written by hand, and on what hardware the durable
targets are judged. Every later figure is printed beside these.

Specification:
[Targets and measurement](../../../specs/compiled-row-runtime/01-targets-and-measurement.md).

## Why this comes first

A target that is already missed by a hand-written loop needs a different
design, and it is cheaper to learn that before the engine exists. A
comparison against today's runtime is only meaningful when both sides end at
the same point and run under the same conditions, and today's benchmarks do
not all end where the targets end.

## Work packages

Packages 0.1 to 0.4 and 0.6 own different files and run at the same time.
0.5 needs 0.1, 0.2, 0.3, and 0.6, because the controls are taken on the
reference machine. 0.7 needs 0.4, whose workspace holds its crate, and
0.6. 0.8 needs all of them.

### M0.1 The harness runs under the target conditions

- [ ] **Goal.** [The multi-runtime harness](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/patterns/integration/multi-runtime-harness.ts)
      can run a scenario with an injected 50 ms round trip on the socket
      between each client and the server (or 0 ms for a loopback row,
      TGT-15), the space's access-control list
      enforced, a file-backed store, and a parked start.
- **Read first.** Targets and measurement: "End-to-end targets" and its
  conditions, TGT-3, TGT-4, TGT-15.
- **Files owned.** The harness, and a new delay proxy beside it.
- **Tests.** T-TGT-4: an empty round trip through the proxy takes 50 ms
  (and 0 ms in loopback mode) within a stated tolerance. A scenario that
  starts parked shows no open database file for the space before the first
  request.
- **Out of scope.** Changing what today's runtime does.
- **Done when.** One existing integration scenario passes with all four
  conditions on.

### M0.2 Each control ends where its target ends

- [ ] **Goal.** For each end-to-end target that today's runtime has a
      counterpart for (listing any row with no counterpart and its reason,
      TGT-15), there is a scenario on today's runtime that starts at the
      row's declared start event and ends at its declared end event
      (TGT-2).
      [The vote-burst benchmark](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/patterns/integration/lunch-poll-vote-burst.bench.ts)
      is the starting point for the vote and is not itself the control: it
      drives worker clients with no browser and ends when the vote rows
      arrive. The control runs ten voters and ten options with server
      execution on, each viewer in its own browser, and its timer stops
      when the last browser's rendered page shows the correct winner.
- **Read first.** TGT-2, TGT-3, TGT-6, TGT-17, the "Workloads" table.
- **Files owned.** The benchmark files under `patterns/integration/` for
  Lunch Poll, FabriChat, Home, and Topics.
- **Tests.** Each scenario asserts the displayed result, read from the
  rendered page, and fails if the display is wrong when its timer stops.
  T-TGT-8: each viewer is a distinct browser, each server is a distinct
  process, and a burst's events are in flight together, by the timestamps
  the transport records. T-TGT-7: a scenario yields
  at least 300 samples before a 95th percentile is printed for it.
- **Out of scope.** Fixing the product. A scenario that cannot run under the
  conditions is reported with its failure.
- **Done when.** Every row of the end-to-end table runs to its declared
  endpoint under its stated M0.1 conditions, or is listed with the reason
  today's runtime has no counterpart.

### M0.3 Server controls

- [ ] **Goal.** For each row of the server tables, the counterpart operation
      on today's runtime is benchmarked in one process with no client, or
      the row is listed as having no counterpart with the reason.
- **Read first.** "Server targets", TGT-5, TGT-16.
- **Files owned.** A new benchmark directory for server controls.
- **Tests.** Each benchmark reports latency and the counts today's runtime
  can report, at 100, 1,000, and 10,000 rows of unrelated history.
- **Done when.** Every row has a benchmark or a recorded reason.

### M0.4 The Rust workspace and its checks

- [ ] **Goal.** `runtime/core/` is a Cargo workspace with a pinned toolchain
      and one empty crate. Continuous integration builds it natively and as
      WebAssembly and runs `cargo fmt --check`, `cargo clippy` with warnings
      as errors, and `cargo test`.
- **Read first.**
  [Core execution](../../../specs/compiled-row-runtime/04-core-execution.md),
  the sections on the source tree and the two builds.
  `docs/development/DEPENDENCIES.md` and
  `docs/development/automated-gates.md`.
- **Files owned.** `runtime/core/`, and the continuous-integration workflow
  entries for it.
- **Tests.** A deliberately misformatted file and a clippy warning each fail
  the workflow.
- **Out of scope.** Any engine code.
- **Rules.** The WebAssembly build's size, compressed and not, is reported on
  every pull request from this package on, with the difference from the base
  commit's sizes, and fails nothing (CORE-17). The build is made twice and the
  two are compared byte for byte (CORE-18). The ceiling is set in
  [M8](m8-client.md).
- **Done when.** A pull request that touches only `runtime/core/` runs the
  Rust checks and no more of the existing lanes than its change requires.

### M0.5 Controls measured

- [ ] **Goal.** Today's runtime's figure for every end-to-end target and
      every server operation with a counterpart is taken at one commit,
      with median, 95th percentile, and sample counts, by benchmarks that
      run from one command. M0.8's results script, which is written
      after this package, calls that command.
- **Read first.** TGT-1, TGT-6, TGT-8, TGT-11, TGT-12, TGT-37.
- **Role.** Measurer.
- **Rules.** This package writes no record of its own. A figure is held in
  one record (TGT-37), and for the controls that record is M0.8's.
- **Done when.** Every control runs from one command under the stated
  conditions, and the measurer has written, for each figure, what it
  exercises and what it leaves out, in the form TGT-37 gives a record.

### M0.6 The reference machine

- [ ] **Goal.** One server machine is named. Its sync call is identified,
      and a test confirms that the call reaches stable media.
- **Read first.** "Reference hardware", TGT-10, T-TGT-5.
- **Files owned.** A document under `docs/development/` that names the
  machine and gives the procedure, and the test.
- **Tests.** T-TGT-5, as two checks. The device-level check traces the
  storage device while the store's sync call runs, and passes when each
  call sends the device a command to flush its write cache: `F_FULLFSYNC`
  on macOS, and a flush or a forced-unit-access write seen in the block
  layer's trace on Linux. The power-loss check runs a writer that appends
  numbered records, syncs after each, and reports each number to a second
  machine only after the sync returns. Power to the machine is cut at a
  random moment by a switched outlet, 20 times. After each restart every
  number the second machine received is in the file. Where power cannot
  be cut, as on a hosted machine, the document says so, the device-level
  check stands alone, and the record states that the power-loss check was
  not run.
- **Rules.** The machine is the host the controls of this milestone run
  on. The document records its processor, memory, storage, operating
  system, and the measured time of its sync call.
- **Done when.** The document names the machine, and the test passes on
  it.

### M0.7 Floors

- [ ] **Goal.** A crate in the workspace holds, for each read and write
      target, the same operation written by hand with no engine: an indexed
      query in SQLite, a pass over column arrays in memory, and one
      transaction with one sync. Each runs in the native build and, for what
      a browser does, in the WebAssembly build.
- **Read first.** "Floors", TGT-18 to TGT-20, and both "What the budgets
  leave" sections, whose arithmetic the floors test.
- **Files owned.** `runtime/core/floors/`.
- **Floors to write.**

  | Floor | The operation, written by hand |
  | --- | --- |
  | F1 | A 50-row window of 10,000 rows by an index, in SQLite and in memory |
  | F2 | A filter and a window as one pass over columns, over 200 rows and over 1,000 |
  | F3 | A two-hop walk over 2,000 rows by array index, within one set of arrays and across two |
  | F4 | A check of 1,000 label identifiers against a memo table |
  | F5 | One event: a function that reads one row, looks up one pair of labels in the memo table, writes one row, and adjusts one tally |
  | F6 | One transaction that writes one row and one log record, with one sync |
  | F7 | One transaction that writes 100 rows and one log record, with one sync (also taken at 51 rows for a caught-up export relation and its watermark row) |
  | F8 | Two transactions in two database files, each with one sync, the second started when the first is durable |
  | F9 | Opening a database file and reading the pages for one indexed lookup, for 1 file, for 3 files in parallel, for 20 files in parallel, and for 100 files in parallel |
  | F10 | Loading 10,000 rows from SQLite into column arrays |
  | F11 | Comparing two stored positions |
  | F12 | Reading 50 entries by key range from an index of 10,000 entries and applying them to a 50-row window |
  | F13 | One keyed lookup in each of 100 sets of arrays, on parallel threads, with a check of each row's label identifier against a memo table |
  | F14 | Minting 1,000 identifiers |
  | F15 | Applying 50 row deltas to a list of elements in a browser |
  | F16 | An empty request and response over the injected 50 ms round trip, between a browser and a server and between two server processes |
  | F17 | Drawing a first screen in a browser from one response: creating the elements of a template and filling them with 50 rows |
  | F18 | A text search for three words in an FTS5 table that holds 100,000 rows of about 200 words each in 10 classes the viewer reads, of which 10,000 match, and as many rows again in 10 classes it does not read, with the tokenizer registered, tokens qualified by class, the scores computed in Rust, and 20 kept by a heap |
  | F19 | The 20 nearest of 50,000 vectors of 768 dimensions in 10 classes the viewer reads, with 50,000 more in 10 classes it does not read, held in column arrays in memory per class, with the arithmetic of SEARCH-23 |
  | F20 | The same 100,000 vectors in a `vec0` table of sqlite-vec with one partition per class, the viewer's 10 read, with each candidate's distance computed again in Rust |
  | F21 | One transaction that writes one row, its 200 words to an FTS5 table, and its vector to a `vec0` table, with one sync |
  | F22 | Replacing the 200 words of one row of F18's table in FTS5, by its `delete` command given the row's number and the text as it was indexed, which is the old words after the header of the class the row was in (SEARCH-15, SEARCH-16), with `secure-delete` set and with its class's statistics, in one transaction and with no sync |
  | F23 | The same 100,000 vectors as values in an ordinary table led by class, the viewer's 50,000 read from the file and scanned in Rust with the arithmetic of SEARCH-23 |
  | F24 | Delivering 50 plans: reading 50 verified plans of the workload's median size from SQLite by hash, sending them in one response, and decoding and checking each in a browser |
  | F25 | Comparing two stored shapes of 20 fields each, field by field, by name, type, and the two marks of DATA-34 |
  | F26 | One edit to a text of 100,000 characters held in SQLite, in a transaction of its own without a sync: writing the changed text and one record of the edit, and moving the anchors after the edit's offset among 400, found through an index on text and offset |
  | F29 | Inserting two anchors into a table of 400 with an index on text and offset, in a transaction of its own without a sync |
  | F27 | Applying one remote change to a CodeMirror document of 100,000 characters in a browser, with 200 highlighted ranges, to the next frame |
  | F28 | Relaying one message of 100 bytes from one socket to four others in one server process, and drawing one caret in a CodeMirror document in the receiving browser |
  | F30 | A 50-row window of the rows of the "A mirrored store" workload, of about 200 bytes each without their bodies, newest first, by an index on their time, in SQLite. It is taken at each of the workload's five sizes, as F31 to F37 are, and each of them reads or writes the store that the workload's generator writes at that size. |
  | F31 | A 50-row window, newest first, of the rows of the most frequent sender, who holds about one row in nine, by one index on the sender and the time |
  | F32 | The newest row of each of the 50 most recent conversations, where about seven rows in eight start a conversation: a walk of the index on the time, newest first, that keeps a row when a probe of the index on conversation and time finds no later row of its conversation |
  | F33 | A 50-row window, ranked, of a search for three words in an FTS5 table that holds no copy of the text, over the store's subjects, bodies, and senders, where the rows ranked are the rows SEARCH-46 scores for the query's `match`: every match, or a bounded number of them where more match than its bound. And the same with the first 50 matches unranked |
  | F34 | One transaction that writes one row of F30's table, its body in a table of large values, and that text's entries in F33's table, with one sync. And one transaction that changes one field of a row it finds by a unique index, with one sync |
  | F35 | Transactions of 100 and of 1,000 of F34's rows, one after another, each with one sync, and each sent as one request on a local socket by a client process that waits for the response before it sends the next. It is reported as rows and bytes of text a second over the whole store, over its first tenth, and over its last tenth. |
  | F36 | Opening the file of F30 in a process that has not read it, and reading F30's window |
  | F37 | The resident memory of a process that holds F30's window, F31's window, and F32's window open and reads each again after each of 1,000 writes of F34, with a page cache of 64 MiB, less the resident memory of the same process on an empty file. And the size of the file as a multiple of the bytes of text it holds. Each is one figure at each size, read from outside the process, and not a series of samples. |
  | F38 | Verifying one ML-DSA-65 signature over a 256-byte message against an already-decoded public key in memory |
  | F39 | Checking one 16-byte keyed hash over a 128-byte frame and updating one row in a persistent 256-row column chunk in memory, with no SQLite call and no sync |
  | F40 | Swapping an atomic `Arc` snapshot head and running a two-rank diamond wave ($C \to \{B_1, B_2\} \to A$) across space worker threads, where each rank reads the upstream snapshot array in memory and updates one derived slot (also reporting its single-head atomic `Arc` swap alone) |
  | F41 | Computing both SHA-256 digests of CLIENT-65: `snapshot_digest` over five 32-byte bindings, five 64-byte canonical label records, and one 32-byte component provenance record, and `discloses_digest` over the five 32-byte values |
  | F42 | The arena and resident memory added by one per-viewer-class 50-row sorted window cursor and two-entry binding map over a shared 10,000-row column array in Rust, measured across 16 viewer classes as one figure (TGT-18) |
  | F43 | Dropping one session's 32-row persistent-chunk overlay root in memory, rebasing one remaining provisional text edit onto the durable string, and queueing revert deltas for four subscriber sockets |

- **The floor of each target.** Every row of the target tables has a floor
  or a sum of floors (TGT-18). The results script prints the sum beside
  the target and fails for a target row this table does not map.

  | Target | Its floor |
  | --- | --- |
  | Cold open of an existing Home or room | F16 + F9 + F1 in SQLite + F17 |
  | First-time Home creation | F16 + F14 + F7 + F17 |
  | Shared edit, second viewer | F16 + F5 + F6 + F15 |
  | Shared edit, local feedback | F5 in the WebAssembly build + F15 |
  | Shared edit, durable confirmation | F16 + F5 + F6 |
  | Shared edit, convergence | F16 + F5 + F6 + F15c. F15c is F15 taken in three browsers at once: one fan-out, timed to the last browser's completion, for each sample. The three browsers draw at the same time, so their work is not summed. The summed work is reported beside it. |
  | Reviewed action, durable confirmation | F16 + F38 + F41 + F5 + F8 |
  | Reviewed action, second viewer | F16 + F38 + F41 + F5 + F8 + F15 |
  | High-frequency burst edit, pending reflection | F16 + F39 + F5 + F15 (or F27 in place of F15 on the shared-note workload) |
  | High-frequency burst edit, pending reflection on loopback | F39 + F5 + F28 + F15 (or F27 in place of F15 on the shared-note workload) |
  | Unsealed burst edit, revert on a second viewer | Half of F16 + F43 + F15 |
  | One event | F5 |
  | One event through the durable commit | F5 + F6 |
  | One discrete signed event (non-reviewed) | F38 + F5 |
  | The same non-reviewed signed event, through the durable commit | F38 + F5 + F6 |
  | One reviewed gesture (`TrustedActionWrite`), through the space and directory commits | F38 + F41 + F5 + F8 |
  | One high-frequency micro-frame | F39 + F5 |
  | A batch seal of 32 micro-frames | F38 + F26 + F6 |
  | Revert of an unsealed micro-frame chain | F43 |
  | A burst of 100 concurrent events | 100 × F5 + F7 |
  | A two-hop join or walk over 2,000 rows | F3 within one set of arrays |
  | The CFC check of 800 reads and 200 writes | F4 |
  | A 50-row window of a maintained view | F1 in memory |
  | A board summary of about 200 rows | F2 over 200 rows |
  | A parked view that has not changed | F11 |
  | A parked view brought up to date with 50 changes | F12 |
  | A cold view read once over 1,000 rows | F2 over 1,000 rows |
  | Waking a space parked on disk | F9 for one file + F1 in SQLite |
  | Read a mounted wish or foreign instance export whose published revision has not changed | F11 |
  | A join across two spaces | F3 across two sets of arrays |
  | Hot one-hop derived view propagation in memory | F5 + F40's single-head atomic `Arc` swap |
  | Hot three-hop diamond propagation ($C \to \{B_1, B_2\} \to A$) | F40 |
  | Hot fan-out from one producer commit to 100 open consumer spaces | F13 |
  | Hot cross-space membership revocation propagation in memory | F4 + F40 |
  | A rule fired across spaces, through both commits | 2 × F5 + F8 |
  | Cold three-hop chain wake and incremental catch-up | F9 for 3 files in parallel + F12 + 2 × (F7 taken at 51 rows, for 50 distinct changed projected rows plus 1 watermark row on both $B$ and $A$) |
  | Cold three-hop chain read once | F9 for 3 files in parallel + F12 |
  | A summary from 100 spaces in parallel | F13 |
  | The same with all 100 spaces parked | F9 for 100 files |
  | A read from a mirror under a current lease | F1 in memory |
  | A write on a remote server, until a local view is updated and committed | Half of F16 between servers + F5 + F6 |
  | A read that reaches 1 to 20 remote spaces | F16 between servers + F13 over 20 |
  | The same with the remote spaces parked | F16 between servers + F9 for 20 files |
  | A commit that depends on remote state being current | F16 between servers + F5 + F6 |
  | A text search window over 100,000 rows, with no state kept for it | F18 |
  | The same window of a maintained text search, after a commit that changes a searched field | F22 + F18 |
  | A nearest window over 50,000 vectors in memory | F19 |
  | The same through the vector index | F20, or F23 where the vectors are an ordinary table (M4.10) |
  | One event that writes a searched field and its vector | F5 + F21 |
  | Cold open of a list of 1,000 messages of 10 plans | F16 + F9 + F1 in SQLite + F17 + F24 taken with 10 plans |
  | The same when the 50 messages are of 50 plans and the client holds none of them | F16 + F9 + F1 in SQLite + F17 + F24. The plans come in the same response, so no round trip is added. |
  | Read a 50-row window of a maintained board of 10,000 topics, each of a different plan | F1 in memory |
  | Wake that board from parked on disk, and return its first window | F9 for one file + F1 in SQLite |
  | One event that changes a topic's title, through the durable commit, with the board's order updated | F5 + F6 |
  | Adding a topic of a plan the space does not hold | F5 + F6 + F25 |
  | Shared edit of a topic of a plan the second viewer's client does not hold | F16 + F5 + F6 + F15 |
  | A person's own keystroke shown in their editor | F27, for a local change |
  | An edit, durable on the server, with the anchors after it moved | F26 + F6. F6 is the event's row, the log record, and the sync. |
  | One person's edit shown in another person's editor | F16 + F26 + F6 + F27 |
  | A comment added on a selection, shown to both with its highlight | F16 + F5 + F6 + F29 + F27. The comment writes one row and two anchors and changes no text. |
  | Cold open of the note to an editor that accepts typing | F16 + F9 + F1 in SQLite + F17 |
  | A caret shown in another person's editor | F16 + F28. Nothing is stored, so no commit is in the floor. |
  | Read a 50-row window of a collection in a stored order, at each size of the large store | F30 at that size |
  | Read a 50-row window of the rows that hold one value of a field | F31 at that size |
  | One event that creates a row, or that changes a row it finds by the value of a field, in the large store | F5 + F34 |
  | Wake the large store from parked on disk, and return its first window | F36 |
  | A 50-row window of a text search for three words, at each size of the large store | F33 at that size |
  | Read the newest row for each value of a field, as a 50-row window | F32 at that size |
  | A new row, until the frame that holds it is handed to a subscriber's socket | F5 + F34 + F30 |
  | A bulk write of rows with their text | F35 |
  | The memory the server holds for the large store, and the size of its files | F37 |
  | What one event of a bulk write carries, one text value, and a bound that a request reaches | None. Each is a bound on a size or a count, TGT-18 gives such a target no floor, and T-TGT-14 asserts each. |
  | Server memory per additional active viewer class on an open 10,000-row board | F42, asserted against the 64 KiB bound by T-TGT-15 |
  | Wire overhead of opening and continuation micro-frames, wire bytes of a key-indexed ML-DSA-65 signature, and zero foreground wakes of parked derived-export spaces | None. Each is a bound on a wire size or a count, TGT-18 gives such a target no floor, and T-TGT-15 asserts each. |

- **Search floors at many classes.** F18 is also taken with its readable
  rows in 1,000 classes of 100 rows each, and F19, F20, and F23 with their
  readable vectors in 1,000 classes of 50 vectors each. In each, the rows
  or vectors the viewer does not read are divided the same way. This is
  what many small contribution classes give. The record says whether FTS5
  with qualified tokens, sqlite-vec's partitions, and the ordinary table
  hold the search targets there. If sqlite-vec does not, the owner is told
  before M4.10 starts
  ([Search](../../../specs/compiled-row-runtime/15-search.md#open-questions)).

- **Tests.** Each floor asserts its own result against a naive computation.
- **Done when.** Each floor that is a time reports a median and a 95th
  percentile from at least 300 samples, F35 reports its rates, F37 reports
  its two figures, and every target row has its floor, or the reason it
  has none, in the table above.

### M0.8 The results script, and the M0 record

- [ ] **Goal.** One script runs every control and every floor at one commit
      and writes one table. The milestone's record is that table with its
      notes, and it is the one record that holds M0's figures (TGT-37).
- **Read first.** TGT-11, TGT-12, TGT-37, T-TGT-1.
- **Files owned.** The results script and its output format, and the
  marker script: it lists every `RULING-PENDING(...)` marker in the new
  runtime's source with its file and line, and fails on a marker whose
  identifier no parked or open row of "Rulings needed" cites, and on a
  built requirement of such a row that has no marker.
- **Tests.** T-TGT-1: the script fails if a target row lacks a floor or
  its sum of floors from M0.7's table (or the named asserting test where
  TGT-18 gives a size, wire, or count bound no floor), lacks a control or a
  recorded reason today's runtime has no counterpart (TGT-15, TGT-16), or
  lacks its counts. A row for today's runtime carries the counts that
  runtime can report, and names each count it cannot. The marker script
  has tests of its own over a fixture tree and a fixture table of rows: it
  passes when every marker names a requirement an unruled row cites and
  every built requirement of such a row is marked; it fails, naming the
  file and line, on a marker with an unknown identifier, on one whose row
  the owner has ruled, and on a malformed marker; and it fails, naming the
  requirement, when a built requirement of an unruled row has no marker.
- **Done when.** The record is under
  `docs/history/development/performance/`, is listed in
  `docs/history/INDEX.md`, and says for each figure what it exercises and
  what it leaves out.

## Gate

- Every end-to-end target and every server target has a control under the
  stated conditions, or a recorded reason today's runtime has no counterpart
  (TGT-15, TGT-16).
- Every read, write, memory, rate, and disk-size target has a floor or a
  stated sum of floors by M0.7's table, and every size, wire, or count bound
  that TGT-18 gives no floor names the test that asserts it (T-TGT-1).
- The reference machine is chosen and its sync is verified.
- The owner has read the floors against the targets. A target whose floor
  already misses it is changed in the specification, or the design that
  depends on it is changed, before M1 starts.
