# Queries, views, and rules

Module 07 of [the runtime](README.md). It says what each query
operator means, how a query is answered at size, when work is kept between
reads and when it is dropped, how a subscriber is told of a change, how
viewers share work, and how a rule fires. Review it with knowledge of query
evaluation, incremental view maintenance, and indexes.

## Scope

This module covers the operators, views, demand, and rules of the `exec`
crate.

It leaves to other modules:

- how an author writes a query, and what the compiler recognizes
  ([Pattern language](02-pattern-language.md),
  [Compiler and plan](03-compiler-and-plan.md));
- how a function inside a query runs, and fuel
  ([Core execution](04-core-execution.md));
- the tables, indexes, memory image, and positions a query reads
  ([Store and commit](06-store-and-commit.md));
- what a viewer may read, and what a refusal looks like
  ([Labels and policy](08-labels-and-policy.md));
- the messages that carry rows and deltas to a browser
  ([Client and rendering](09-client-and-rendering.md));
- queries that read another space or server
  ([Across spaces and servers](12-across-spaces-and-servers.md)).

## Design

A value is stored if and only if it could not be recomputed from earlier
log records. A filter, a tally, a formatted string, and a view are computed.
The definition of every computed value is one evaluator that reads current
rows and keeps nothing (D11). Everything else in this module is a faster way
to get the same answer, admitted by a test against that evaluator.

### Operators

A query is a tree of operators over collections. Each operator's output is a
collection of rows, and each output row has an identity, values with their
labels, and an existence label.

| Operator | Output |
| --- | --- |
| Scan | The rows of a stored collection, in its order |
| Lookup by reference | For each input row, the row its reference column names, or a mark that there is none |
| Filter | The input rows for which a predicate function returns true |
| Map | One output row per input row, with fields a function computes. A `flatMap` whose function reads only its row is a map that gives one output row per element of the function's result, each with a sub-key (DATA-41) |
| Inner join | One row per pair of rows whose keys are equal |
| Left join | One row per left row and matching right row, and one row with a mark of no match for a left row that has none |
| Group and aggregate | One row per distinct grouping value, with aggregates over the group |
| Distinct | One row per distinct value |
| Sort and window | The input in a stated order, restricted to a window |
| Union | The rows of the first input and then the rows of the second (VIEW-87) |
| Per row, by reference | For each input row, the columns of the plan the row's pattern reference names, joined to the row, with the rows grouped by plan (DATA-77) |
| Once, by reference | The columns of the plan that a pattern reference of the instance names, for the instance (DATA-77) |
| Members | For each instance a collection of instances refers to, the fields of the reader's interface from the member's own plan, with each distinct plan evaluated once over its members (DATA-44) |
| Apply | For each input row, the columns of a sub-pattern's plan joined to the row (DATA-39) |
| Text search | The input rows that match a query's words, each with its score, in order of score ([Search](15-search.md)) |
| Nearest | The input rows that have a vector, each with its distance from a target, in order of distance ([Search](15-search.md)) |

- **VIEW-1.** An output row's identity is derived from the stored rows it
  came from, as DATA-41 says. An operator emits the same row whatever order
  its input changes arrived in. Distinct emits one canonical row per value
  that depends on nothing but the value. Where the witnesses of a value
  have different labels, distinct keeps a partial per contribution class,
  as an aggregate does, and a viewer's row is combined from the classes
  the viewer may read (LABEL-39 to LABEL-42).
- **VIEW-2.** Every ordered output has a total order: the stated order
  keys, each in its type's order, then the order the input had, and last
  the row identifier (CORE-91). The order the input had is the occurrence
  order of a stored collection, or the order of the operator below. A sort
  is therefore stable, as a JavaScript sort is: two rows whose keys compare
  equal stay in the order they were in, and moving an occurrence changes
  which of them comes first. A relation with no order of its own is ordered
  by row identifier. A window, a cursor, and an index that serves a sorted
  window each carry the whole of this key. Two evaluations of one query
  over the same rows return the same sequence.
- **VIEW-87.** A union is what `a.concat(b)` and `[...a, ...b]` give in
  JavaScript: the rows of its first input in their order, and then the
  rows of its second in theirs. Its order key is the input a row came
  from and then the order the row had there (VIEW-2), so a row added to
  the first input moves no row of the second in a keyed list. A row that
  both inputs hold appears once for each. An output row has the identity
  it had in its input, so state that an element owns stays with a row
  that leaves one input and enters the other. Where both inputs give a
  row of one identity, the second input's row has a sub-key that states
  its input as well (DATA-41), and the two have separate state. A union
  of unions is one union over the inputs in order. Each input may be a
  stored collection, a derived one, or a window.
- **VIEW-3.** A left join's output states, for each row, whether a match
  existed. That mark is separate from a matched row whose fields hold no
  value (DATA-7).
- **VIEW-4.** An output row's value labels are those of the fields it
  returns. The labels of everything that decided whether the row appears and
  where (predicates, join keys, order keys, references followed) go to its
  existence label (LABEL-36).
- **VIEW-5.** A function inside a query that reads another relation does so
  through a lookup by key. The lookup is part of the query's plan, is
  answered from the memory image or an index when the function asks, and is
  an input of the view like any other. No relation is copied or scanned
  ahead of a function that might read it. The compiler lowers a keyed
  lookup inside a filter or a map to a lookup or a join edge of the query,
  so a write to the relation that is looked up finds the outer rows it
  affects through the inverse index and scans nothing. A lookup the
  compiler cannot lower makes the query one that VIEW-11 names.
- **VIEW-6.** A statement is a row of a relation. Queries over statements,
  including a reader's rule for which issuers it accepts, run through these
  operators and through no second query path.
- **VIEW-7.** A row-set read is strict or `skip` as LABEL-39 to LABEL-43
  say. The mode is checked against the schema of the relation whose rows may
  be withheld, which for a join is the joined relation and not the one the
  query starts from.

### The recomputing evaluator

The recomputing evaluator computes a query from the rows at one position and
keeps nothing afterward. Over the memory image a filter and a window cost
tens of nanoseconds per row, so a relation of a few thousand rows needs
nothing more.

- **VIEW-8.** The recomputing evaluator is the meaning of every view. Every
  other way of answering a read returns the rows, order, labels, and
  refusals that it returns for the same viewer at the same position.
- **VIEW-9.** Every composition of operators that the plan verifier accepts
  is evaluated to the recomputing evaluator's result. A composition with no
  faster form runs on the recomputing evaluator. No composition is accepted
  and then evaluated to something else, and none is accepted and then
  returns nothing.
- **VIEW-114.** A filter of a loaded relation can run its function only for the
  rows that can match. For this the evaluator builds a lookup from the rows'
  values at the filter's first run. After an edit it reads only the edited
  rows again. After a row is added, removed or moved it reads all rows again.
  The lookup exists only in memory. It serves a filter whose function compares
  fields of the row, or whether they are absent, with values that do not
  depend on the row. The read charges the fuel of the full pass, and with too
  little fuel it ends as the full pass does. Its result, labels, and refusal
  are those of the full pass (VIEW-8). A reader therefore learns nothing from
  the lookup about a row that they may not read.
- **VIEW-10.** A read that is asked for once runs the query as one pass,
  over the memory image if the relation is loaded and through an index if it
  is not. It registers no subscription, writes nothing durable, and keeps no
  state after it returns. One kind of read is the exception: a `skip` read
  that drops a withheld contributor owes an audit record (LABEL-84). That
  record is an event on the space's queue, the result is returned only
  after the record is durable, and such a read is measured against the
  target for a durable event and not against a read target.
- **VIEW-11.** A query whose work grows with a relation's size, and that no
  index or derived relation bounds, is named in the plan's interface with
  the relation it scans. The compiler reports it to the author
  ([Compiler and plan](03-compiler-and-plan.md)). A search with an index
  can still have to read the rows when the index cannot reflect what this
  reader sees through an optional reference
  ([Search](15-search.md), SEARCH-39). No other query falls back to a
  scan without that entry.

Before a query runs, its plan is reordered where the result is provably the
same:

| Rewrite | Condition |
| --- | --- |
| Take a window before a map | The order key is a stored or derived column, and the map computes each row from that row alone |
| Take a window before a lookup or a left join | The join returns at most one row per left row, which a reference column's type shows, no order key or predicate reads the joined row, and the whole order key of VIEW-2, the input's order included, exists below the join |
| Move a filter below a map or a join | The predicate reads only columns that exist below |
| Turn a filter into a key range of an index | The predicate is an equality or a range on a prefix of a declared index |
| Merge a reader's query into the view it reads | The view is a pattern's output whose columns each have a stated source (DATA-46) |
| Apply a clearance filter after an operator | The operator is one that [Sharing across viewers](#sharing-across-viewers) lists as shared |

- **VIEW-12.** Each rewrite is tested by running generated queries with the
  rewrite on and off and comparing the results.
- **VIEW-13.** A choice between plans that depends on a relation's size
  reads the row count the store keeps per relation and label class. It never
  scans to count.

### Windows

A window is an anchor, a direction, and a count. The anchor is the start of
the order, its end, or a cursor: the order key and identifier of a row.

- **VIEW-14.** A window over a stored column is a seek in a full index on
  label class, order key, and row identifier: the SQLite index when the
  relation is not loaded (STORE-6), the ordered index of the memory image
  when it is (STORE-39). The class that leads the index is the index's
  visibility class (STORE-73), which covers the row's existence, the
  labels of the key's fields, and a reference's link label. A viewer's
  window merges, through a heap, one seek per visibility class that the
  viewer may read and that holds rows in that index, by the counts the
  store keeps. Its work is the window's count times the logarithm of those
  classes, and does not grow with rows the viewer may not read or with
  classes that are empty. A window that holds fewer rows than its count
  registers the open end of its range, so a row that arrives past its last
  row is matched (VIEW-35).
- **VIEW-15.** No bounded set of candidates stands in for the full order. A
  view's own state for a window is its cursor and the rows it last returned.
  A row that leaves the window is replaced by the next row in the index.
- **VIEW-16.** An offset is answered by walking that many rows from the
  anchor. The compiler reports a window whose offset is not bounded, and a
  consumer that pages forward uses a cursor.
- **VIEW-17.** A window whose predicate is not a key range of an index is
  answered by walking the index in order and testing each row until the
  count is met. Its work is not bounded by its count, so VIEW-11 applies to
  it. An author bounds it by making the tested value a derived column.
- **VIEW-18.** The work of the first read of a window, of a read after a
  write, and of a new viewer's first read is the same: the window's count
  times the viewer's classes, at any size of the relation and any length of
  history.

### Derived relations

A _derived relation_ is a table of computed values that the engine keeps
current, so that an index can answer a window or a lookup over a value that
no handler wrote. It is the only durable state a view has.

```sql
-- One derived relation, for a count per group.
CREATE TABLE derived_9c01 (
  grp   BLOB    NOT NULL,  -- the grouping value, key-encoded
  conf  INTEGER NOT NULL,  -- the contribution class
  integ INTEGER NOT NULL,  -- integrity record of these contributors
  n     INTEGER NOT NULL,  -- contributing rows
  v_1   BLOB    NOT NULL,  -- the partial aggregate, key-encoded
  PRIMARY KEY (grp, conf, integ)
) WITHOUT ROWID;
CREATE INDEX derived_9c01_x1 ON derived_9c01 (conf, v_1, grp);
```

There are three kinds. A _grouped_ derived relation has one row per grouping
value, contribution class, and integrity record of the contributors, and
holds partial aggregates. Integrity is part of the key because a meet
cannot be undone: when the one contributor of lower integrity is removed,
its partial goes, and the result has the integrity of the rest again. A
_per-row_ derived relation has one row per source row and holds a computed
order key or a computed predicate, with the source row's labels. A _kept_
derived relation has one row per element of a computed collection that the
author typed `Kept<T>` (LANG-83), keyed by the element's identity
(DATA-41), and holds the element's values with their labels. A join or a
`flatMap` can make it larger than any of its sources, so the compiler
declares one only where the author asks.

- **VIEW-19.** The plan declares each derived relation: its source query,
  its key, its values, and its indexes. The compiler declares one where a
  window or a keyed lookup reads a computed value over a relation whose size
  no declaration bounds. An author asks for a kept derived relation with
  `Kept<T>` (LANG-83).
- **VIEW-20.** A commit applies the batch's combined change to each derived
  relation its writes feed, in the batch's own transaction (STORE-26). The
  work is proportional to the rows the batch changed and not to the derived
  relation's size. The plan's interface states this cost for each relation
  that feeds a derived relation.
- **VIEW-21.** Every committed change reaches every derived relation and
  every maintained view that reads the changed relation, whichever partition
  the change is in. A user-partition row changes the views of that user as a
  space-partition row changes everyone's.
- **VIEW-22.** A derived relation is a function of the stored rows. A test
  rebuilds each one from its source and compares it with the stored table
  after every event of a generated sequence, including a crash.
- **VIEW-23.** A derived relation that a plan upgrade adds to a populated
  space is filled in bounded transactions off the commit path. Until it is
  complete, the views that would read it run on the recomputing evaluator
  and are named as VIEW-11 says.
- **VIEW-24.** A change that removes a contribution the derived relation
  does not hold is a fault. The relation is rebuilt from its source, and the
  fault is reported to the operator. It is never ignored.

### Aggregates

- **VIEW-25.** Aggregates are exact. Count, minimum, maximum, and existence
  are exact for every type. A sum is kept incrementally only over bounded
  integers and decimals, where adding and removing a contribution return to
  the same value. A sum over `number` is defined as addition in row
  identifier order, is evaluated by the recomputing evaluator, and has no
  incremental form. An average is a sum and a count, divided at the read.
- **VIEW-26.** A partial aggregate is kept per group and per _contribution
  class_: the interned label of what decides whether a row counts for a
  viewer, which is the row's existence label joined with the labels of the
  fields the predicate and the aggregated expression read. The class is a
  property of the row. It does not depend on which viewers are connected,
  and the number of classes in one group has no limit at which storage
  changes form.
- **VIEW-27.** Each partial holds its count of contributors, so removing the
  last contributor of a class removes the class's row and with it the
  clause it carried (LABEL-42).
- **VIEW-29.** Minimum and maximum are answered by an index on group, class,
  and value over the source relation, and store nothing.
- **VIEW-30.** A window ordered by an aggregate reads the derived relation's
  index when each group's contributors are of one class. Where groups mix
  classes and the aggregate is monotone (a count, a sum of values that are
  not negative, a minimum, or a maximum), the viewer's window is found by
  walking each readable class's index in order and stopping when no group
  not yet seen can enter the window. The walk is exact. Its work depends
  on the data: where the classes rank the groups alike it is proportional
  to the window and the number of classes, and where they rank them in
  opposite orders it can reach every group. The walk therefore has a
  budget, a stated multiple of the window per class. A walk that spends
  it stops, and the engine keeps the combined total per group for that set
  of readable classes as a derived relation with an index in the window's
  order. Building it reads every group once. It is then maintained with
  the partials, shared by every viewer who reads the same set of classes,
  held by demand, and dropped when no viewer reads it. Reads after the
  build are proportional to the window. VIEW-11 names such a query in the
  plan's interface as one whose first read for a set of classes may read
  every group, and the build is counted and reported. For an aggregate
  that is not monotone the totals are combined over all groups, and
  VIEW-11 names the query in the plan's interface.
- **VIEW-88.** A _first-row_ aggregate gives, for each group, the row that
  an order puts first among the group's rows, with that row's fields. It
  is answered as VIEW-29 answers a minimum, by one seek for each class the
  viewer may read in the index on the grouping field and the order keys
  (PLAN-101), and it stores nothing. Its rows contribute as an
  aggregate's do. LABEL-39 to LABEL-42 determine what a strict read and
  a `skip` read return.
- **VIEW-89.** A window over the first rows of the groups of one field, in
  the order that chose them, where the groups are the distinct values of
  that field in the same relation, is answered by walking the relation's
  index on the order keys, in the classes the viewer may read (VIEW-14). A
  row the walk reaches is the first of its group exactly when a seek in the
  index on the grouping field and the order keys finds no row of its group
  before it, so the walk keeps those rows and stops at the window's count.
  Each group is non-empty, so no group is missed, and VIEW-88 gives each
  kept row. Two kept rows whose order keys compare equal stand in the order
  of their groups, which is the order in which each group's value first
  occurs in the relation (VIEW-2, LANG-127), and the walk reaches them in
  the order of the two rows, which can differ. The walk therefore reads to
  the end of a run of rows whose order keys compare equal before it stops,
  and where a run holds more than one kept row it finds the first occurrence
  of each one's group by reading that group's entries in the index on the
  grouping field and the order keys, whose key holds each row's occurrence
  (VIEW-2), and orders the run's kept rows by it. A maintained window of
  this form is brought current, at a commit that writes a row in the range
  it walked, by walking again. The walk stores nothing, and its work is the
  rows it passes and the entries it reads to order a run: the window's count
  where each group's rows are few and no two first rows compare equal, and
  more where one group holds many of the rows the order puts first. It
  therefore has the budget of VIEW-30, a stated multiple of the window. A
  walk that spends it stops, and the engine builds a grouped derived
  relation with each group's first row and an index in the window's order.
  The build reads the head of each group. It reads a whole group only where
  the group's first row compares equal to another group's and the window
  reaches one of the two.
  A demand retains at most four windows' worth of groups, up to 1,024 groups
  and one MiB of key and class buffers. The engine maintains the index as
  group winners change. If a build or update exceeds either limit, the
  engine serves the window and drops the index. The next read starts with
  the bounded walk. VIEW-11 names the query in the plan's interface as one
  whose first read may build that relation.

### A view's inputs

- **VIEW-31.** The plan carries, for each view, the set of everything its
  result depends on:

  | Input | Why |
  | --- | --- |
  | Every relation an operator reads | The rows |
  | Every relation a function in the view reads, directly or through a helper | VIEW-5 |
  | Every relation reached through a reference column or a binding | [Where a value comes from](05-data-model.md#where-a-value-comes-from) |
  | The override mark of each column read | DATA-49 |
  | The policy position and the grant position, when access decides which rows appear | LABEL-5, LABEL-52 |
  | The time bucket, when the view reads the date or the time | A view can change with no write |
  | The next expiry among the rows read | A row stops being readable at its expiry (LABEL-4) |
  | The published revision of each wished export or mounted foreign handle the view reads | [Across spaces and servers](12-across-spaces-and-servers.md) |
  | The position of each mirror of another space the view reads | [Across spaces and servers](12-across-spaces-and-servers.md) |

- **VIEW-32.** The plan verifier checks that the declared set covers every
  read in the view's operators and functions, and every other row of the
  table that applies to the view, and rejects a plan whose set omits one.
- **VIEW-76.** A view that reads a collection of instances declares the
  collection and the interface in its input set. What each member plan's
  exported view reads is added to that set when the plan joins the
  collection (DATA-69), from the member plan's own verified declaration,
  so a write to a member's relation reaches the view as VIEW-35 says. The
  verifier checks the reader's part when the reader's plan is installed
  and a member's part when the member's plan is.
- **VIEW-77.** A collection of instances has an _interface relation_: a
  derived relation (VIEW-19) with one row per member, which holds the
  fields of the reader's minimum (DATA-45) and every other interface field
  that a view of the reader selects, orders, filters, or searches on. The
  compiler declares it without being asked, because it has one row per
  member and so cannot be larger than the collection. A commit that changes
  what a member supplies for one of these fields writes the member's row
  in the same transaction, by running that member's plan for that member
  alone (VIEW-20). Indexes, text indexes, and vector indexes are declared
  over it as over a stored collection (STORE-6, SEARCH-14). Each row
  carries its member's labels and the `skip` permission its member's plan
  declares (DATA-69), so a read of the relation is strict or `skip` row by
  row as a read of that member's own relation would be (LABEL-40).
- **VIEW-85.** A member has its row in the interface relation for as long
  as it is in the collection, whatever its fields hold. Each field of the
  row holds a value or a mark that it has none. VIEW-84's rule that a
  derived relation stores no row for an unavailable result is for a
  relation whose rows are results, and here a row is a member. A field
  with the mark reads as unavailable, with the reason the member gives
  when asked (VIEW-79): a terminal reason is stored beside the mark, and a
  transient one is not stored, so after a wake the field reads as syncing
  until the member answers. An index over the field holds the marked rows
  in one place, after every value.
- **VIEW-86.** The interface relation holds only fields that are the same
  for every viewer. A field that a member computes from the viewer, or
  holds in user scope or session scope, is not in it. A view that selects
  such a field reads it by the grouped read of DATA-44 for the rows of its
  window. A view that orders, filters, or searches on one reads every
  member for each viewer, and the compiler reports that cost at the site
  (VIEW-11). A field that a member binds from another space is in the
  relation, and its row is written when the change arrives from that
  space, in the transaction that applies the arrival
  ([Across spaces and servers](12-across-spaces-and-servers.md)), and not
  in the transaction of the source's commit. Until the first arrival the
  field has the mark and reads as syncing.
- **VIEW-78.** A window, a filter, an order, a search, or an aggregate over
  fields the interface relation holds reads that relation and nothing of
  any member. It loads and evaluates no member plan, and its work is that
  of the same view over a collection with one plan, whatever the number of
  distinct plans. A field the relation does not hold is read by the
  grouped read of DATA-44 for the rows in the window.
- **VIEW-33.** A viewer's time zone and locale are parameters of a query
  and not ambient state. Two viewers in different time zones read two
  parameter bindings of one view.
- **VIEW-34.** The position a view records is one position per member of
  its input set. A view is current when every recorded position equals the
  input's current position, which is one comparison per input and reads no
  row.

### Invalidation

- **VIEW-35.** A write to any member of a view's input set is considered
  for the view. It is considered by key: each maintained window and each
  parked view registers the key ranges it reads, per index, and a changed
  row is matched against those ranges by its old and its new key. A write
  whose keys fall outside every range of a view does not touch the view.
- **VIEW-36.** The work a commit does for maintained views is proportional
  to the rows the batch changed and to the views those rows fall in. It does
  not grow with the size of a view's result or state, or with the number of
  views the rows do not fall in.
- **VIEW-37.** A change of a policy or grant position reevaluates the
  clearance of each viewer class of the views that have it as an input. A
  memoized clearance decision is keyed on both positions (LABEL-5), so a
  decision made before a revocation is not used after it.
- **VIEW-38.** Expiry is driven by an index. The store's partial index on
  `expiry` gives the next expiry in a relation by one seek. At that time the
  rows that expired are treated as removed for every view that holds them,
  and the next expiry is read again. No commit visits a view's rows to
  recompute a bound.
- **VIEW-39.** The first override on a column replans and rebuilds the
  views over it once (DATA-49). A plan upgrade rebuilds the views whose
  definition changed.

### Demand

A view is in one of three states.

| State | When | What is kept | What a commit does |
| --- | --- | --- | --- |
| Maintained | It has a consumer | Per viewer class and window: the rows last returned, and the key ranges read | Updates it, and queues its output changes |
| Parked | Its last consumer left within the grace period | The same, and the positions of VIEW-34 | Nothing |
| Cold | Otherwise | Nothing | Nothing |

- **VIEW-40.** A consumer is a subscription, a rule whose trigger reads the
  view, or a maintained view that reads it. A view is maintained for as long
  as it has a consumer, and the transition is made by the consumer's arrival
  and departure and by nothing else.
- **VIEW-41.** A subscription ends when its session unsubscribes or ends
  (`unsubscribe` in [Core execution](04-core-execution.md)). A session that
  disconnects without unsubscribing is ended by the host. The host also
  ends an evaluation that only this subscription waits for, because it
  holds the space's turn and a save would wait for it. It then sends
  nothing, keeps nothing that the evaluation read, and gives back its
  budget. The evaluation notices this where it reads from the store, so one
  that finds its rows in memory runs to its end. The host never ends a save or
  a rule early, nor the opening of another space that the view reads, and a
  slow evaluation that somebody waits for runs to its end.
- **VIEW-113.** A one-time read of an application view through the directory
  on the main line begins in the turn of its space. If its evaluation takes longer than 25 ms, it ends, and the view is evaluated
  outside the turn on a read-only copy of the space at one position. All
  connections of the copy have that position before the turn ends. The answer
  is sent in a later turn, and only if everything still holds that decided what
  the person may see: the session, the members, the roles, the policies, the
  plans, the instances that the view reads and their bindings, the time limits
  of its rows, and the labels of the rows that commits have changed since the
  position of the copy. Otherwise the result is dropped, and the view is
  evaluated again, three times at most and then answered `busy`, or evaluated
  in the turn if only a time limit passed. A commit that changes only values
  does not repeat the evaluation, whose answer names the position that it
  shows. A view that reads another space, a person's Home or the images of
  another server is evaluated in the turn, and so is one that the copy cannot
  evaluate. A space has one copy at a time, and all copies together occupy at
  most half of the threads that serve requests. With one thread the view
  runs in the turn.
- **VIEW-42.** A relation with no maintained view, no derived relation, and
  no rule costs a write nothing beyond its row.
- **VIEW-43.** Parked views are kept in a cache bounded in bytes, and the
  least recently read is dropped first. A view that is dropped, and every
  view of a space that parks, becomes cold. The memory a view held is
  released when it becomes cold, and a test measures it from outside the
  executor.
- **VIEW-44.** View state is keyed by plan, view, parameters, viewer class,
  and window. It is never keyed by viewer. The rows themselves are held once
  in the memory image, however many views and parameter bindings read them
  (STORE-41).

### Output deltas

- **VIEW-45.** A new subscription takes a snapshot and its position
  together. The first rows are read at that position, and every later change
  is applied in order from it, so no change falls between the first rows
  and the stream.
- **VIEW-46.** A subscriber is sent the changes to the output it holds and
  never the whole result again. A delta says which rows entered the window
  and where, which left, and which fields of which rows changed, with the
  values and labels of what entered or changed. Its size is proportional to
  the change.
- **VIEW-47.** A subscriber that applies every confirmed delta holds
  exactly what a fresh read at the same durable position returns, while any
  active speculative overlay is tracked apart by its `provisional_rev`
  (VIEW-93).
- **VIEW-48.** A delta is computed in one of two ways: by an incremental
  form of the view's operators, or by reading the window again and comparing
  it with the rows last returned. Both give the same delta. The second costs
  the window's count and is used until a count of work requires the first.
- **VIEW-49.** Confirmed deltas are queued at step 4 of the sequencer and
  released after the commit is durable. LABEL-54 sets the frame tick and
  the exception for gesture-driven updates to UI viewers. A delta is
  checked for delivery to its viewer class when it is released.
- **VIEW-50.** A commit that changes nothing a subscriber holds sends that
  subscriber nothing. The outcome of an event is reported by its own
  acknowledgment, and no client learns an outcome by waiting for a delta.
- **VIEW-51.** A subscriber that reconnects presents the positions it
  holds. If the change index reaches back to them, it is sent the changes in
  its key ranges. If not, it is sent the window again.

### Sharing across viewers

A clearance filter does not commute with every operator. Filtering after a
left join, a sort with a limit, or a distinct can hide a row the viewer may
read or return a short page.

| Operator | Computed once and filtered per viewer |
| --- | --- |
| Filter, map, inner join, union | Yes |
| Left join | No. Whether a match exists is decided over the rows the viewer may read. |
| Sort with a window | No. The order is shared as one index led by the label class, and each viewer's window merges the classes it may read. |
| Distinct | No. It is evaluated over the rows the viewer may read. |
| Aggregate | No, unless every contributor is readable by the whole audience. Partials are shared per contribution class, and each viewer combines the classes it may read. |

- **VIEW-52.** A _viewer class_ is the set of viewers for whom a view gives
  the same labeled output: the same readable label classes among the view's
  inputs, the same scope partition, and the same trust context. Sharing
  starts with this conservative definition. A wider one is an optimization
  under VIEW-8.
- **VIEW-53.** A new viewer of a class that is already served reads the
  state that exists. Its first read costs what a repeated read costs.
- **VIEW-54.** The ceiling of a display is checked when a delta is released
  to it (LABEL-8). It is not part of a viewer class, so the number of
  classes does not grow with the number of connected displays.
- **VIEW-91.** One incremental execution engine serves every plan and every
  client kind in an open space (D50). Verified plan code is shared per
  lineage, while instance bindings (`~root`, child instances, and dynamic
  instances alike) load on first demand from `instances` and `bindings` and
  stay maintained in memory. Space-partition rows and their keyed indexes
  live once in the space's memory image (STORE-41); each active viewer
  class layers only its user-partition bindings, `Home` wish bindings, and
  window cursors over that shared base, accounted against the space's
  memory budget (STORE-84) rather than capped by a fixed slot count. Views
  that read wishes, foreign handles, links, titles, file references, space
  membership, or reviewed actions stay maintained in this one engine and
  never park their caches when an upstream wish revision is unchanged
  (VIEW-34) or introduce extra relation scans for feature detection (while
  preserving the declared per-member cost of viewer-dependent sorts and
  filters under VIEW-86 and recomputation where VIEW-9 and CORE-44 allow).
- **VIEW-92.** Foreign instance and row handles stored in loaded rows are
  tracked by an incremental reference-count table updated as rows enter,
  change, or leave, and never by an extra scan of a relation to discover
  handles.
  Release checks for inside links, outside links, and titles
  ([CLIENT-109 to CLIENT-111](09-client-and-rendering.md#links-and-the-title),
  [LABEL-109](08-labels-and-policy.md#observations)) run incrementally over
  only the rows entering or changing in a window delta, while engine
  clients continue to receive the cleared base rows of the window for local
  prediction.
  A bounded event does not load a list merely because its rows refer to
  instances. If the event has no other reason to read their space, it skips
  that read too. The server can still load the list where it cannot bound
  what the event needs. Examples include a rule's event whose argument has an
  instance, a reviewed writer, and a handler that sends an event.
- **VIEW-93.** Every `first` response for a maintained subscription (an
  initial `subscribe` without `once` and a slow-session or gap resync,
  CONN-15, SERVER-18, CONN-18) delivers the subscription's confirmed baseline
  at the current durable positions together with an optional
  `provisional_snapshot` tagged with the subscription's current
  `provisional_rev` whenever the speculative live root (STORE-88) differs in
  that window (and on a reconnect or `CONN-18` resync from a prior position,
  for each cleared `Text` field in the window that changed since that prior
  position, either the committed `span_token` slice coordinate map from
  `STORE-79`'s retained `text_ops` for all versions since that position or a
  `HistoryUnavailable` mark when `text_ops` no longer retains all versions of
  that field since that position or `generation` changed; an unchanged field
  in the same generation has an empty map and is never `HistoryUnavailable`,
  CLIENT-82, CLIENT-114); a one-shot `subscribe` with
  `once` (READ-10, VIEW-10) returns the confirmed baseline alone with zero
  provisional overlay. Maintained subscriptions enter
  speculative updates through `apply_provisional`
  ([Core execution](04-core-execution.md#the-entry-points)) and release
  deltas on the frame tick of LABEL-54 marked `provisional` with
  `(base_positions, provisional_rev)`, after passing the same
  per-viewer-class clearance and display-ceiling checks as confirmed deltas
  (VIEW-49, VIEW-54). No session slot or connection identifier of the
  writer is sent in a `provisional` delta, and a write withheld from a
  viewer emits zero bytes to that viewer (LABEL-35). When a chain seals
  (STORE-89), a session receives a mark-only `sealed` promotion without
  resending row bytes only when it holds `promoted_provisional_rev`, no
  other unsealed provisional overlay remains on the window, and the newly
  committed durable window projection is byte-for-byte equal to what that
  `provisional_rev` delivered; in every other case (including when another
  session's provisional overlay remains active, after a rebase, or for a
  late or resynchronized subscriber), `frame` delivers the explicit
  confirmed delta bytes and any rebased remaining `provisional` overlay.
  When a chain expires or its session ends without sealing, a `reverted`
  delta returns each affected subscription to the durable root's output
  (plus any remaining active provisional overlays). Rules (VIEW-63) and
  durable derived relations (VIEW-20) evaluate against the durable root
  only and never fire on provisional overlays.

### Incremental forms

An incremental form updates an operator's output from a change to its
input. Forms are added one operator at a time, where a count of work would
otherwise grow with a relation's size.

| Operator | Incremental form | State it keeps |
| --- | --- | --- |
| Filter, map, `flatMap` of a row's own values, union | Apply the function to the changed rows | None |
| Lookup, inner join | Probe the other side's index with the changed rows, at the position before and after the batch | None. The store's indexes are the only arrangement. |
| Left join | As inner join, and recheck the no-match mark of the affected left rows | None |
| Sort and window | Match the changed keys against the registered key ranges (VIEW-35) and refill from the index | The rows last returned |
| Group and aggregate | Add and remove contributions in the derived relation | The derived relation |
| Distinct | A grouped derived relation with a count per value | The derived relation |
| Apply | A join between the collection and the sub-pattern's state relation, on the owner column | None |
| A recursive walk | Recompute for the roots a change can reach, through the inverse index | None |

- **VIEW-55.** A change that adds an incremental form covers one operator,
  states the count of work before and after, and passes the recomputation
  test for every composition that uses the operator. No form is added
  because it is expected to be needed.
- **VIEW-56.** An operator keeps no private copy of a relation. Joins and
  walks probe the indexes the store already has.

### Parking

Two things are called parked, and they differ.

A _parked view_ belongs to a space that is in memory. It keeps its state and
the positions it was computed at, and writes do not touch it.

- **VIEW-57.** Reading a parked view compares positions (VIEW-34). If all
  are equal, the stored rows are returned and no row is read.
- **VIEW-58.** If a position differs, the view reads the change index for
  its registered key ranges from its recorded positions. That index is
  ordered by relation, index, label class, key, and position, so the view
  finds its own ranges by seeks and visits the retained entries in them, also
  those older than its position. A range without key bounds grows with every
  change that the store retains. Where it holds many more entries than the
  view missed batches, the engine reads those batches from the batch log
  instead, at most 32 of them. A large batch counts as several. It tests each
  row of the relation that they name, as it was before and after the batch,
  against the range's partition and label class. The rows found are the
  same. For large keys
  (STORE-76), a seek includes the shared prefix at each range boundary and
  compares the full values from `blobs` within that prefix. Changes outside
  the seek in the same relation are skipped. The keys of an index are
  recorded from the time when its first reader names it (STORE-95).
- **VIEW-59.** When the change index does not reach back to the view's
  position, the view becomes cold and is read from the index.

A _space parked on disk_ holds no view at all.

- **VIEW-60.** A park writes nothing for a view (STORE-56). There is no
  checkpoint of operator state, so there is none that can be too small. The
  first read after a wake is a seek in a stored index or a derived
  relation, and it reads pages in proportion to the rows returned.

### Values that are not available

A derived value is a value, or it is _unavailable_ with a reason. A
computation never receives an unavailable value as if it were data.

| Reason | Meaning | Ends |
| --- | --- | --- |
| Pending | A request it depends on is waiting for its response (EFFECT-8) | When the response settles |
| Syncing | A source it reads is not loaded or cannot be reached (XSPACE-1) | When the source answers |
| Refused | The kernel refused a read it depends on: for confidentiality, or because a value does not carry an integrity the reader requires (LABEL-92) | When the state it was decided on changes |
| Error | A computation it depends on failed. It carries a kind, such as a type that did not match, a failed assertion, or a failed effect, and a message that holds no value, schema, or stack | When its inputs change |
| Obsolete | Its source was retired. It may carry guidance on what replaces it | Never, for that source |

- **VIEW-79.** Each expression of a view and each input of a computation
  holds a value or one of these reasons. A reason is not a value of the
  expression's type: it is not stored in a field, compared, or passed to a
  function. A source's refusal and its being unavailable stay distinct
  from zero rows through every operator (LABEL-43, XSPACE-1). Where one
  function computes several expressions of a view, a failed computation
  ends only the expression it is part of. That expression has the reason
  error, with the label of the fault (CORE-58), and so has each variable
  and collection it could have changed. The other expressions keep their
  values, and so do the other properties of an object that one of them is
  part of. A statement that gives no value is part of no expression if it
  changes nothing, such as a call that only checks its argument, or if it
  contains a `throw`, since the statements after it may then not run. In a
  function that computes one row of a list, its failure makes each field
  of that row unavailable, and elsewhere the view. Where the function
  gives its values, every one of them shows that no such statement failed,
  also one that was computed before it. So each takes the branch label
  from after the last such statement (LABEL-30). The plan decides which
  statements are such, not what a collection or a variable holds in a run,
  because that can depend on a private value. A list whose filter, order or
  number of rows is unavailable has the reason in the place of its rows, and
  the rest of the view stays. If the viewer may not learn the reason
  (VIEW-83), the view is unavailable. A fault that no value of the view
  decides alone, such as exhausted fuel, makes the view unavailable. A
  handler, an effect, and a rule fail as a whole.
- **VIEW-80.** A computation one of whose inputs is unavailable does not
  run, and its result is unavailable. With several such inputs the result
  takes the reason that ranks first: error, obsolete, and refused before
  pending, and pending before syncing, and among equals the first in the
  order the inputs are written. A message and a kind travel with the
  reason.
- **VIEW-81.** A _guard_ is the one way an expression reads a reason
  (LANG-92). A guarded computation runs with the input unavailable and
  sees which reason it has. The compiler records, per input path, which
  computations guard it, and all others propagate.
- **VIEW-82.** In a row-set read, a row one of whose required fields is
  refused is a withheld row, and the read's row mode decides: strict
  refuses the read, and `skip` drops the row where the owning schema
  permits (LABEL-40). A row whose required field is pending or syncing
  makes the read pending or syncing, since a row that may yet appear is
  not dropped.
- **VIEW-83.** A reason carries the label of what decided it: the label of
  the request for pending, of the source for syncing, and of the refused
  value for refused. A reason a viewer may not learn is delivered to that
  viewer as refused, with no kind and no message. A guard's answer carries
  the label of the value it asks about, whether or not there is a value.
  Where the viewer may not read the value of an instance's member, the answer
  carries the label of everything that decided this and that the viewer may
  read, as for a wish (DATA-93).
- **VIEW-84.** A handler is not run while its event, or a state input that
  its code uses, is unavailable. Its event is refused, with the reason and
  the input named as LABEL-50 allows. An input that the handler's state type
  lists and its code never uses decides nothing. A handler reads a member of an
  instance when its code gets there, and its event is refused then if the member
  is unavailable. A derived relation stores no row for an unavailable
  result, except as VIEW-85 says for an interface relation, and keeps the
  reason beside the view, so a transient reason
  writes nothing durable.

### Queries that take parameters

- **VIEW-61.** A query that takes parameters is evaluated where its rows
  are, with the parameters and the requested fields sent to it (DATA-52). A
  parameter that selects on a key becomes a key range of an index. The rows
  read and the rows sent are proportional to the rows that match.
- **VIEW-62.** Each binding of parameters is a set of key ranges over shared
  rows and indexes. A binding holds no copy of a relation, and a thousand
  bindings of one view cost a thousand cursors.

### Rules

Work that has to happen while nobody is looking is a declared _rule_: a
trigger query, a handler, the principal it runs as, a budget, and a mode.

- **VIEW-63.** A rule's trigger is a consumer of the query it reads
  (VIEW-40). At step 4 of the sequencer, written rows are matched against
  the rule's key ranges by the mechanism of VIEW-35. A firing comes from
  one of three declared transitions and from nothing else. The first is
  this matching of written rows. The second is a trigger that is gated on
  demand gaining its first consumer while a key it would request has no
  response row ([EFFECT-19](10-effects-and-agents.md)). The third is the
  clock passing a time the rule declared: a schedule's due time (VIEW-71)
  or the boundary of a freshness interval
  ([EFFECT-27](10-effects-and-agents.md)). In the second and third cases
  the server host submits the firing as an event of the rule's principal,
  and the subscription or the tick itself writes nothing. No caller hands
  the engine a change and asks it to fire, and a change to a relation the
  trigger does not read fires nothing.
- **VIEW-64.** The mode is one of two. A rule that fires _for each
  occurrence_ is tested against each event's writes, and fires once per
  event that matches. A rule that fires _for the latest state_ is tested
  against the batch's combined change and fires once. Its handler reads the
  current state, and the number of times it fires for several changes is not
  part of its meaning. A matching change that commits while a firing of the
  same rule for the same key is still waiting to run adds no second firing.
  Because the number of firings depends on how changes were batched, the
  handler of a latest-state rule has to give the same state however often
  it runs: the compiler refuses one that reads a field it writes, or that
  creates a row on each firing, and an author who needs to count uses the
  mode that fires for each occurrence.
- **VIEW-65.** A firing is an event. It is written, without an outcome, in
  the transaction of the commit that caused it (STORE-19), so a crash
  between that commit and the firing neither loses it nor repeats it. It
  enters the sequencer when that commit is durable, and it does not wait for
  a tick (LABEL-56). When a space opens, the firings that have no outcome
  are queued again, in ingress order, before any new event is admitted.
- **VIEW-66.** Within a batch, firings are ordered by the ingress identifier
  of the event that caused them, then by rule. The order does not depend on
  how the events were batched.
- **VIEW-67.** The rule's principal, and whoever installed the rule, are
  checked for access at each firing against current policy and current
  grant positions. A rule whose principal lost access does not fire, and the
  refusal is recorded. Whether a rule is halted is the result of this check
  and is not a stored status that can disagree with it.
- **VIEW-90.** A rule states the principal it runs as in one of two ways: a
  principal, or that of an _issue_ (LANG-136), which only the rule of an issue
  has (PLAN-105). An event of a space-scope `once` call belongs to no person.
  It runs as the creator of the instance (LIFE-84), whoever made the commit
  that caused it. That includes a person who may only send events to the space.
  What such a person causes is limited by the rate of their events (SHARE-17),
  by the bound of their own rows (SHARE-25) and by the budget of the rule
  (VIEW-69), which all people share. The rows that an event of the creator
  writes have the creator as their author and do not count as the person's. The
  server evaluates and runs an event of the creator in a session of its own,
  which has the rights of the creator acting with no delegation, belongs to no
  connection, and serves only this. That holds as well for an instance that a
  delegate made, whose creator is the person it acted for, and after the
  delegation has ended. The event's record then holds no signer and no
  delegate. A request that the event reads (LANG-150) is made as the creator
  too, and none is made for a creator who has lost access. An event of a
  user-scope call ([EFFECT-61](10-effects-and-agents.md)) has the principal of
  the user it fires for: the one whose commit caused it, or the one whose
  session's read caused it, in which case the firing is recorded with that
  session's principal as an event of that session is. A reader's commit also
  evaluates these calls. Opening a page alone sends none of them for a reader.
  Each write needs the role for its scope or the handler's declared role.
  A creator who still belongs to the space but lacks the role for a write
  leaves the call pending. A higher role evaluates it again.
  An event of an `agent` call (LANG-137) has the
  principal of the person whose event began the chain that made it due, because
  a run works for one person. For this the chain goes on through the events and
  the answers that an event leads to, also through those of the creator, while
  VIEW-70 counts from each model or service answer anew. A run of an agent
  keeps the count when the harness records its result. Where a rule or one of
  its events waits for a request, the host records who began the chain. The
  answer makes `agent` calls due for that person and not for the creator.
  An evaluation starts every `agent` call due in the instance for one person,
  including calls somebody else's event made due that have yet to start. Where
  several people's chains wait for one answer, that person is the first of them
  who may write. If this person waits for the answer in several sessions, one
  without limits counts before one with limits. The answer to a request that
  only a view reads begins a chain for the viewer, with their session's
  limits. A grant to read as another person can cover the request to the
  service (EFFECT-23). Only the viewer can act on its answer (IDENT-24).
  A merge (LIFE-23) makes the requests of the branch's events anew, within
  the limits of the session that merges. If a delegate wrote such an event, or
  somebody else did than the person whose limited session merges, the answer
  makes nothing due for its author, because the branch does not record these
  limits. The next act of somebody who may write makes it due.
  A harness takes a run, and records its result, in a session of the person
  whom the run works for and with verbs that need the role `writer`. A reader's
  act has no request allowance.
  An `agent` call due for the reader records a `budget` refusal and starts no
  run. A sender's act leaves the call for the next evaluation by a writer.
  The record that fixes the principal (LABEL-99) is the record of the
  instance's creation, or the causing event's own record, beside which the
  firing is written (VIEW-65), so no party chooses it afterwards. The check of
  VIEW-67 is made for that principal when the firing runs. A person whose
  access ended between the write and the firing causes a refusal, which is
  recorded. An event of an `agent` call that the budget held back (VIEW-69) then
  reads as an error. The error is `budget` for a reader whose run comes due,
  `role` where the person has lost their role, `policy` where they may no longer
  read the instance, and `session` where the person still has access and only
  an `acts-for` link of the session that caused it has expired or was revoked
  (IDENT-20), or its limits are not known. The error has the label of the
  event, so it tells this to those who may see the event. An event of a
  user-scope call is not refused then. The next act
  or read of the same person sends it, but not while an open session whose read
  caused it waits to send it. A page that reads the call meanwhile evaluates it
  again when the budget renews, so it sends the event if the other session has
  ended by then. Where the instance's creator has lost membership in the space
  or access to the instance, an event that would run as the creator is refused at
  the next evaluation that a person who may read causes and in which the trigger
  has the event for that person. The call then reads as the error
  `creator-lost-access`, labeled with the trigger. The error tells whoever reads
  the call that its creator has lost access. It needs no label for that, because
  everyone who reads the space may read its member list (SPACE-16). As after
  every refusal, that key sends nothing more, and events under other keys are
  sent once the creator has access. An event that runs as the creator does not
  depend on the act that caused it: where it was held (VIEW-69) and its retry
  does not send it, or a newer change in another space replaced the one that
  caused it, the next evaluation of the instance sends it. Where the causing
  event of a person's firing came from a session with an `acts-for` link, the
  firing is bound by that chain as the event was (IDENT-14) and records the same
  delegate (IDENT-16). The same holds for what the answer to a request makes
  due, where an event of such a session made the request or a rule made it
  because of that event. A session that covers only some spaces, roles, verbs
  or reads counts as one with an `acts-for` link here. The events of a branch
  are an exception: the branch records the delegate of an event and no other
  limits, so what a merge of them makes due has the limits of a delegate only.
  The linked device of a person does not, because it may do as much as they do
  (IDENT-10). The server stores the limits of the session, and which
  delegations it had, but no key and no signature. They hold for a retry, after
  the session has ended, and after a restart, until an `acts-for` link of its
  chain has expired or was revoked. While the server cannot tell whether one
  was revoked, the firing waits, and the events that run as the creator do not.
  The person's own access is checked when the firing runs. A server that cannot
  read the stored limits sends nothing for that session.
  A firing can read the exports of another instance after the tab closes.
  For an act with no session limits the server uses a session of its own for
  the person. It keeps no device link. Unlinking the device or letting the
  link expire does not end this work.
- **VIEW-75.** A rule's handler is a handler. It reads through indexes and
  the memory image as any handler does, and every row it writes or removes
  passes the commit check, the write admission, and the fuel bound that an
  event from a person passes.
- **VIEW-68.** A firing carries the label of everything that triggered it,
  including a trigger that a later change in the same coalescing window
  canceled. The owner has ruled this
  ([Rulings needed](08-labels-and-policy.md#rulings-needed)). Where the
  trigger query is evaluated one row at a time (VIEW-110), what triggered the
  event of a row is what was read for that row.
- **VIEW-69.** A budget is fuel and effect requests per interval, kept per
  rule and per label class of the trigger, so firings on confidential rows
  cannot use up the budget of public ones. The budget is checked before the
  handler runs. A firing over budget is held until the budget allows it, and
  its handler does not run meanwhile. Every run is charged, including one
  that faults or is refused. The refusal of a held firing is charged as a run
  too, and waits for the budget in the same way. An evaluation charges the
  firings that are due before the refusals. A held firing is recorded and is
  visible to whoever installed the rule.
- **VIEW-112.** The events of issues (VIEW-90) are sent in rounds, so that a
  long list does not keep the other users of its space waiting. A round has the
  turn of its space and can take other turns that its rules need (SERVER-62).
  A rule sends at most one allowance (VIEW-69) for each
  label class in a round, also where the round lasts longer than the interval.
  A round that a commit or a read asks for sends all of that. Nobody waits for a
  round that a change in another space causes, or that sends held events. Such a
  round checks between events how long it has spent sending them. Its budget
  is four times the time of its other work, such as trigger queries, with a
  minimum of 50 milliseconds and a maximum of 500 milliseconds. A rule in an
  instance that the round reaches can send one event even after that budget.
  The next round starts with the first instance that the last one skipped.
  The spaces are free between rounds for at least as long as the evaluation.
  After a change in another space, an event that runs as a person does not wait
  for another round, because a later change would refuse it (VIEW-95). An event
  that an earlier change left can make one due that runs as a person. That one
  runs as the person who made the last change.
  If the server stops between two rounds, it sends the rest after its start, and
  no event twice. The rest of the events that a read asked for is sent when the
  person reads again.
- **VIEW-95.** Where the trigger query of an issue (VIEW-90) is refused, or its
  rows cannot be loaded, the rule fires nothing.
  The operator's instrumentation receives the space, the plan, the rule, and
  the cause: the bound of CALL-29 that the query passed, the kind of refusal,
  or that the rows could not be loaded. While the space is loaded this is
  reported once for each rule and principal, until the query succeeds or the
  plan or the cause changes. Work that runs for a person without a session that
  can load every input is reported on its own. Where a commit of the same space
  asked for the evaluation, the record of that request says that it failed.
  An input that is pending or syncing (VIEW-80), or a wish without a match, is
  not a failure: the rule waits for it. The same holds where the trigger query
  or the handler reads a home that this server holds and cannot read now,
  whatever asked for the evaluation. The store keeps that the events are due, as
  it does for those over a budget (VIEW-69), and the server tries them again
  when it next tries to open the home. The refusal of a held event does not wait
  for a home. Where a change of another space asked for
  the evaluation, a space that the rule or its handler reads and that is
  occupied with other work is not a failure either. The rule is evaluated again
  once that space is free. If the changed space has a later change that asks for
  the same evaluation by the time the rule runs, the earlier one no longer sends
  an event that has the principal of a person. It is as if the later change had
  come before the evaluation began. The next evaluation that somebody who may
  read causes sends what is due for that person (VIEW-90). Where the later
  change is by somebody who may not read the space of the rule, the event
  waits for the next change by a person who may. An event of a person that the
  budget still holds back (VIEW-69) is not sent any more. It is refused as the
  budget allows, and its call then reads as the error `unavailable`. A rule that
  still has to read the changed space waits too while that space is sealed for a
  move. If that space leaves the server, the next evaluation with another cause
  sends what is due. Any other space that is sealed, or that has left the
  server, is unavailable to the rule, which runs without it: a trigger query
  that reads that space sends nothing yet, and the event of a handler that reads
  it fails and is not sent again.
  The bound a query passes can depend on rows that a person may not read, so
  anyone else learns of the failure only as LABEL-34 allows.
  A row that fails on its own (VIEW-110) is reported in the same way, without
  naming the row, and the record of the request says that the rule ran. A row
  that passes a bound is reported for one principal only, where the rule does
  not run again for another one because nothing that it reads has changed.
- **VIEW-110.** A trigger query that sends an event for each row of a stored
  collection is evaluated one row at a time, where the event of one row cannot
  depend on another row. This holds where the call is in the callback of a
  `map` or a `filter` over the collection or over a `filter` of it, where these
  callbacks read only their own row, single rows found from it, single values,
  and lists in a way that does not depend on the row, as `s.topics.length`, and
  where the call belongs to the row, so that no two rows can send under one key
  (LANG-136). What does not depend on the row is computed once, before the rows,
  with the fuel of one row. An event carries the label of its row and of that
  part, and a failure of that part stops the events of all rows. A row that the
  principal of the rule may not read, that faults, or that reaches a bound sends
  nothing. This is the same where the page leaves out such a row (LABEL-40).
  Every other row sends its event all the same, in a first run, after a change
  of a single value, and in a retry. Each row has the whole fuel of the rule's
  budget, however many rows the collection has. So whether a row sends its event
  depends on no other row. The rows take turns. One evaluation stops once the
  rows that it took have used the fuel of eight budgets, and a later one goes on
  with the next row. The common rows, whose existence everyone who may read the
  collection may know, take turns apart from the other rows, and each of the two
  groups has the fuel of four budgets. So rows with fewer readers never delay a
  common row. What a row costs can delay the rows after it in its own group.
  A commit has its first turn at once. Before each later turn, the space has ten
  times as long for other work as the last turn took. A commit whose rows did not
  all have their turn stays recorded until they had it. After a restart, its turns
  cover the whole list again. An event that was sent is not sent again.
  A retry (VIEW-69) that evaluates a row and gets no event for it no longer
  holds the row's event, whether the row failed or has no event to send. The
  next commit after which the row has an event sends it, as after a failure in a
  first run. An event of a person that was held for a change in another space is
  refused instead.
  In every other case the query is evaluated as a whole: after a sort, a
  window, or a `flatMap`, where a callback reads its row's index, the array, a
  value of another instance, or a list in a way that depends on the row, and
  where an exported list uses a constant that is computed before the `map`. One
  failure then stops the events of all rows, and each event carries the label of
  everything the query read.
- **VIEW-111.** Where a trigger query is evaluated one row at a time, a commit
  evaluates the rows whose event it can change. These are the rows that it
  wrote, and the rows whose `once` call or model request it answered. A row that
  the writer may not read is evaluated again after every commit, because the
  writer can become able to read it. The same holds for a row whose event
  waits for the creator to gain the role required for a write (VIEW-90).
  A row whose model request waits for the rate limit is evaluated again when
  the next requests can be sent. A commit
  evaluates all rows if it changes anything else that the query reads, such as a
  single value or a row that rows of the collection refer to. It also evaluates
  all rows where a clock, a wish or another instance can change an event. Where a
  row can refer to another row of the collection, or the rows share a value
  computed from the collection, it evaluates all rows if it changes a row of the
  collection. A row belongs to the commit that changed it last, and its event
  runs as the writer of that commit.
- **VIEW-70.** An event carries the number of rule firings between it and
  the gesture, response, or schedule that started the chain. The engine
  sets that number when it creates the firing. A firing past 32 is refused
  and recorded. Its error says when the count starts again. Each session of a
  harness run or its children states the count of the request in `open`.
  The server counts from there for the session's acts. It counts from zero
  for a session without a count. The count limits unintended chains. A
  caller can state a lower number, so the limit does not bound deliberate
  work. A local act starts from its own count even if another space has a
  change waiting. Recording the answer of
  an `agent` run continues the chain from the firing that made the request.
  The server keeps the request and the depth with the waiting evaluation,
  including across a restart. A model or service response starts a new count.
  A change that wakes a rule in another space passes its number on, so a
  chain through several spaces has the same limit. A chain of calls between
  spaces counts one step per crossing. The server records the count with the
  call, so a restart cannot start the count over. A call past the limit
  receives `budget`. An evaluation reads the
  last state of every space that it watches. If changes of other spaces wait,
  it counts from the least number among the change it runs for, the earlier
  ones of the same space that this change replaced, and those that arrived
  after it.
- **VIEW-71.** A rule with a schedule records the time it is next due. When
  its space parks, that time and the spaces its trigger watches are written
  to the directory of parked spaces (STORE-60), so the rule fires in a space
  that has nothing in memory.
- **VIEW-72.** A trigger query can read other instances of its space, and
  another space, as
  [Across spaces and servers](12-across-spaces-and-servers.md) describes. A
  commit makes the server evaluate the calls (LANG-136) of the instance that it
  changed, and the space-scope calls of every instance that reads this one,
  also where it does so through what a third instance shows. For this the
  server keeps, for each space-scope call, the instances that its last
  evaluation read. It evaluates a call that has not run since the space was
  loaded as if the call read every instance, so a restart loses no event. An
  instance that reads several changed instances is evaluated after them, and
  once. What an event of such an evaluation changes is followed in the same
  way. These events belong to one chain across the instances (VIEW-70), and the
  person who began it stays the same (VIEW-90). Past the limit of VIEW-70 the
  next commit finds the events that are due.

### Counts

- **VIEW-73.** Rows read, rows decoded, index seeks, rows sent, and bytes
  sent are counted at the store's binding and at the core's entry points,
  outside the operators. A count of rows read includes every row that was
  decoded on the way to an answer, whether it came from a table, an index,
  or a derived relation.
- **VIEW-74.** Each view's counts, for the first read, the read after a
  relevant write, the read by a new viewer, and the repeated read, are
  asserted at 100, 1,000, and 10,000 rows of the relation and of unrelated
  history (TGT-21).
- **VIEW-94.** A read, or an evaluation of a maintained view, that uses
  more than a stated share of a bound of
  [CALL-29](20-invocation-and-outcomes.md#what-an-outcome-holds) completes
  and is reported: the plan, the view, the bound, its value, and the
  amount used. The share is a constant of the deployment, proposed at
  80%. The amount a view uses depends on the classes its viewer may read,
  so use is counted for each viewer class. The report is a count of work.
  It carries the label of the rows it counted, goes to the operator's
  instrumentation, and reaches any other reader only as LABEL-34 allows.
  A view is reported once for each bound and viewer class until its use
  falls below the share again, and not once for each evaluation.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A slow read goes on after its reader has left, and every save of the space waits for it | VIEW-41 | T-VIEW-31 | |
| Somebody gets a view that was evaluated outside the turn after losing the right to it | VIEW-113 | T-VIEW-33 | |
| A window over the rows that hold one value of a field reads every row with that value and sorts them, so its time grows with the rows of that value | PLAN-101, STORE-6, VIEW-14 | T-VIEW-26 | [Floors for a mirrored store](../../history/development/performance/2026-12-14-mirrored-store-floors/README.md) |
| The newest row of each group is computed by grouping every row of the relation at each read | VIEW-88, VIEW-89, LANG-128 | T-VIEW-26 | [Floors for a mirrored store](../../history/development/performance/2026-12-14-mirrored-store-floors/README.md) |
| The compiler accepts an aggregate that feeds a window, the aggregate publishes nothing downstream, and the view returns no rows | VIEW-9, VIEW-30 | T-VIEW-4 | B-089 |
| A window keeps a capped set of candidates. After the candidates are lowered or removed, the view reports a wrong winner or nothing, and a viewer who cannot read the first candidates gets a wrong answer. | VIEW-14, VIEW-15, VIEW-60 | T-VIEW-2 | B-090, C-130, A-009, A-136 |
| A per-user view reads a relation through a helper or a second branch, a write to that relation does not invalidate it, and it stays stale until a restart | VIEW-5, VIEW-31, VIEW-32, VIEW-35 | T-VIEW-3, T-VIEW-13 | B-091 |
| The first read of a window, the read after a write, and a new viewer's first read each scan and evaluate the whole relation | VIEW-14, VIEW-18, VIEW-53 | T-VIEW-5 | B-092, C-124, C-123 |
| No view is maintained in the running system, because the host takes and at once releases its hold on every view | VIEW-40, VIEW-41 | T-VIEW-10 | C-119 |
| A view's output is rebuilt from operator state, per viewer, on every read that misses a cache | VIEW-36, VIEW-44, VIEW-48 | T-VIEW-6 | C-120 |
| A subscriber is sent the full result after every event | VIEW-46 | T-VIEW-9 | C-121 |
| Every viewer's cached result is dropped by any write to a relation the view reads | VIEW-35 | T-VIEW-5, T-VIEW-7 | C-122 |
| Each scan holds the whole relation in memory, once per view and per parameter binding | VIEW-44, VIEW-56, VIEW-62, STORE-41 | T-VIEW-17 | C-125 |
| After every commit the engine visits every row of a maintained view's state to recompute an expiry bound, so the cost of a commit grows with the view | VIEW-36, VIEW-38 | T-VIEW-6 | C-126 |
| A parked view's catch-up reads every change to the relations it reads, including changes outside its keys, and the test that claims otherwise writes its unrelated changes to another relation | VIEW-58 | T-VIEW-7 | C-127 |
| A relation read inside a function forces a full rebuild on any change, or is loaded whole before the function runs | VIEW-5 | T-VIEW-3, T-VIEW-17 | C-128, A-020 |
| A checkpoint stores base rows, so a wake decodes and evaluates the whole view while the reported count says one row | VIEW-60, VIEW-73 | T-VIEW-16, T-STORE-12 | C-129, C-114, A-009 |
| A contribution is stored under a key that depends on which viewers are registered, so a removal after a new viewer arrives finds nothing and is dropped | VIEW-24, VIEW-26 | T-VIEW-11 | C-131, A-154 |
| A clearance decision cached with view state is used after the policy changed | VIEW-37 | T-VIEW-19 | C-132 |
| The recomputation test is one scripted scenario on a store production does not use, and covers no composed query, restart, revocation, or parked catch-up | VIEW-8, VIEW-12, VIEW-22 | T-VIEW-1 | C-133, A-355 |
| A read from another space is fetched whole on every query | VIEW-31, VIEW-61 | T-VIEW-17 | C-134 |
| A planner counts a table by scanning and decoding it | VIEW-13 | T-VIEW-14 | C-135 |
| A second query path for statements exists beside the one the runtime uses, reads fields by position, and is the one the tests exercise | VIEW-6 | T-VIEW-1 | C-136 |
| A fast read is reported that is a repeated read of a per-viewer result cache | VIEW-18, VIEW-74 | T-VIEW-5 | A-011, A-243 |
| An operator that collapses rows emits a row that depends on arrival order, and drifts from recomputation | VIEW-1 | T-VIEW-12 | A-013 |
| A clearance filter is applied after an operator it does not commute with, and hides a readable row or returns a short page | VIEW-52, the sharing table | T-VIEW-1, T-VIEW-12 | A-042 |
| An incremental sum over floating-point values drifts when contributions are removed | VIEW-25 | T-VIEW-11 | A-043 |
| A join keeps its own copy of both inputs | VIEW-56 | T-VIEW-17 | A-044 |
| A row-set check on a join reads the policy of the relation the query starts from and not of the joined one | VIEW-7 | T-LABEL-13 | A-003 |
| A query degrades to a scan with no notice to its author | VIEW-11, VIEW-17 | T-VIEW-4 | A-062 |
| A faster row encoding is expected to meet the read targets without any maintained state | VIEW-14, VIEW-20 | T-VIEW-5 | A-027 |
| Per-viewer display ceilings enter the classes that operators share, and the classes multiply with the viewers | VIEW-54 | T-VIEW-8 | A-019 |
| A change in a user partition never reaches the views that read it | VIEW-21 | T-STORE-3 | C-107 |
| A left join cannot tell that no row matched from a matched row whose fields are empty | VIEW-3 | T-VIEW-12 | B-099 |
| A rule fires on a change a caller pushes in, without comparing the change's relation with the rule's trigger | VIEW-63 | T-VIEW-15 | C-139 |
| A firing over budget still runs its handler, and neither it nor a faulted run is charged | VIEW-69 | T-VIEW-15 | C-139 |
| A collection grows until its rule's trigger query passes a bound, the rule never fires again, and nothing reports it | VIEW-95 | T-VIEW-15 | |
| A rule takes another space that is occupied for a moment for a refusal, and never fires for that change | VIEW-95 | T-VIEW-15 | |
| A change in another space makes a long list send its events, and neither space answers anybody until the last one is sent | VIEW-112 | T-VIEW-32 | |
| A filter that keeps few rows runs its function for every row of the relation, or a faster way shows by its fuel or its refusal whether a private row matches | VIEW-114, VIEW-8 | T-VIEW-34 | |
| One row of a shared list that a writer may not read, that faults, or that is expensive stops the events of all rows, or shows in the event of another row | VIEW-110 | T-VIEW-30 | |
| Storing the answer to each of many rows evaluates all of them again, so the work grows with the square of their number | VIEW-111 | T-VIEW-30 | |
| Changes to one key coalesce only when they arrive in one call, and the depth of a chain is whatever the caller says | VIEW-64, VIEW-70 | T-VIEW-15 | C-139 |
| Pending firings are kept in a journal that a second engine over the same store overwrites, so firings are lost and an identifier is reused | VIEW-65, STORE-13, STORE-19 | T-VIEW-15, T-STORE-4 | C-139 |
| A rule reported as halted fires again, and a rule's writes and removals skip the checks a handler's writes pass | VIEW-67, VIEW-75 | T-VIEW-15 | C-139 |
| A sorted window breaks a tie by row identifier where JavaScript's stable sort keeps the input's order, so the author sees another row | VIEW-2 | T-VIEW-21 | D-007 |
| A one-shot read is said to write nothing durable, and a `skip` read owes a durable audit record | VIEW-10 | T-VIEW-22 | D-008 |
| A window led by confidentiality alone walks rows whose existence is withheld, a mixed-class ranking reads every group, a partial keeps one integrity that a removal cannot restore, and a lookup inside a filter forces a scan | VIEW-14, VIEW-30, the key of a grouped derived relation, VIEW-5 | T-STORE-24, T-VIEW-23 | D-022 |
| A latest-state rule that counts gives different totals when the same writes arrive in one batch or in two | VIEW-64 | T-VIEW-23 | D-010 |
| A view that reads a wish, a link, a file reference, membership, or a dynamic instance disables its demand cache or falls back to a full-relation scan, or evicts active viewer classes at a small fixed slot cap | VIEW-31, VIEW-91, VIEW-92 | T-VIEW-28 | |
| Discovering foreign references scans every row of a loaded relation on each turn, or link projection withholds confirmed base rows from predicting clients | VIEW-92 | T-VIEW-28 | |
| Each event loads the rows that refer to another space and reads that space, although its handler reads neither | VIEW-92 | T-VIEW-28 | |
| A view's work grows with its data until it reaches a bound, and the first report anyone receives is the error every viewer sees | VIEW-11, VIEW-94 | T-VIEW-29 | [Comparison with a backend that reruns queries](comparison-with-a-rerun-backend.md#3-warn-before-a-bound) |
| An unsealed speculative micro-frame triggers a durable rule or writes a durable derived relation before its batch signature arrives | VIEW-93, STORE-88 | T-VIEW-28 | |

## Tests

Every test here runs against the file-backed store (STORE-1), in the native
build, and, where the browser evaluates the view, in the WebAssembly build.

- **T-VIEW-1. Recomputation.** For every view of every workload plan and
  for generated queries, after every event of a generated sequence, the
  view's rows, order, labels, and refusals equal the recomputing
  evaluator's, for every viewer class. Sequences include inserts, updates
  that move a row across a window's edge, removals, a change of a row's
  label, a write to a relation read only through a reference or a helper, a
  grant and a revocation, an expiry, a date change, a second viewer of a
  served class arriving, a park and a wake at every point, and a restart.
  Sizes include one more than every bound the implementation has.
- **T-VIEW-2. No capped window.** A top-1 window over 257 rows with scores
  0 to 256. The 256 highest are lowered below zero, the space is parked and
  woken, and the view returns the row with score 0. A top-3 window over
  1,000 rows returns the right three after the top 300 are removed, for a
  viewer who may read every row and for one who may not read the first 256.
- **T-VIEW-3. Indirect inputs.** A per-user list filters on a membership
  relation it reads through a helper function. A membership row is added in
  another session. The list shows the new entry without a refresh or a
  restart.
- **T-VIEW-4. Every accepted composition.** Each pair and each triple of
  operators the verifier accepts, including an aggregate feeding a window
  and a window feeding a left join, passes T-VIEW-1 or is listed as VIEW-11
  says. No accepted composition returns an empty result where rows exist.
- **T-VIEW-5. Three reads.** For a window of 50: the first read with
  nothing cached, the read after a relevant write, and a new viewer's first
  read each read a number of rows proportional to 50, at 100, 1,000, and
  10,000 rows of the relation and of unrelated history. A repeated read is
  reported apart from them.
- **T-VIEW-6. Commit cost.** One-row commits against a maintained grouped
  view and a maintained window take the same work at 1,000, 10,000, and
  100,000 rows of view input, with rows that carry expiries.
- **T-VIEW-7. Parked catch-up.** A parked view over rows with one key
  value. 10,000 rows with other key values are written to the same
  relation, and 50 rows with its key. Reading the view reads a number of
  rows proportional to 50. With no relevant change it reads none.
  In a range of 20,000 rows without key bounds, random gaps of up to 12
  batches give the rows that the change index holds, also where a row
  enters, leaves, moves, or changes its class or partition. The work is less
  than half of a read of the range. The rows are also the same for 32
  batches, and where the view reads the index: for 33 batches, for one batch
  of 2,000 rows, and after a trim of the log.
- **T-VIEW-8. A new viewer.** A second viewer of a served class subscribes,
  as another principal on another session. No relation is scanned and no
  state is built. A commit that changes the view then evaluates it once
  for both viewers, by count. One hundred connected displays with
  different ceilings add no viewer class.
- **T-VIEW-31. A reader that leaves.** A session leaves while its view is
  evaluated, at each statement of the evaluation in turn. No message is
  sent and no subscription is kept, and the next read of the view gives
  every row, also of a view over three spaces. A save that waits for the turn
  then commits, and a second session gets the whole view. The rules that wait
  in a space run whole when a view opens it whose session leaves.
- **T-VIEW-33. A view outside the turn.** The evaluation of a view under
  VIEW-113 is stopped at each question that it asks, one after the other. A save
  that commits there does not wait and does not reach the view. A reader who is
  removed there gets nothing. When the reader's role or the installed plans
  change, the view is evaluated again. A result is dropped for a label that the
  reader may not see, a row with another owner, a time limit that has passed, a
  commit that the log no longer has, and a restored space. With
  `CF_CHECK_LOADS=1`, a read in the turn and a successful evaluation on
  a copy within the same second give the same result.
- **T-VIEW-9. Deltas.** A subscriber that applies every delta holds what a
  fresh read returns, after each event of T-VIEW-1's sequences. Bytes sent
  for a one-row change do not grow with the window's count or the
  relation's size. A commit outside the window sends nothing.
- **T-VIEW-10. Demand.** A view with a subscriber is maintained until the
  subscriber leaves. A commit to a relation with no consumer does no view
  work, by count. A session that disconnects is removed. Memory after the
  last consumer leaves and the grace period ends returns to the level before
  the first arrived.
- **T-VIEW-11. Aggregates.** Seventy rows in seventy contribution classes
  are counted, a second viewer arrives, one row is removed, and each viewer
  reads 69. Removing the last contributor of a class removes its clause from
  the group's label. A removal the derived relation does not hold faults
  and rebuilds. A sum of decimals returns to its earlier value after a
  contribution is added and removed. A derived relation equals its rebuild
  after a crash at each fault point.
- **T-VIEW-12. Left join and distinct.** A left join reports no match for a
  viewer who may not read the only matching row, and a match with empty
  fields is distinct from it. Distinct gives the same rows for every
  permutation of the order its input changes arrive in.
- **T-VIEW-13. The input set.** A plan whose declared input set omits a
  relation that one of the view's functions reads is rejected by the
  verifier. So is one that omits the next expiry where the rows read carry
  one, or the position of a mirror the view reads.
- **T-VIEW-14. Reordering.** Generated queries return the same result with
  each rewrite on and off. No plan choice scans a relation to count it.
- **T-VIEW-15. Rules.** Per-occurrence firings of a batch equal those of
  the same events committed one at a time, in the same order. A
  latest-state rule fires once for a batch, and once for an insert and a
  removal of one key committed in two batches while its firing waits. A
  write to a relation the trigger does not read fires nothing. The process
  is killed between a triggering commit and its firing, the space is opened
  by a new process that admits a new event first, and the rule fires
  exactly once with an unused ingress identifier. A rule's output fed back
  to its own trigger stops at the limit. With a budget of 6 and a handler
  that costs 5, fifty triggers run the handler once per interval and charge
  every run. A rule whose principal lost access does not fire, and fires
  again only after access returns. A rule's write that the commit check
  refuses is refused. A budget used up by confidential firings does not
  delay a public one. A scheduled rule fires in a space parked on disk. A
  trigger query past its fuel fires nothing, and the record of the
  evaluation says that it failed. Two such commits give one report, which
  names the bound, and another rule of the same plan still fires. A rule
  whose source is occupied when the source changes fires once the source is
  free, and so does one whose handler reads an occupied space, also where the
  space of the rule is sealed for a while before that. Where another person has
  changed the source by then, an `agent` call runs for that person alone. A
  space that leaves the server, or is sealed for a move, while the rule waits
  does not stop the rule. If the source itself is sealed meanwhile, the rule
  fires once it is open again.
- **T-VIEW-16. Counts are real.** The counts a read reports equal those of
  instrumentation at the store's binding. A read after a wake counts every
  row it decoded.
- **T-VIEW-17. Parameters.** A bound query over 10,000 rows with two
  matches reads and sends two rows. A thousand parameter bindings of one
  view hold one copy of its relation. A two-hop walk over 2,000 loaded rows
  makes no call into SQLite and copies no relation.
- **T-VIEW-18. A cold read leaves nothing.** A one-time read over 1,000
  rows writes nothing durable and registers nothing, and the heap after it
  equals the heap before.
- **T-VIEW-19. Revocation.** A grant is revoked while a view that depends
  on it is maintained, parked, and cold. In each state the next read and
  the next delta reflect the revocation.
- **T-VIEW-20. Time.** A view that reads the date changes at the bucket's
  edge with no write. A row with an expiry leaves every maintained window
  and every parked view that holds it at its expiry. Two viewers in
  different time zones do not share a binding.

- **T-VIEW-21. Stable order.** A collection in the order [b, a] whose two
  rows have equal scores is sorted by score and windowed to one row. The
  result is b, as in plain JavaScript. After a is moved before b the result
  is a. Both hold with each rewrite on and off, for a window taken before a
  join, and for a cursor that resumes between the two.
- **T-VIEW-22. Audit of a one-shot skip.** A one-shot `skip` read that drops
  a contributor is followed at once by a kill and a restart. Its audit
  record is present. A one-shot read that drops nothing wrote nothing.
- **T-VIEW-24. Unavailable values.** For each of the five reasons, a
  computation that reads the value does not run and its consumers three
  levels down are unavailable with the same reason. A guard on the first
  level runs and sees the reason. With two unavailable inputs the result has
  the reason VIEW-80 ranks first. A handler with an unavailable input is not
  run and writes nothing. A row-set read over a refused field is refused
  when strict and drops the row under `skip`, and over a pending field is
  pending. A pending result writes nothing to the store. A reason whose
  label the viewer may not read arrives as refused with no message. In a
  view, a value whose computation throws shows nothing, a guard on it sees
  the error, and the other values, including those of other rows, are shown,
  also where the failed computation gives no value to its row.
  A list that the failed computation only read keeps its value, and one that
  it could have changed is unavailable, also where it was reached through a
  record. A child one of whose inputs failed is not shown, and a parent shows
  a child's other exports. A viewer who may not read what the computation
  read is told the same whether it throws or not. A press that sends the
  failed value is refused.
- **T-VIEW-27. The principal of an issue.** A pattern issues an event once for
  each row of a list in the space scope. Its creator and another writer each
  add a row, with no subscription open: each event has the creator as its
  acting principal and no signer. So does the event of a row that a sender adds,
  also where the budget holds it and the sender has left the space before it is
  sent. An `agent` call for that row, and a call in the user scope, starts
  nothing for the sender. The `agent` call starts when a writer adds the next
  row, and works for the writer.
  A row that only its writer may read sends nothing, and one that only the
  creator may read sends an event whose result no other member reads. The
  creator's role is revoked: a row that a sender adds sends nothing, and the
  next row of a writer gives a refusal for both that is recorded. Their calls
  read as `creator-lost-access` for every reader, one who joined later
  included. The
  role is granted again: the row after that sends its event. Two people each
  make an instance, and each instance's events have its own creator. A member
  who may not read an instance changes a row in another space that the instance
  reads: its event is sent. An event is held, and its retry fails, or a newer
  change replaces the one in the other space: a later evaluation sends it.
  Fifty rows added in one event send fifty events, and one batch of fifty
  events does the same. A crash between a commit and its firing, and a replay
  of the log, each leave one event for each row. A change of the event under
  the same key sends nothing, a change of the key sends one, and a row removed
  and brought back by an undo sends none. With the call in the user scope, two
  people who each add a row each have one event, with that person as its acting
  principal, and each person's partition holds one value. A person whose role
  is revoked after their write and before the firing causes a refusal that is
  recorded and no write. A row added through a session with an `acts-for` link
  gives a user-scope event that records the delegate. The event is admitted
  also if the delegation covers only the verb that added the row (IDENT-14). A
  firing carries no evidence of a gesture, and a verb that requires it refuses
  the event. A user-scope issue sends nothing for
  a person who has neither written nor read. It sends one event for a person on
  their first read, as that person, and none on their second read or on another
  person's read or write. Each person's marker is in that person's partition.
  Opening a page sends the calls of its lists too. A person who may only read
  sends nothing by opening it, and no refusal is recorded. They send the event
  when they open the page after they may write.
- **T-VIEW-25. Concatenation.** `older.concat(latest)` and
  `[...older, ...latest]`, where the two inputs are a window of the first
  replies of a thread and a window of its last 100, give under the engine
  and under the recomputing evaluator the sequence JavaScript gives. That
  holds after an insert into either input, after a row leaves the second
  input and enters the first, and while a short thread puts one row in
  both. A keyed list over the union reports no move of a row of the second
  input when the first gains a row. A sub-pattern's `PerSession` flag set
  on a row is still set after the row changes input, and the two elements
  of a row that both inputs hold have separate flags.
- **T-VIEW-23. Mixed classes and integrity.** A window of 50 over 10,000 groups
  whose contributors are of two classes that rank the groups alike reads a
  number of derived rows proportional to 50 for a count, on a first read and
  for a new viewer class. Where one class contributes `i` to group `i` and the
  other 10,000 less `i`, and one group in the middle has the highest total, the
  result is exact, the walk stops at its budget, the first read for that set of
  classes builds the combined relation once and reports it, and every later
  read by any viewer of that set is proportional to 50. A group gains one
  contributor of lower integrity and loses it again, and its integrity equals
  what recomputation gives. A write to a relation that a filter looks up
  changes the outer rows it affects and scans no relation. A latest-state rule
  whose handler reads a field it writes fails to compile.

- **T-VIEW-26. Windows by a key, and first rows.** A 50-row window of the
  rows that hold one value of a field, in an order on another field, reads
  one key range of 50 entries where 100,000 of 1,000,000 rows hold the
  value, and reads the same entries where 100 of 1,000 do. A window of
  the first rows of 50 groups reads the rows VIEW-89 states and gives the
  rows the recomputing evaluator gives, for groups of one row, for one
  group that holds the 10,000 rows the order puts first, where the walk
  spends its budget and the derived relation is built, for rows of three
  classes of which the viewer reads two, and for two groups whose first
  rows compare equal in the order, where the group whose value occurs
  first in the relation holds the later of the two rows. The step from one
  group to the next is one seek that sorts nothing, also where each group
  holds one row, and no read passes all entries of the large group. After a
  commit that gives a group a new first row, the next read holds it. A first
  row that moves to another group is the first row there, and after its
  deletion each group shows its next one. During 400 random commits, with four
  ranks and with forty, each read gives the rows that a recomputation gives.
  The window by a key is exported with no `map`, and a row
  client reads it by a window as rows of the collection's type (PLAN-102).
- **T-VIEW-28. Unified incremental views and provisional deltas.** A space
  holds 10,000 rows of a plan that binds a `Home` wish, renders an inside
  link and an outside link, holds a `BlobRef`, reads `myRole`, and declares
  a `TrustedActionWrite` handler, with 16 distinct viewer classes and one
  row client subscribed at once. A one-row write while the wished export's
  revision is unchanged reads rows proportional to the 50-row window and
  scans no relation, every engine client receives confirmed window rows for
  prediction, and a write from the row client updates the same maintained
  views without dropping any browser subscription (while a separate view
  that orders on a viewer-dependent field executes the declared per-member
  read of VIEW-86). Two rows sharing one foreign target keep its demand
  lease open when one row retargets and release the lease once when the
  second row unloads. A bounded event that needs neither the list nor the
  other space reads neither. While a session streams unsealed
  micro-frames, maintained subscriptions receive `provisional` deltas on the
  frame tick while a concurrent `subscribe` with `once` receives only the
  durable baseline; when writer B seals while writer A's overlay remains open
  and A then expires (including with a `first` taken between those two steps),
  subscribers receive B's explicit confirmed delta plus A's remaining overlay
  and then converge to a fresh `read` at each durable position; a late
  subscriber and a CONN-18 resynchronized subscriber converge whether `seal`
  or `reverted` follows; an armed rule over the edited relation fires zero
  times until the seal arrives; and an unsealed chain whose deadline passes
  emits a `reverted` delta that restores the durable output.
- **T-VIEW-29. A warning before a bound.** A maintained view whose
  predicate is not a key range walks a relation that grows by generated
  writes. Below the share of VIEW-94 nothing is reported. The first
  evaluation past the share completes, returns the rows the recomputing
  evaluator returns, and is reported once with the bound and the amount
  used. Later evaluations past the share add no report. After rows are
  removed and the use falls below the share, a new crossing is reported
  again. A viewer who may not read the counted rows' label receives no
  report. Past the bound the read is refused as CALL-29 says.
- **T-VIEW-30. The events of a list are independent.** Two writers share a
  list whose rows each send an event, and the result of a call is private to
  the person it ran for. Each writer's rows send their events in a first run,
  after another person's change of one value in a row, and in a retry after the
  rate limit held some of them. A row that the writer may not read, one that
  faults, and one that uses up its fuel each send nothing, and the events of the
  other rows and their labels are the same as without it. The failure is
  reported once. In a list of a hundred rows, each row has the whole fuel of the
  rule. An evaluation that reaches the fuel of eight budgets stops, later ones
  take the other rows, and each row sends its event once. This also holds where
  the space parks or the server restarts between two turns. Private rows added to
  the list change neither the public events nor the turn in which they are sent.
  A commit that writes one row, or that stores the answer to one request,
  evaluates one row, and a commit that changes a single value evaluates all. A
  held event whose row fails or no longer sends it is not held after the retry,
  and a later commit sends it once the row is mended. Where each row also uses the
  length of a list or a text made from one, this is computed once, a private entry
  in it makes all events private, and an entry that the writer may not read stops
  them all. A list that is sorted and shortened, or whose callback reads the
  index, the array, or a list in a way that depends on the row, sends all of its
  events or none, each with the label of the whole list.
- **T-VIEW-32. Rounds of events.** A change in another space makes two instances
  send an event for each of their rows, and a round sends only one. After every
  round both spaces answer, and neither instance waits for the other one to
  finish. The server stops between two rounds. After its next start every row has
  sent its event once. A commit whose events take longer than the interval sends
  one allowance, and the events that it leaves are sent in rounds too.

- **T-VIEW-34. A lookup gives the result of the full pass.** Filters over
  text, identities, references, closed sets of texts, flags, and optional
  fields run with the lookup and with a full pass. The rows, labels, refusal,
  and fuel are the same after generated changes of rows and arguments, and with
  a budget that ends the read before its last step. An edit of one of 100 rows
  makes the lookup read one row. A reader who may not read
  one row gets the same answer and spends the same fuel whether or not the row
  matches. A filter that keeps 20 of 400 rows runs its function for at most 24
  of them.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) emits the operator tree,
  the declared indexes and derived relations, each view's input set, and
  the interface entries of VIEW-11 and VIEW-20.
- [Core execution](04-core-execution.md) runs the functions inside
  operators, checks VIEW-32 in the plan verifier, and exposes `read`,
  `subscribe`, `unsubscribe`, `apply_provisional`, and `tick`.
- [Data model](05-data-model.md) defines the identity of derived elements,
  bindings, overrides, and queries that take parameters.
- [Store and commit](06-store-and-commit.md) provides the indexes, the
  memory image, the change index, the row counts, and the transaction that
  derived relations are written in.
- [Labels and policy](08-labels-and-policy.md) decides clearance, row-set
  reads, the label of a projection, and the release of deltas.
- [Client and rendering](09-client-and-rendering.md) carries subscriptions
  and deltas and applies them to templates.
- [Across spaces and servers](12-across-spaces-and-servers.md) evaluates
  the part of a query that another space or server holds.
- [Verification](14-verification.md) owns the recomputation test that
  T-VIEW-1 instantiates.
- [Search](15-search.md) defines the text search and nearest operators,
  their indexes, and why a maintained text search has no incremental form.

## Open questions

- **An index that a reader needs and the owner did not declare.**
  PLAN-101 declares a relation's indexes from the plan that owns the
  relation. A pattern that reads another pattern's collection, through a
  binding made after both were installed or through a reference it is
  given at run time, has its query built when the binding is made, from
  its own shape and the owner's columns (DATA-46, DATA-48). A filter or an
  order on a field that none of the owner's views selects or orders on
  then has no index, and the read walks the owner's relation. No compiler
  can report this as VIEW-11 requires, because neither plan names the
  other when it is compiled. For an invented example, a delivery pattern
  installed after the bakery's order pattern lists the orders by delivery
  date, which none of the bakery's views orders on. A query the owner
  exports (DATA-52) is served by the owner's indexes, and so serves only
  the readers the owner expected. Whether a binding may declare indexes
  on the owner's relation, as VIEW-77 does for an interface relation,
  which partition pays for them, when they are dropped, and how their cost
  is reported when the binding is made, is not decided.
- **When the compiler declares a derived relation.** VIEW-19 needs a rule
  an author can predict. The candidates are a declared bound on a
  relation's size, and a default that every window over a computed value
  gets one.
- **Forbidding a derived relation.** An author cannot stop the compiler
  from declaring a grouped or per-row derived relation, to save its storage
  at the cost of computing the view at each read. Whether one may, and how
  that is written, is not decided.
- **Windows ordered by an aggregate over mixed classes.** VIEW-30 is exact
  and costs the number of groups per viewer class. Whether any workload has
  many groups with mixed classes is not known.
- **Viewers that share nothing.** Where every row's label derives from its
  own data, each viewer is its own class, and a window merges as many
  classes as the viewer may read. The corpus has not been counted for this.
- **The grace period and the size of the parked-view cache** are set by
  measurement.
- **The limit on a chain of rule firings**, and the default budget of a
  rule, have no chosen values.
- **A held firing.** VIEW-69 holds a firing that is over budget. Whether a
  rule may instead declare that such a firing is dropped is not decided.
- **What is shared on a screen of mixed scopes.** VIEW-44 keys view state
  by viewer class, and a screen commonly reads space-scope, user-scope,
  and session-scope rows together. The unit that is shared is not stated.
  A candidate is the view: its scope is the widest scope among its inputs,
  and a space-scope view is evaluated once per viewer class, a user-scope
  view once per person, and a session-scope view once per session. The
  plan decides that scope only when every input is a relation of the same
  plan. Where a view reads through a reference to an instance of another
  plan, in a collection of mixed patterns (DATA-44), through a link, or
  through a wish, a candidate is to take the scope from what an
  evaluation read: the evaluation records the scope of each relation it
  read, its result is stored under the widest one, and a lookup tries the
  session's key, then the person's, then the viewer class's.
  [Comparison with a backend that reruns queries](comparison-with-a-rerun-backend.md#1-share-what-does-not-depend-on-the-viewer)
  gives the reasoning. Neither rule is decided.
- **A short page from a one-shot read.** A one-shot read whose walk
  reaches a bound is refused (VIEW-17, CALL-29). A reader that pages with
  a cursor could instead be returned the rows found, a cursor at the last
  row the walk passed, and a mark that the page is short, and could state
  a smaller number of rows a page may read. The walk visits only classes
  the reader may read (VIEW-14), so the place it stops reveals nothing a
  full read would not. A maintained window cannot do this, because it
  returns what the recomputing evaluator returns (VIEW-9). Whether a
  one-shot read may, and how READ-10 would state the mark, is not
  decided.
  [Comparison with a backend that reruns queries](comparison-with-a-rerun-backend.md)
  describes one existing form.
- **Offsets.** VIEW-16 walks an offset. A jump to a far position in a large
  list, such as from a scroll bar, would need a count per class and a way to
  seek by rank. No index here provides one, and none is planned. If a
  product needs it, it gets a structure built for that case.
