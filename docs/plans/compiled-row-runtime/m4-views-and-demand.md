# M4 Views and demand

Milestone 4 of [the implementation plan](README.md). It makes reads cheap at
size: windows answered from indexes, derived relations for windows ordered
by a computed value, maintained views where a count requires one, demand
that starts and stops work, parking with nothing kept in memory, and text
and vector search over indexes in the space's file.

Workloads: "A board" and "Server operations" in
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md#workloads):
creating a topic and loading a Topics board at 100, 1,000, and 10,000
topics, with a private backlink and two concurrent creates, with a plan
written by hand; one benchmark per row of the server tables within one
space; and "A search", over the same topics at 10,000 and 100,000, with
vectors given as values until M9 adds the embedding sink.

Specification:
[Queries, views, and rules](../../specs/compiled-row-runtime/07-queries-views-and-rules.md)
and [Search](../../specs/compiled-row-runtime/15-search.md).

Needs: [M3](m3-one-vote.md).

## Why recomputation stays the definition

Every faster way to answer a read is a second implementation of the same
answer. This milestone adds several, and each is admitted only by a test
that compares it with the recomputing evaluator of M3 after every event of
a generated sequence, including a park and a wake. An operator composition
that has no faster form keeps running on the recomputing evaluator. The
compiler and the verifier never accept a composition that the executor then
answers differently.

## Order

1. M4.1 extends the recomputation harness first.
2. M4.2 to M4.6 own different modules and run at the same time.
3. M4.8 writes the board's plan and takes a first set of counts and
   figures on the engine as M4.2 to M4.6 leave it.
4. M4.7 is done per operator, only where those counts show a need. M4.8's
   counts are taken again after each change of M4.7, and its final figures
   after the last.
5. M4.9 and M4.10 start when M4.2 to M4.5 are merged, run at the same
   time, and report the search targets with M4.8's figures.
6. M4.11 starts when M4.9 and M4.10 are merged.

## Work packages

### M4.1 The harness covers views

- [ ] **Goal.** The recomputation test of
      [Verification](../../specs/compiled-row-runtime/14-verification.md)
      runs for any view in a plan: after every event of a generated
      sequence, the view's rows, order, labels, and refusals equal the
      recomputing evaluator's, for every viewer class (T-VIEW-1).
- **Role.** Tester.
- **Files owned.** `runtime/core/tests/recompute/`.
- **Rules.** Sequences include inserts, updates that move a row across a
  window's edge, deletes, a write to a relation the view reads only through
  a reference, a change of a row's label, a grant and a revocation, an
  expiry, a second viewer of a served class arriving, a park and a wake at
  every point, a restart, a date change, and more rows than any window
  holds. Sizes include one more than each bound the implementation has. A
  read the recomputing evaluator refuses for a viewer class is a refusal in
  the faster form too, and a returned row in its place fails the test.
- **Tests to write first.** A top-1 window over 257 rows after 256 of them
  are lowered and the space is parked and woken. A per-user list after a
  membership row it reads through a reference is added. A grouped count
  followed by a window.
- **Done when.** Each fails against an implementation with a capped
  candidate set, a missing input, or an unsupported composition.

### M4.2 Windows from indexes

- [ ] **Goal.** A window over a stored column is a seek in a full index on
      label class, order key, and row identifier: the SQLite index when the
      relation is not loaded, an ordered index in the memory image when it
      is.
- **Read first.** Queries, views, and rules: windows. Store and commit: the
  schema, the memory image.
- **Files owned.** The window operator in `runtime/core/exec/` and the
  ordered index in `runtime/core/store/src/image/`.
- **Rules.** There is no capped candidate set. A view's state for such a
  window is its cursor.
- **Tests.** Rows read for a window of 50 are the same at 100, 1,000, and
  10,000 rows of the relation, and at 100, 1,000, and 10,000 rows of
  unrelated history, on a first read with nothing cached.

### M4.3 Derived relations

- [ ] **Goal.** A window ordered by a derived value reads a derived
      relation: one row per group and label class that holds the value, with
      the same kind of full index. A commit updates the derived rows of the
      groups it touched, in the same transaction.
- **Read first.** Queries, views, and rules: derived relations, aggregates.
  [Labels and policy](../../specs/compiled-row-runtime/08-labels-and-policy.md):
  LABEL-42.
- **Files owned.** The aggregate operator and `derived_<relation>` tables.
- **Rules.** An aggregate keeps its contributors' labels with their
  multiplicities. A group's row is removed when its last contributor is.
- **Tests.** M4.1's grouped-count case. Removing the last contributor that
  carried a clause removes the clause from the group's label.

### M4.4 A view's inputs

