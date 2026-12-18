# Lessons from a backend that reruns queries

A comparison that sits beside [the compiled row runtime](README.md). It
describes how one production reactive backend commits writes, invalidates
and reruns queries, limits work, pages, schedules, syncs, and stores data.
This document calls it the _reference system_ and does not name it. The
reference system keeps no incremental form of any query: it runs a query
again whenever a write touches what the query read. The comparison is with
this specification and with the implementation on `compiled-row/v2`, and it
gives a verdict for each mechanism: adopt, adapt, or reject.

This document states no requirement. Where a lesson changes the
specification, the change is a clause or an open question in the module it
concerns, and this document points to it. Changes to the implementation are
proposed here and made nowhere.

Client caching is out of scope. A separate design covers a persistent
client cache, and the reference system's client appears here only where it
bears on the server.

## Sources

The description of the reference system was taken from its published source
code, its documentation, and its engineering posts, in December 2026.
Numbers are the defaults in its source. Its operator can change each one,
so a number is confirmed for its hosted service only where its
documentation states it.

Statements about this runtime cite a requirement of this specification and
a path on `compiled-row/v2` at commit `c78c7898ce` of 2026-12-18, given
from `runtime/core/`.

## How the reference system works

### Commits

One committer performs every commit of a deployment. A write function runs
against a snapshot at a begin timestamp and records what it read. At
commit, the committer assigns the next timestamp and compares the
function's read set with every write between the begin timestamp and the
commit timestamp, including writes that are assigned and not yet durable. A
write that falls in the read set fails the commit. The acknowledgment of
the write to storage is the commit point.

A write function that fails this check is run again, up to 4 times, and
then fails with an error that names the table that changed. The
documentation calls the result serializable. The log of recent writes that
the check reads covers 30 to 300 seconds.

### Read sets

A read set holds, for each index a function read, a set of intervals of
index keys, and for each text index, the searches made on it. Overlapping
and adjacent intervals are merged. A scan records the interval from its
start to the last row it returned, so a query that takes 50 rows records
the range those rows span and nothing after it. A read of one row by
identifier records a one-key interval on the primary index, whether or not
the row exists. A text search records its equality filters and its terms,
exact or prefix, and no interval. Vector search is not reactive.

### Subscriptions and invalidation

A subscription manager holds one interval map per index, with the intervals
of every subscribed query, and one structure per text index. It processes
every commit since its last pass together: it walks the write log once, and
for each changed index entry looks up the old and the new key in that
index's interval map. A subscription whose interval holds either key is
invalidated and removed. Subscriptions that stay valid cost nothing per
commit, because they share one "processed through" timestamp.

The interval map is a balanced tree ordered by interval start, with the
largest interval end of each subtree stored at its root. Each interval is
stored once.

A text search subscription is invalidated by a write whose row matches its
equality filters, or holds one of its terms. The terms of all subscribed
searches are kept in a trie, and the written row's tokens are looked up in
it. A write that holds none of a search's terms does not invalidate the
search, although it changes the statistics that the search's scores are
computed from.

When one pass invalidates more than 200 subscriptions, their notifications
are spread over time, 5 ms apart on average.

### Rerun, and the shared cache

An invalidated query is run again from the start. The reference system's
own description says that a query fully reexecutes when someone writes to a
row it read, and lists incremental updating as future work.

Query results are kept in a cache that all clients of a deployment share:

- An entry is keyed by the query function, its arguments, the caller's
  identity, the page boundaries of a paginated query, and the visibility
  allowed to the caller. The identity is left out of the stored key when
  the run did not read it, and a lookup tries the key with the identity and
  then the key without. A query that does not read its caller's identity is
  computed once for every caller.
- The timestamp is not in the key. An entry computed at one timestamp is
  used at a later one when no write in between falls in the entry's read
  set.
- Requests for an entry that is being computed wait for that computation.
- The cache is bounded in bytes and evicts the least recently used entry.
- Errors are not cached.

### Limits

| Limit                                 | Default |
| ------------------------------------- | ------- |
| Rows one function reads               | 32,000  |
| Bytes one function reads              | 16 MiB  |
| Intervals in one read set             | 4,096   |
| Rows one function writes              | 16,000  |
| Bytes one function writes             | 16 MiB  |
| Time a query or a write function runs | 1 s     |
| Terms in one text search              | 16      |
| Results of one text search            | 1,024   |

