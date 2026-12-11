# M0 Controls, floors, and the reference machine

Milestone 0 of [the implementation plan](README.md). It builds no engine. It
records what today's runtime does under the target conditions, what each
operation costs when written by hand, and on what hardware the durable
targets are judged. Every later figure is printed beside these.

Specification:
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md).

## Why this comes first

A target that is already missed by a hand-written loop needs a different
design, and it is cheaper to learn that before the engine exists. A
comparison against today's runtime is only meaningful when both sides end at
the same point and run under the same conditions, and today's benchmarks do
not all end where the targets end.

## Work packages

Packages 0.1 to 0.4 and 0.6 own different files and run at the same time.
0.5 needs 0.1, 0.2, and 0.3. 0.7 needs 0.6. 0.8 needs all of them.

### M0.1 The harness runs under the target conditions

- [ ] **Goal.** [The multi-runtime harness](../../../patterns/integration/multi-runtime-harness.ts)
      can run a scenario with an injected 50 ms round trip on the socket
      between each client and the server, the space's access-control list
      enforced, a file-backed store, and a parked start.
- **Read first.** Targets and measurement: "End-to-end targets" and its
  conditions, TGT-3, TGT-4, TGT-15.
- **Files owned.** The harness, and a new delay proxy beside it.
- **Tests.** T-TGT-4: an empty round trip through the proxy takes 50 ms
  within a stated tolerance. A scenario that starts parked shows no open
  database file for the space before the first request.
- **Out of scope.** Changing what today's runtime does.
- **Done when.** One existing integration scenario passes with all four
  conditions on.

### M0.2 Each control ends where its target ends

- [ ] **Goal.** For each end-to-end target there is a scenario on today's
      runtime that starts at the gesture or navigation and ends when the
      stated viewers' screens show the result.
      [The vote-burst benchmark](../../../patterns/integration/lunch-poll-vote-burst.bench.ts)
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
- **Done when.** One scenario per row of the end-to-end table runs to its
  endpoint under M0.1's conditions.

### M0.3 Server controls

- [ ] **Goal.** For each row of the server tables, the counterpart operation
      on today's runtime is benchmarked in one process with no client, or
      the row is listed as having no counterpart with the reason.
- **Read first.** "Server targets", TGT-5, TGT-16.
- **Files owned.** A new benchmark directory for server controls.
- **Tests.** Each benchmark reports latency and the counts today's runtime
  can report, at 100, 1,000, and 10,000 rows of unrelated history.
- **Done when.** Every row has a benchmark or a recorded reason.

The server operations below have no current-runtime counterpart (TGT-16).
The search and mixed-kind absence decisions are in the target specification.

| Server target without a counterpart | Reason |
| --- | --- |
| Read a parked view that has not changed | There is no persisted parked-view position that can establish currency without reading the inputs. |
| Bring a parked view up to date with 50 changes that concern it, among 10,000 commits that do not | There is no persisted parked view with a change index for relevant commits. |
| Read a cold view once over 1,000 rows already in memory, writing nothing durable and retaining no heap after returning. A `skip` read that owes an audit record is a durable event and has that target (VIEW-10). | There is no one-shot view contract without retained operator state, a subscription, or a write. |
| Read from a mirror of a remote projection, held under a current lease | There is no leased remote projection with the specified revocation and currency contract. |
| A write on a remote server, until a local view or rule has been updated from it and committed | There is no server-to-server projection delta that drives a local durable view or rule. |
| A read that reaches 1 to 20 spaces on remote servers, through several hops, from parked or cold views | There is no multi-hop remote-space read with a single parallel remote stage. |
| The same when the remote spaces start parked on disk | There is no remote-space read that wakes parked spaces and returns their projections in one stage. |
| A commit that depends on remote state being current | There is no cross-server read-currency fence coupled to the local durable commit. |

### M0.4 The Rust workspace and its checks

- [ ] **Goal.** `runtime/core/` is a Cargo workspace with a pinned toolchain
      and one empty crate. Continuous integration builds it natively and as
      WebAssembly and runs `cargo fmt --check`, `cargo clippy` with warnings
      as errors, and `cargo test`.