- [ ] **Goal.** The plan carries, and the verifier checks, the set of
      everything each view depends on: every relation an operator or a
      function reads, directly or through a reference or a binding; the
      override marks of those columns; the policy and grant positions where
      access decides membership; the time bucket where the view reads one;
      the next expiry among the rows read; and the position of each mirror
      of another space the view reads. This is the whole table of VIEW-31.
- **Read first.** Queries, views, and rules: a view's inputs, invalidation.
- **Files owned.** The input-set check in `runtime/core/verify/` and the
  invalidation module in `runtime/core/exec/`.
- **Rules.** A parked view records one position per member of the set. A
  write to any member is considered, by key range where the operator has
  one.
- **Tests.** M4.1's membership case. T-VIEW-13: a plan whose declared set
  omits a relation one of its functions reads is rejected by the verifier,
  and so is one that omits the expiry of rows that carry one or the
  position of a mirror it reads. T-VIEW-20: a parked view that holds a row
  with an expiry stops returning it at the expiry, with no write. A parked
  view whose only changed input is a mirror's position is not returned as
  current: the verifier and the position comparison of VIEW-34 are tested
  here with a mirror position advanced by the test, and the same case runs
  against a real mirror in [M10](m10-two-servers.md).

The local row plan verifier derives the exact input set from typed operators,
including conditional branches, nested keys, row predicates, reference gates,
public projections, and the source read class of a nearest query. New artifacts
can carry the checked `viewInputs` declaration using `--artifact-view-inputs`.
Legacy artifacts derive the same set during verification and retain their
installed digests. The declaration identifies the actual viewer and request
inputs and whether the view reads a UTC day bucket.

For shared public local views without engine prediction, physical window
adapters, or host clock specialization, the store records committed relation
positions in the row transaction. An unrelated commit can reuse the prepared
view. A change to a relation reached through a reference forces recomputation
after parking and wake. Time-sensitive preparations include the current
trusted bucket. Protected views still check the viewer through their existing
authorized read path, including issuer-scoped nearest queries. Column
overrides, protected policy and grant positions, expiry, mirrors, and
key-range invalidation remain open for the generalized declaration.

### M4.5 Demand

- [ ] **Goal.** A view is maintained while it has a consumer: a subscriber,
      a rule, or another view with a consumer. When the last consumer goes,
      its work stops and the view is parked: it keeps its state and its
      positions for the grace period, in a cache bounded in bytes. Its
      memory is released when it becomes cold, which is when the cache
      drops it, the grace period ends, the space parks (VIEW-43), or the
      change index no longer reaches back to its position (VIEW-59).
- **Read first.** Queries, views, and rules: demand.
- **Files owned.** The demand module of `runtime/core/exec/`.
- **Tests.** T-VIEW-10. A commit to a relation with no consumer performs no
  view work, counted. A subscriber that disconnects without unsubscribing
  is removed. A commit does no work for a parked view. A consumer that
  returns within the grace period reads the parked state, by T-VIEW-7's
  counts. Memory after the last consumer leaves and the view has become
  cold returns to the level before the first arrived, measured from outside
  the executor, for each of the four ways a view becomes cold. A parked
  view whose position is below the history floor after a trim is read
  from the index, returns what a fresh read returns, and keeps nothing of
  its old state (VIEW-59, STORE-67).

Installed local public views keep independent prepared states for writers
and observers. Subscribers of one class share its preparation and drop
their leases on disconnect. When the last subscriber in a class leaves,
its preparation moves into the common byte-bounded parked cache. On
return, a class reuses only a matching verified input stamp. Operator
metrics count preparations and parked restores. The installed demand board
test exercises two independent observers and a writer, a commit outside
the view's declared inputs, a parked commit, revalidation, and SQLite reopen.

This slice covers unparameterized local public views. Protected, scoped,
and specialized reader paths retain their existing authorization and demand
behavior. Rule and downstream view consumers, range-bound edges, single
row-image ownership across viewer classes, and incremental change-index
catch-up remain open. The operator counts track preparation of shared view
fields. Per-viewer reads and process memory require separate measurements.

The indexed public Topics board stamps its shared preparation with the
committed batch head. On a returning demand, a parked preparation whose head
is below the durable history floor is freed before reuse. The host rebuilds
from the normal indexed inputs and applies each session's own page selection.
An unrelated commit alone still permits a grace-period restore.

The HTTP rehearsal generates 101 Topics at the 50-card and 100-card page
boundaries. An independent recomputation uses submitted events, canonical
row keys, and the host's recorded admission times. It checks activity
ordering, comments and retractions, and off-window reference labels when a
source or target changes page membership. Two writers and a read-only
observer exercise each authorized page size.