The documentation states these values. A row that a filter rejects still
counts as read. A function that passes a limit fails as a whole, with an
error that names the limit and its value and advises paging or a selective
index range. A function that passes 80% of a limit completes, and a warning
with the actual value and the limit is written to the function's log. The
documentation does not mention the warning.

### Pagination

A cursor is a position in an index together with a fingerprint of the
query, and it is encrypted. A cursor presented to another query is refused.

A paginated query that is subscribed keeps its page boundaries. The first
run returns the page's end cursor, and every rerun reads the key range from
the start cursor to that end cursor, whatever number of rows it now holds.
Adjacent pages therefore neither overlap nor leave a gap when rows are
inserted.

A page that reads too much is split and does not fail. When a paginated
query reaches a read limit after it has read at least one row, it returns
the rows read so far with a status that requires a split. Above three
quarters of a limit it returns a status that recommends one. In both cases
it returns a cursor at the middle of the page, and the client replaces the
page with two. A caller can also set the number of rows and bytes a page
may read.

### Scheduled functions

A write function schedules a function by writing a row to a system table in
its own transaction, so the job exists if and only if the write commits. A
scheduled write function runs exactly once: its writes and the change of
the job's state to done commit in one transaction. A scheduled function
with outside effects runs at most once: the state "in progress" is
committed before it starts, and a job found in that state later is marked
failed and not run again. A write a client resends after a reconnect is
recognized by its session and request identifiers, and the recorded result
is returned.

### The sync protocol

A client holds a set of queries. It changes the set with one message and
receives transitions. A transition moves the client from one version, which
is a query set version, an identity version, and a timestamp, to the next.
The server chooses one new timestamp per transition, and every query of the
set is either confirmed valid at it or rerun at it, so the client's queries
all show one snapshot.

A transition carries the whole new result of each query that changed. A
rerun whose result hashes the same as the last one sends nothing. The
server keeps at most two transitions queued for a connection, and a client
that falls behind is moved straight to the latest timestamp.

The response to a write carries its commit timestamp. The client keeps the
write's optimistic update applied until a transition at or past that
timestamp arrives, and then drops it. An optimistic update is a function
the developer writes beside the write function.

### Storage

The backend reaches storage through one interface with three
implementations: SQLite, Postgres, and MySQL. All three store two things:

- a log of every version of every row, keyed by timestamp, table, and
  identifier;
- index entries, one row per entry and version, keyed by index identifier,
  key bytes, and timestamp.

A read at a timestamp takes, for each key, the index entry with the largest
timestamp at or below it. The database's own typed columns and secondary
indexes are not used for application data: every application table and
every application index is rows in these two tables. Old index versions are
kept for 4 minutes and the row log for 14 days.

### What is and is not confirmed about the hosted service

Its maker states that the published source is the code the hosted service
runs, and names the managed SQL services it has run on.

Not confirmed: the values of the limits the hosted service sets where the
documentation gives none, how many deployments share one database, and how
the hosted service places the committer and the subscription managers of
one deployment across machines.

## This runtime, and three places where the code differs from it

A space has one sequencer. It runs the handlers of a batch one after
another against current state, so a commit has no read set to validate and
is never undone for a conflict (STORE-21). Every view is defined by an
evaluator that recomputes it from current rows (D11, VIEW-8), and a faster
form is added for one operator at a time where a count of work shows the
need (VIEW-55). A maintained view registers the key ranges it reads
(VIEW-35), and its state is keyed by viewer class and never by viewer
(VIEW-44). A subscriber is sent deltas (VIEW-46). Labels decide what a
viewer reads, and every index is led by a visibility class so that a viewer
seeks once per class it may read (STORE-6, VIEW-14).

On three points that matter for this comparison, the implementation does
less than the specification requires.

**View state is per principal.** The server has two read paths.

- On the engine path, each viewer has a `Projection`, keyed by lineage,
  instance, and principal, which holds that viewer's own copy of the rows
  (`server/src/exec_core/world.rs`). At most 8 are cached. Each
  subscription owns its view cache, made by `Views::new(0, 0)` with no
  grace period and no parked cache (`server/src/exec_core/demand.rs`), and
  the cache key's class is the principal
  (`server/src/exec_core/projection.rs`).