- **Read first.**
  [Core execution](../../specs/compiled-row-runtime/04-core-execution.md),
  the sections on the source tree and the two builds.
  `docs/development/DEPENDENCIES.md` and
  `docs/development/automated-gates.md`.
- **Files owned.** `runtime/core/`, and the continuous-integration workflow
  entries for it.
- **Tests.** A deliberately misformatted file and a clippy warning each fail
  the workflow.
- **Out of scope.** Any engine code.
- **Rules.** The ceiling on the WebAssembly build's size (CORE-17) is
  proposed here from the cold-open target and the bytes the first screen
  already carries. The check reports gzip bytes and warns above the
  proposed budget. CI enables enforcement after the owner approves the
  ceiling based on measured artifact sizes.
- **Done when.** A pull request that touches only `runtime/core/` runs the
  Rust checks and no more of the existing lanes than its change requires.

### M0.5 Controls measured

- [ ] **Goal.** Today's runtime's figure for every end-to-end target and
      every server operation with a counterpart is taken at one commit,
      with median, 95th percentile, and sample counts, by benchmarks that
      the results script of M0.8 runs.
- **Read first.** TGT-1, TGT-6, TGT-8, TGT-11, TGT-12, TGT-37.
- **Role.** Measurer.
- **Rules.** This package writes no record of its own. A figure is held in
  one record (TGT-37), and for the controls that record is M0.8's.
- **Done when.** Every control runs from one command under the stated
  conditions, and the measurer has written, for each figure, what it
  exercises and what it leaves out, in the form M0.8's record takes.

### M0.6 The reference machine

- [ ] **Goal.** One server machine is named. Its sync call is identified,
      and a test confirms that the call reaches stable media.
- **Read first.** "Reference hardware", TGT-10, T-TGT-5.
- **Files owned.** A document under `docs/development/` that names the
  machine and gives the procedure, and the test.
- **Out of scope.** Choosing the machine. The owner chooses. This package
  proposes candidates with their measured sync times.
- **Done when.** The owner has chosen, and the test passes on that machine.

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
  | F7 | One transaction that writes 100 rows and one log record, with one sync |
  | F8 | Two transactions in two database files, each with one sync, the second started when the first is durable |
  | F9 | Opening a database file and reading the pages for one indexed lookup, for one file and for 100 files in parallel |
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