The rehearsal trims disposable batch history without changing the Topics
revision, then checks one floor discard and one indexed preparation on the
returning subscription. It checks both page sizes after SQLite reopen.
Background retention, below-floor recovery for other plans, and process
memory measurements remain open.

### M4.6 Parking with views

- [ ] **Goal.** A park writes, for each view, either nothing, because an
      index answers it, or its derived relation's rows, which are already
      durable. A wake reads the head position and the pages the first
      request needs.
- **Read first.** Queries, views, and rules: parking. Store and commit:
  parking and waking.
- **Files owned.** `runtime/core/store/src/park/` additions.
- **Tests.** M4.1's park-and-wake cases. Pages read on wake are the same at
  three history sizes. After a park the process holds no memory for the
  space, by measurement.

### M4.7 Incremental forms, one operator at a time

- [ ] **Goal.** Where M4.8 shows a count that grows with history or with a
      relation's size, the operator responsible gets a form that updates its
      output from a change.
- **Read first.** Queries, views, and rules: incremental forms.
- **Rules.** One operator per pull request. Each pull request states the
  count before and after, and passes M4.1 for every composition that uses
  the operator. Nothing is made incremental on the expectation that it will
  be needed.
- **Done when.** No count in M4.8 grows with unrelated history.

### M4.8 The board's plan and figures

- [ ] **Goal.** Topics' relations, handlers, list, detail, backlinks, and
      filter as a plan written by hand, and the server targets within one
      space and the board's end-to-end targets reported beside floors and
      controls.
- **Read first.** The Topics source from
  [the language lane](language-lane.md)'s L.1. Targets and measurement:
  TGT-1, TGT-2, TGT-7.
- **Files owned.** `runtime/core/workloads/topics/`.
- **Rules.** Each read is reported as TGT-1 requires: the first read with
  nothing cached, the read after a relevant write, and the first read by
  another viewer of the same label classes. A repeated identical read is a
  fourth row, labeled as one, and no target rests on it. The
  detail timer stops when the body and the comments are on screen. Seeded
  data is written by the handlers. Two creates sent together both succeed
  with distinct identities, and a viewer who may not read a backlink's
  source sees neither the backlink nor a count that includes it.
- **Role.** One implementer for the plan and benchmarks. The measurer for
  the record.

### M4.9 Text search

- [ ] **Goal.** `TextSearch` over a text index in FTS5: the tokenizer of
      the operation library registered with FTS5, tokens qualified by
      part, statistics per part, scores computed in the core, the window
      kept by a heap, a maintained search computed again when a commit
      changes a part it reads, and searches over maps, filters by
      equality, and unions read through the collection's index.
- **Needs.** M4.2 to M4.5: windows, derived relations, a view's inputs
  and invalidation, and demand.
- **Read first.** Search: "Tokens", "Ranking", "The text index",
  "Answering a text search", "Computed collections", "The build". Store
  and commit: the schema, retention.
- **Files owned.** `runtime/core/oplib/src/tokenize/`,
  `runtime/core/store/src/search/`, the SQLite build's options, and the
  text search operator in `runtime/core/exec/`.
- **Rules.** SQL chooses rows and computes no score (STORE-5). The store
  builds every match expression from tokens and never from a person's
  text. FTS5 and sqlite-vec are compiled into the binary, and loading an
  extension from a file is compiled out. Every text index has
  `secure-delete` set.
- **Tests.** T-SEARCH-1 for text, T-SEARCH-2 for the tokenizer in both
  builds, T-SEARCH-3, T-SEARCH-4, T-SEARCH-5 and T-SEARCH-6 for text
  indexes, T-SEARCH-10, T-SEARCH-12, T-SEARCH-13, and T-SEARCH-15 for
  text. M4.1's harness runs for every text search view of the search plan,
  with its parks and wakes (T-VIEW-1).

### M4.10 Nearest search

- [ ] **Goal.** `Nearest` over a vector index: the distance arithmetic of
      SEARCH-23 in the operation library, a scan of the memory image for a
      loaded relation, a `vec0` table per call site with the part as its
      partition key for one that is not loaded, each
      candidate's distance computed again within the stated bound, and a
      maintained window.
- **Needs.** M4.2 to M4.5, and M0's search floors at many classes.
- **Read first.** Search: "Vectors", "Computed collections", "The
  build".
- **Files owned.** `runtime/core/oplib/src/vector/`,
  `runtime/core/store/src/vectors/`, and the nearest operator in
  `runtime/core/exec/`.