- On the directory path, `release_with` in
  `server/src/directory/application/read.rs` shares one evaluation among
  the subscriptions of one publication through `Fanout`. Its key, `Group`,
  holds the principal. Nothing is kept from one publication to the next.

**Invalidation is by instance and by whole input.** After a commit,
`release_frames` in `server/src/directory/routing.rs` visits every
subscription of the space. For `Publication::Application` it skips a
subscription whose instance and dependencies do not include the written
instance. Each remaining one is evaluated again whole and compared with
what it last released. The engine path registers each input of a view as a
whole (`Interest::Input`) and passes no key range. The registry in
`exec/src/eval/invalidation.rs` supports key ranges, and no server path
registers one.

**A bound is reached without notice.** The bounds of CALL-29 are the enum
`Limit` in `store/src/schema/outcome.rs`. A read that passes one is refused
and the bound is disclosed. Operators charge fuel per row
(`exec/src/eval/query.rs`). The `rows` bound applies when an array input of
a function holds 65,536 rows (`MAX_INPUT_NODES` in
`exec/src/eval/types.rs`). Nothing reports a read that comes close to a
bound.

## Lessons

The lessons are in order of value against cost, highest first.

### 1. Share what does not depend on the viewer

**The reference system.** The query cache serves every client, and a result
is stored without the caller's identity when the run did not read it. A
query that many clients hold and that does not depend on the caller is
computed once per invalidation. Clients that ask while it is being computed
wait for that one computation.

**This runtime.** The specification already requires more. VIEW-44 keys
view state by viewer class. A viewer class (VIEW-52) is finer than the
reference system's two cases, because two people who may read the same
label classes are one class even where the rows carry labels. VIEW-53 gives
a new viewer of a served class the state that exists, and STORE-41 holds
rows once. The implementation keys by principal on both paths, so a commit
to an instance that a thousand people have open evaluates its view a
thousand times, and the engine path holds a copy of the rows per person.

**Verdict: adopt, in the code.** No clause changes. Of everything the
reference system does, this is what makes rerunning whole queries
affordable, and Lesson 6 depends on it.

**A screen that mixes scopes.** A typical screen reads space-scope rows,
`PerUser` rows, and `PerSession` rows together, so a rule that shares a
screen only when all of it is shared would share almost nothing. That is
the implementation's rule today: `session_independent` in
`server/src/directory/application/reads.rs` is false for a whole plan when
any of its relations or fields is `PerSession`, when it has a sub-plan, or
when it binds a wish. The unit that is shared has to be smaller than the
screen. The specification names the smaller units, and each is a step of
its own.

- **Per view.** A screen is already evaluated as separate views: the image
  of a subscription is a table from a view and its window to that view's
  rows (`Image` in `exec/src/client/views.rs`), and each view's query lists
  its inputs (VIEW-31). The scope of a view is the widest scope among the
  relations and fields its inputs name: space, user, or session, with
  `viewer_dependent` (PLAN-29) and a read of presence counting as user and
  session. A space-scope view is evaluated once per viewer class, a
  user-scope view once per person, and a session-scope view once per
  session. A screen with a shared list and a draft field then shares the
  list. This step changes the cache key from one per image to one per view.