- **The floor of each target.** Every row of the target tables has a floor
  or a sum of floors (TGT-18). The results script prints the sum beside
  the target and fails for a target row this table does not map.

  | Target | Its floor |
  | --- | --- |
  | Cold open of an existing Home or room | F16-browser + F9-single + F1-sqlite + F17 |
  | First-time Home creation | F16-browser + F14 + F7 + F17 |
  | Shared edit, second viewer | F16-browser + F5-native + F6 + F15 |
  | Shared edit, local feedback | F5-wasm + F15 |
  | Shared edit, durable confirmation | F16-browser + F5-native + F6 |
  | Shared edit, convergence | F16-browser + F5-native + F6 + F15c |
  | One event: its handler, its CFC check, and one incremental derivation step | F5-native |
  | The same, through the durable commit | F5-native + F6 |
  | A burst of 100 concurrent events aimed at one pattern, until all are durably settled, with no commit rolled back for a conflict | 100 × F5-native + F7 |
  | A two-hop join or walk over 2,000 rows, with no state kept for it | F3-single |
  | The CFC check of a commit with 800 reads and 200 writes | F4 |
  | Read a 50-row window of a maintained view | F1-memory |
  | Read a board summary of about 200 rows from a maintained view | F2-200 |
  | Read a parked view that has not changed | F11 |
  | Bring a parked view up to date with 50 changes that concern it, among 10,000 commits that do not | F12 |
  | Read a cold view once over 1,000 rows already in memory, writing nothing durable and retaining no heap after returning. A `skip` read that owes an audit record is a durable event and has that target (VIEW-10). | F2-1000 |
  | Wake a space parked on disk, and return a read or fire a rule | F9-single + F1-sqlite |
  | A join across two spaces, or following a statement into another space | F3-cross |
  | A rule in one space fired by a commit in another, through both durable commits | 2 × F5-native + F8 |
  | Read a summary and its labels from 100 spaces in parallel | F13 |
  | The same when all 100 spaces start parked on local solid-state storage | F9-parallel |
  | Read from a mirror of a remote projection, held under a current lease | F1-memory |
  | A write on a remote server, until a local view or rule has been updated from it and committed | 0.5 × F16-servers + F5-native + F6 |
  | A read that reaches 1 to 20 spaces on remote servers, through several hops, from parked or cold views | F16-servers + F13-20 |
  | The same when the remote spaces start parked on disk | F16-servers + F9-parallel-20 |
  | A commit that depends on remote state being current | F16-servers + F5-native + F6 |
  | A 20-row window of a text search for three words over 100,000 rows of about 200 words each, of which up to 10,000 match, with no state kept for it | F18-100000-10-classes |
  | The same window of a maintained text search, after a commit that changes a searched field in a class the view reads | F22-100000-10-classes + F18-100000-10-classes |
  | A 20-row window of a nearest search over 50,000 vectors of 768 dimensions, with the relation in memory | F19-100000-10-classes |
  | The same with the relation not loaded, through the vector index | F20-100000-10-classes or F23-100000-10-classes |
  | One event that writes a searched field of about 200 words and the row's vector, through the durable commit | F5-native + F21 |
  | Cold open of a list of 1,000 messages of 10 plans, from navigation to an interactive first screen of 50 messages | F16-browser + F9-single + F1-sqlite + F17 |
  | The same when the 50 messages are of 50 plans and the client holds none of them | F16-browser + F9-single + F1-sqlite + F17 |
  | Read a 50-row window of a maintained board of 10,000 topics, each of a different plan, ordered by a field of the interface | F1-memory |
  | Wake that board from parked on disk, and return its first window | F9-single + F1-sqlite |
  | One event that changes a topic's title, through the durable commit, with the board's order updated | F5-native + F6 |
  | Adding a topic of a plan the space does not hold, where the process holds the verified plan by its hash, through the shape check and the durable commit | 0.001 × F14 + F5-native + F6 |
  | Shared edit of a topic of a plan the second viewer's client does not hold, from the author's gesture to the second viewer seeing the board's row change | F16-browser + F5-native + F6 + F15 |

  The stored-vector equation uses F20 for sqlite-vec or F23 for an ordinary
  table, as chosen in M4.10. F15c times one fan-out through the last layout
  completion in three browsers. The sum of their individual layout times
  is reported separately. Plan loading, delivery, compilation, and shape
  checking belong to the mixed-kind engine measurements.

- **Search floors at many classes.** F18 is also taken with its readable
  rows in 1,000 classes of 100 rows each, and F19, F20, and F23 with their
  readable vectors in 1,000 classes of 50 vectors each. In each, the rows
  or vectors the viewer does not read are divided the same way. This is
  what many small contribution classes give. The record says whether FTS5
  with qualified tokens, sqlite-vec's partitions, and the ordinary table
  hold the search targets there. If sqlite-vec does not, the owner is told
  before M4.10 starts
  ([Search](../../specs/compiled-row-runtime/15-search.md#open-questions)).

- **Tests.** Each floor asserts its own result against a naive computation.
- **Done when.** Each floor reports a median and a 95th percentile from at
  least 300 samples, and every target row has its floor in the table
  above.

### M0.8 The results script, and the M0 record

- [ ] **Goal.** One script runs every control and every floor at one commit
      and writes one table. The milestone's record is that table with its
      notes, and it is the one record that holds M0's figures (TGT-37).
- **Read first.** TGT-11, TGT-12, TGT-37, T-TGT-1.
- **Files owned.** The results script and its output format.
- **Tests.** T-TGT-1: the script fails if a target row lacks a floor or
  its sum of floors from M0.7's table, lacks a control where one exists,
  or lacks its counts. A row for today's runtime carries the counts that
  runtime can report, and names each count it cannot.
- **Done when.** The record is under
  `docs/history/development/performance/`, is listed in
  `docs/history/INDEX.md`, and says for each figure what it exercises and
  what it leaves out.

## Gate

- Every end-to-end target has a control under the stated conditions, and
  every server target has a control or a recorded reason.
- Every target has a floor or a stated sum of floors, by M0.7's table.
- The reference machine is chosen and its sync is verified.
- The owner has read the floors against the targets. A target whose floor
  already misses it is changed in the specification, or the design that
  depends on it is changed, before M1 starts.