- **Rules.** There is no approximate index. A vector is overwritten with
  zeros before its row is removed from the index. If M0's floors showed
  that sqlite-vec misses the targets at many classes, and the owner chose
  an ordinary table scanned by the core, this package builds that instead,
  and its figures are printed beside F23 and not F20.
- **Tests.** T-SEARCH-1 for nearest, T-SEARCH-5 and T-SEARCH-6 for vector
  indexes, T-SEARCH-7, T-SEARCH-10 for vectors, and T-SEARCH-15 for
  nearest. M4.1's harness runs for every nearest view of the search plan,
  with its parks and wakes (T-VIEW-1).

The installed row server accepts a bounded direct nearest projection,
`nearest(relation, row => toVector([...]), toVector([...]), options).slice(0, limit)`.
Each coordinate is a declared Integer field, the target is a fixed numeric
literal vector, and the compiled plan has one nearest output. The verifier
accepts public and issuer-only relations. A public query selects its admitted
space and public class. An issuer-only query selects the current authenticated
actor's namespace and ranks only that partition. Issuer view and receipt
revisions advance on changes to that actor's source rows. A mutation writes
the derived vector, class revision, visible revision, row, and receipt in the
same SQLite transaction. Deletion zeros the index entry before removal.
A change to a retained neighbor's other fields reaches the viewer through a
fresh row projection even when distances are reused. Each open store retains
up to 16 recent windows and 1 MiB of accounted vector and neighbor storage.
Windows are keyed by the admitted index namespace and check the committed class
revision in the read transaction. An oversized result is returned without
retention. Reopening clears the cache.

The reproducible disk-backed probe runs
`cargo test --locked -p commonfabric-row-server measure_nearest_store_path -- --ignored --nocapture`
from `runtime/core`. On the local macOS debug build, 10,000 visible plus 10,000
hidden vectors took 7.5 ms on first read after reopening the store and 80 µs on
mean warm read over 20 repeats. With 100,000 of each, the figures were 71 ms
and 91 µs. Both measurements used a one-coordinate vector, a two-result window,
one cold authorized range scan, zero warm vector scans, and zero whole-relation
loads. The measured interval covers the ordinary Store read path and excludes
HTTP latency, startup, seeding, and any guarantee about OS page-cache residency.
It compares the two results against fresh engine recomputation.

The matched multi-workload probe runs
`cargo test --locked -p commonfabric-row-server measure_alternating_nearest_windows -- --ignored --nocapture`.
It alternates 80 requests across two workloads and two admitted issuers with
10,000 vectors per partition. On the local debug build the one-entry cache
took 1.433 s and made 80 authorized range scans. Bounded retention took 72 ms
and made four scans. The views match and neither run loads a whole relation.
A separate regression changes one issuer's vectors and observes only that
window rebuild. These figures exclude HTTP, setup and cold filesystem
qualification.

`runtime/core/server/tests/nearest.py` installs authored source and checks the
HTTP view, issuer isolation with a hidden exact match, replacement, deletion,
reopening, and restoration. Source text and embedding-derived vectors, general
protected contribution classes, dynamic targets, cursor paging, loaded-image
search, index migrations, and the matched launch floors remain open.

### M4.11 Kept collections

- [ ] **Goal.** A collection typed `Kept<T>` is a kept derived relation:
      one row per element, keyed by the element's identity, updated in the
      batch's transaction through the incremental form of each of its
      operators, with text and vector indexes over it as over a stored
      collection.
- **Needs.** M4.3, M4.9, and M4.10.
- **Read first.** Queries, views, and rules: derived relations,
  incremental forms. Search: "Computed collections". Pattern language:
  LANG-83.
- **Files owned.** `runtime/core/exec/src/kept/`, and the kept relations'
  tables in `runtime/core/store/`.
- **Rules.** This package adds no incremental form. The compiler refuses
  `Kept` over an operator that has none (LANG-83), and an operator gets one
  through M4.7. Each kept relation is rebuilt from its source and compared
  after every event of a generated sequence (VIEW-22).
- **Tests.** T-SEARCH-16. M4.1's harness runs for every view over a kept
  collection in the search plan (T-VIEW-1).

## Gate

- M4.1 passes for every view in the Lunch Poll and Topics plans, in both
  builds, and for every view in the search plan in the server build, which
  is the only build with search (SEARCH-35).
- The read targets hold on a first read with nothing cached, on a read
  after a relevant write, and on another viewer's first read.
- Rows read, pages read, and bytes sent are flat across 100, 1,000, and
  10,000 rows of unrelated history.
- A parked space holds no memory, by measurement.
- The board's end-to-end targets hold in browsers through the proxy, at
  all three sizes.
- The search targets hold on hand-written plans, with vectors given as
  values, at 10,000 and 100,000 rows.