- **Where the plan does not decide the scope.** The plan states a view's
  scope only when every input is a relation of that plan. It does not when
  the view reads through a reference whose target has another plan: a
  collection that holds instances of different patterns (DATA-44), a link
  followed to another instance, or a wish bound when the instance runs. The
  same interface field can be space scope in one member and user scope in
  the next, and a member can be replaced by one of another plan. For these
  views the scope is taken from what an evaluation read, which is the
  reference system's rule: it stores a result without the identity when the
  run did not read it. The implementation has part of what this needs.
  `Observations` in `exec/src/runtime/mod.rs` records the rows, key ranges,
  and scanned relations a run read, each by relation, and holds no
  partition. A relation's scope is fixed in its plan
  (`RelationDef::scope`), so the scope of a read follows from its relation
  once the plan is known, and an observation does not name the plan. The
  evaluator fills `Observations` only for a query that a handler calls, to
  rebase a predicted event, and not when the server evaluates a view for
  release. Two changes are needed: record observations on the release path,
  and record with each one the plan its relation belongs to or the scope
  directly. A result is stored under the widest scope the run read, and a
  lookup tries the session's key, then the person's, then the viewer
  class's. This is sound because a run reads only shared rows until its
  first read of a user or session row, so whether it makes that read is the
  same for every viewer of the class. The scope is decided again at each
  evaluation, so a view can move between shared and per person as the rows
  it reaches change. The specification has one case of this already: the
  interface relation of a collection holds, per member, only the fields
  that are the same for every viewer, and a field that is not is read per
  viewer for the rows of the window (VIEW-85, VIEW-86).
- **Per-row state beside a shared list.** The common mixed case inside one
  view is a list of shared rows where each item has state of its own per
  user or per session: a read mark, a draft, an expanded flag. That state
  is a relation that references the owning row (D8, CLIENT-37, CLIENT-40),
  so the view is a shared window joined to at most one state row per item.
  The window is computed once per viewer class, and each viewer adds a
  lookup by key for each row of the window, which is 50 lookups for a
  window of 50. VIEW-91 states this layering for user-partition bindings.
  It needs the compiler to emit the window and the join as two queries,
  which PLAN-29 requires ("the part of it that does not read the viewer is
  a separate query"). Whether the compiler on `compiled-row/v2` splits a
  query this way was not checked. It sets `viewer_dependent` on a whole
  query from its inputs (`compiler/src/lower/view.rs`).
- **What stays per viewer.** A view that orders, filters, or aggregates on
  a user-scope or session-scope value has a different result for each
  viewer and is not shared, as VIEW-86 says for collections of instances. A
  derived value that reads a shared derived value shares the inner one when
  the inner one is a view or a derived relation of its own, and not when
  the compiler inlined it.

Labels are a separate axis from scope. A space-scope view is shared within
a viewer class and not across classes, because a window, a left join, a
distinct, and an aggregate do not commute with the clearance filter (the
sharing table of
[module 07](07-queries-views-and-rules.md#sharing-across-viewers)). The key
of a shared result is therefore the view, its parameters, its window, and
the set of visibility classes among its inputs that the viewer may read.
The store keeps the classes present per relation (VIEW-13), and the
clearance decisions are memoized (LABEL-5).

**Where.**

- `Group` in `server/src/directory/application/read.rs` and the `Key` built
  in `server/src/exec_core/projection.rs` become keys per view, with the
  principal present only for a user-scope view and the session only for a
  session-scope view.
- The result is kept across publications, with the lifetime rules
  `exec/src/demand/mod.rs` already implements.
- The per-view step is the first, and is the smallest. Splitting a view
  into a shared window and a per-viewer join is compiler work and is the
  second.
- T-VIEW-8 in module 07 now says that the second viewer is another
  principal and that a commit evaluates the view once for both. The earlier
  text allowed a test with two sessions of one person.

### 2. Invalidate by key range on the server's paths

**The reference system.** A write invalidates only the queries whose
intervals hold the old or the new key of an index entry it changed.

**This runtime.** VIEW-35 and VIEW-36 require the same. The implementation
evaluates every held view of the written instance after every commit to it,
and then drops the deltas that come out empty (VIEW-50). Two things it
needs already exist: the registry, which finds the views for a changed key
by one predecessor search, and the key ranges a run read, which the
evaluator records as `Observations::ranges` in `exec/src/runtime/mod.rs`
for rebasing predicted events.

**Verdict: adopt, in the code.** No clause changes.

**Where.** The ranges an evaluation read are registered as `Interest::Keys`
under the view's key of Lesson 1, and a commit passes its changed index
keys to `Registry::affected`. The instance test in `release_frames` stays
as a first filter.

This lesson changes one earlier finding. A previous session concluded that
ranges need no owner prefix, because a write to one instance sends nothing
to a view of another instance of the same lineage. The wire test
`two_instances_of_one_lineage_are_independent` in
`server/tests/space_admin_wire.rs`, in pull request #10651 against
`compiled-row/v2`, shows that behavior. The code's reason is the instance
test in `release_frames`, which runs before any range would be consulted.
Instances of one lineage share the lineage's tables, so once ranges are
registered, a range has to hold the owner, or a write to one instance falls
in the ranges of every other instance's views. The implementation builds
each declared index in a second form led by the visibility class and then
the owner (`{name}_scoped` in `store/src/binding/rows.rs`), and a range
registered on that form holds the owner. STORE-6 does not describe that
form. An open question in
[module 06](06-store-and-commit.md#open-questions) asks for it to be
specified.

### 3. Warn before a bound

**The reference system.** Every limit is a stated constant. Passing one
fails the function with an error that names the limit and its value.
Passing 80% of one writes a warning with the actual value. A developer sees
a query growing toward a limit before it fails.

**This runtime.** A bound of CALL-29 refuses a read or an event and names
the bound. VIEW-11 has the compiler name a query whose work grows with a
relation. Nothing happens between the two: a view whose work grows with its
data runs until it reaches a bound, and the first report is an error on
every viewer's screen.

**Verdict: adapt.** Take the warning at a stated share of each bound. It
needs one change here, because the reference system has no labels: how much
a read reads depends on what its reader may read, so a warning carries the
label of what it counted and goes only where that label flows, as CORE-75
already says of fuel and counts of work.

Do not take the failure of the whole function. This runtime's outcomes are
finer: a fault in a function applied to one row is a property of that row
([Core execution](04-core-execution.md#fuel)), and VIEW-30 and VIEW-89 turn
a walk that spends its budget into a derived relation.

**Where.** VIEW-94 in [module 07](07-queries-views-and-rules.md#counts),
with T-VIEW-29 and a row in that module's table of failure modes. The share
is proposed at 80%.

### 4. Bound the number of spaces one query reads

**The reference system.** A function reads at most 4,096 intervals, and the
backend logs a warning at 3,072. The bound is on fan-out: how many separate
places one call reads, apart from how many rows.

**This runtime.** A query over many spaces issues its reads together
(XSPACE-8, SEARCH-37), and by the owner's decision a search across many
spaces starts as one query per space with the results merged. Each space
costs at least a seek per readable class, a wake if it is parked, and a
message if it is on another server. No clause bounds the number of spaces.

**Verdict: adapt.** The number of spaces is the count here that grows with
a person's data and not with what was asked for, as the reference system's
intervals are.

**Where.** A new open question in
[module 12](12-across-spaces-and-servers.md#open-questions): the bound, the
warning below it, and what a query past it returns.

### 5. Wake a text search only for a write that holds one of its terms

**The reference system.** A held text search is invalidated by a write
whose row matches its filters or holds one of its terms. Other writes to
the collection change the statistics its scores use and do not invalidate
it. A search is also limited to 16 terms and 1,024 results, and vector
search is not reactive at all.

**This runtime.** SEARCH-21 computes a maintained text search again at
every commit that changes the text index in a part the view reads, because
the statistics enter every score. An open question in
[module 15](15-search.md#open-questions) already asks whether that cost can
be lowered by taking statistics at a coarser position.

**Verdict: adapt, and the owner decides.** This rule is a precise candidate
for that question. It changes what a held search returns: the order of the
rows it holds can differ from a fresh search's until a write that holds a
term arrives. That needs a ruling and a statement in LANG-2.

The test applies to a written row as it was and as it is, so a write that
removes a matched word wakes the search. A long text that holds a term and
is edited one character at a time wakes the search at every commit of the
edit. The open question in module 15 states a narrower rule for that case
and what it gives up.

**Where.** The open question on the cost of a maintained text search in
module 15 now states this candidate.

### 6. Do Lessons 1 and 2 before any new incremental form

**The reference system.** It serves its workloads with no incremental
maintenance. Three properties together keep rerunning affordable: a write
reruns only the queries whose ranges it falls in, a rerun is shared by
every caller who can share it, and no run reads more than a stated bound.

**This runtime.** D11 and VIEW-55 state the same order: recompute first,
and add a form where a count shows the need. The specification has two
structures the reference system has no counterpart for, and labels are the
reason for both: a window is a seek per visibility class (VIEW-14), and an
aggregate is kept as partials per contribution class (VIEW-26).

**Verdict: no change to the specification.** The reference system is
evidence for D11 and VIEW-55 as written. For the implementation it sets an
order of work. The directory path reruns each view and compares outputs,
which VIEW-48 permits. What makes that expensive today is that it does so
for every held view of the instance and once per principal. Counts that
would justify a new incremental form under VIEW-55 should be taken after
Lessons 1 and 2, since before them the counts measure the missing sharing
and the missing ranges.

### 7. One shared table as a data point for small relations

**The reference system.** All application data of a deployment is in two
tables of the underlying database: a log of row versions, and index entries
keyed by index identifier and key bytes. Creating an application table or
index adds no table and no index to that database.

**This runtime.** Each relation is a table with its own indexes (STORE-6,
D10). An open question in module 06, "What a relation costs before it holds
a row", observes that a space with many installed patterns holds many
tables of few rows, that SQLite reads the whole schema at a wake, and asks
whether the small relations of one plan should share a table.

**Verdict: adapt, as evidence for that open question.** The reference
system shows that the shared layout works at scale with one generic index
keyed by an index identifier and key-encoded bytes, which is the encoding
STORE-4 already gives every indexed column. Its cost is the one this
specification chose tables to avoid: no field is a typed column of its own,
and every read goes through the generic index. Reject it for large
relations.

**Where.** The open question in
[module 06](06-store-and-commit.md#open-questions) now cites this.

### 8. Keep the registry's memory linear in the ranges it holds

**The reference system.** The interval map stores each interval once.

**This runtime.** `Registry` in `exec/src/eval/invalidation.rs` cuts each
stream's keys into disjoint segments and stores on each segment a copy of
the set of views that cover it. A lookup is one predecessor search. For _n_
ranges that overlap one another there are about 2_n_ segments with sets of
up to _n_ views each, so memory grows with the square of _n_, and
registering one range edits every segment it covers.

**Verdict: adapt, after Lesson 2.** No server path registers ranges today,
so this cost is not yet paid. After Lesson 2, many viewer classes holding
windows at the head of one index are the overlapping case. An interval tree
with the largest end per subtree, as the reference system uses, has
logarithmic lookups and linear memory.

**Where.** `exec/src/eval/invalidation.rs` only.

### 9. A short page with a cursor when a one-shot read spends its budget

**The reference system.** A paginated query that reaches a read limit
returns the rows read so far, a cursor, and a status that tells the caller
to split the page. A caller can also set the number of rows and bytes a
page may read.

**This runtime.** A window whose predicate is not a key range walks the
index until its count is met (VIEW-17), bounded by fuel. A one-shot read
that walks too far is refused with a bound.

**Verdict: adapt for one-shot reads, as an open question.** A maintained
window returns what the recomputing evaluator returns (VIEW-9), so a short
page is wrong there. A one-shot read by a tool or an agent that pages with
a cursor (VIEW-16, READ-10) could return the rows found, a cursor at the
last row the walk passed, and a mark that the page is short. The walk
visits only classes the reader may read (VIEW-14), so where it stops
depends on nothing the reader may not read.

**Where.** A new open question in
[module 07](07-queries-views-and-rules.md#open-questions).

## Rejected, or already covered

- **Optimistic concurrency.** The reference system needs it because write
  functions run concurrently, their JavaScript is the expensive part, and
  one committer serves the whole deployment. Here a pattern's own code is
  about 0.1% of CPU time by the profiles the [README](README.md) cites,
  each space has its own sequencer, and a handler runs against current
  state (STORE-21). The retried write that finally fails has no counterpart
  to handle. A handler that must not overwrite what the person did not see
  states a guard (STORE-22), and a save can carry a condition (D29).
  Reject.
- **Versions of every row.** The reference system keeps versions so that a
  query can read at a timestamp and a cached result can be carried forward.
  Here a read at a position uses a root of the memory image, a view catches
  up through the change index (VIEW-58), and a consumer below the history
  floor reads current state (STORE-67). Reject.
- **Whole results in each update.** The reference system sends the full new
  result of a changed query. VIEW-46 sends a delta proportional to the
  change. Keep VIEW-46.
- **Cursors tied to one query, and pages pinned to a key range.** The
  reference system pins a page's end so that adjacent subscribed pages do
  not overlap or leave gaps. Here a list holds one window that the client
  moves (CLIENT-34, CLIENT-35), and a cursor is a row's whole order key and
  identifier (VIEW-2), valid for any window in that order. Reject.
- **One timestamp across all of a client's queries.** A deployment of the
  reference system has one timeline. Here each space has its own. A view
  that derives from several spaces reads a consistent cut of them
  (XSPACE-58), and two subscriptions to two spaces share no position.
  Reject, since a product that needs one snapshot of two spaces reads a
  view derived from both.
- **Optimistic updates written by hand.** Here the client runs the same
  handler as the server (CLIENT-43 to CLIENT-45), and an event's outcome
  arrives in the frame that holds its writes (CLIENT-16), which is the
  guarantee the reference system gets from the commit timestamp in a
  write's response. Already covered.
- **Sending nothing for an unchanged result, and dropping a slow client's
  backlog.** The reference system compares a hash of each rerun result and
  moves a slow client to the latest timestamp. VIEW-50 and CONN-18 state
  both. Already covered.
- **Spreading invalidations over time.** The reference system delays
  notifications when one commit invalidates more than 200 subscriptions,
  because each one causes a rerun. Here deltas are released on a frame tick
  (LABEL-54), and after Lesson 1 a commit causes one evaluation per viewer
  class and not one per subscriber. Reject until a count shows a commit
  that wakes hundreds of classes.
- **Scheduled functions.** A rule's firing is written in the transaction of
  the commit that caused it (VIEW-65), an effect request is a row written
  in the handler's commit (EFFECT-8), and an attempt is reserved durably
  before it is sent (EFFECT-11), which gives the reference system's
  exactly-once scheduling and at-most-once sending. Already covered.
- **A cached result for a query that reads the clock.** The reference
  system serves such a result from cache for a bounded number of seconds.
  Here the time bucket is an input of the view (VIEW-31), and the view
  changes at the bucket's edge. Keep VIEW-31.

## Order

| Lesson                                          | Value                                                                      | Cost                                                                                                              | What changes              |
| ----------------------------------------------- | -------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- | ------------------------- |
| 1. Share what does not depend on the viewer     | High. A commit's view work stops growing with the number of people viewing | Medium for a key per view and results kept across publications. More for splitting a view, which is compiler work | Code. T-VIEW-8            |
| 2. Invalidate by key range                      | High. A commit stops evaluating views it does not touch                    | Medium. Register the ranges a run read, pass the changed keys                                                     | Code. Open question in 06 |
| 3. Warn before a bound                          | Medium. Growth is reported before viewers see errors                       | Low                                                                                                               | VIEW-94, T-VIEW-29        |
| 4. Bound the spaces one query reads             | Medium. Search across many spaces is planned                               | Low to state, medium to enforce across servers                                                                    | Open question in 12       |
| 5. Wake a text search by its terms              | Medium. It depends on how often searched collections change                | Medium, and a ruling                                                                                              | Open question in 15       |
| 6. Lessons 1 and 2 before new incremental forms | Sets the order of work                                                     | None                                                                                                              | Nothing                   |
| 7. A shared table for small relations           | Low to medium. It depends on the unmeasured cost per relation              | None now                                                                                                          | Open question in 06       |
| 8. An interval tree for the registry            | Low before Lesson 2, medium after                                          | Low                                                                                                               | Code                      |
| 9. Short pages for one-shot reads               | Low to medium. Tools and agents that page                                  | Medium                                                                                                            | Open question in 07       |

## Earlier findings, checked

- **"A loud limit per view on rows scanned looks applicable."** Partly. The
  failure is already loud: CALL-29's bounds refuse a read and name the
  bound. The warning before the bound is missing. Lesson 3.
- **"Sharing one computed result across sessions of one viewer class looks
  applicable."** Yes. The specification requires it, and the implementation
  keys by principal. Lesson 1.
- **"Owner-prefixed ranges are unnecessary on the directory path."** True
  today, because the directory tests the instance and consults no range. It
  stops being true with Lesson 2, and the owner-scoped index form the
  implementation already builds supplies the prefix.
